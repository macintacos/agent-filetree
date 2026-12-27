//! The one thread that asks Rex for things, so the UI loop never waits on it.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use anyhow::Context;
use serde_json::{Value, json};

use super::{AgentStatus, Device, OwnBlock, Place, Visibility, Window, device, place, status};
use crate::worker::Worker;

/// What the companion asks of Rex.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// Where the companion's pane sits, answered with [`News::Place`].
    Locate,
    /// What device the user has the companion's pane on, answered with [`News::Device`].
    FindDevice,
    /// Fill `Window` with its focused pane, which must be the companion's.
    Zoom(Window),
    /// Put the window's layout back, if the companion's pane still fills the window; answered with
    /// [`News::Place`], where that leaves it.
    Unzoom,
    /// Give the agent's pane the focus.
    GoToAgent,
    /// Report the agent's status now, then each time it changes, until [`Request::UnwatchAgent`].
    WatchAgent,
    UnwatchAgent,
    /// Run a program in a pane that floats over the companion's window and takes the focus.
    Float(Float),
}

/// A program to run in a floating pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Float {
    /// The pane's name.
    pub label: String,
    /// The program, then its arguments.
    pub command: Vec<String>,
    /// The folder it starts in.
    pub directory: PathBuf,
}

/// What Rex answered.
#[derive(Debug, Clone, PartialEq)]
pub enum News {
    /// Where the pane sits; `None` outside Rex, or when Rex could not say.
    Place(Option<Place>),
    /// What device the pane is used on; a computer when Rex could not say.
    Device(Device),
    /// The pane did not get to fill its window.
    ZoomFailed,
    /// There is no agent's pane to go to.
    NoAgentPane,
    /// The floating pane did not open.
    FloatFailed,
    /// The agent's new status; `None` while it reports none.
    Agent(Option<AgentStatus>),
    /// Whether the pane is on screen, sent by [`watch_visibility`](super::watch_visibility)
    /// without a request.
    Visibility(Visibility),
}

/// The blocks the requests are about.
#[derive(Debug, Clone, Default)]
pub struct Blocks {
    /// `None` outside Rex, where every request fails.
    pub own: Option<OwnBlock>,
    /// The agent's pane, which the companion was opened from.
    pub agent: Option<String>,
}

/// The thread that runs requests in order. Dropping it finishes those already queued, then
/// joins it.
#[derive(Debug)]
pub struct Link {
    worker: Worker<Request>,
}

impl Link {
    /// Starts the thread, which runs `rex`, a name looked up on `PATH` or a path, and reads a
    /// watched agent's status every `poll`; what it learns arrives on the returned receiver.
    #[must_use]
    pub fn spawn(rex: OsString, blocks: Blocks, poll: Duration) -> (Self, Receiver<News>) {
        let (news, answers) = mpsc::channel();
        let desk = Desk { rex, blocks, news };
        // Ignores the token: an unzoom queued on the way out must still run.
        let worker = Worker::spawn(move |queue, _shutdown| desk.serve(&queue, poll));

        (Self { worker }, answers)
    }

    /// Queues `request` behind those already queued.
    pub fn submit(&self, request: Request) {
        self.worker.submit(request);
    }
}

/// How far a floating pane keeps from its window's edges, and the part it takes, as fractions
/// of the window.
const FLOAT_BOUNDS: [f64; 4] = [0.03, 0.03, 0.94, 0.94];

/// Runs the program its arguments name, then gives the focus to the pane `$0` names, because
/// Rex picks the next pane by its place in the layout once a floating one closes. Not after a
/// failure, whose message Rex may keep on screen in the floating pane.
const FLOAT_SCRIPT: &str = r#""$@" && rex block focus "$0""#;

/// What the thread works with.
struct Desk {
    rex: OsString,
    blocks: Blocks,
    news: Sender<News>,
}

impl Desk {
    /// Runs each request of `queue` until it closes, reading a watched agent's status whenever
    /// `poll` passes without one.
    fn serve(&self, queue: &Receiver<Request>, poll: Duration) {
        // The last status reported, while watching.
        let mut watched: Option<Option<AgentStatus>> = None;
        loop {
            let request = match &watched {
                Some(_) => queue.recv_timeout(poll),
                None => queue.recv().map_err(RecvTimeoutError::from),
            };
            match request {
                Ok(Request::WatchAgent) => {
                    let status = self.agent_status();
                    self.tell(News::Agent(status.clone()));
                    watched = Some(status);
                }
                Ok(Request::UnwatchAgent) => watched = None,
                Ok(request) => self.run(request),
                Err(RecvTimeoutError::Timeout) => {
                    let status = self.agent_status();
                    if watched.as_ref() != Some(&status) {
                        self.tell(News::Agent(status.clone()));
                        watched = Some(status);
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    /// Runs a request that is over once Rex answers.
    fn run(&self, request: Request) {
        match request {
            Request::Locate => {
                let place = self
                    .locate()
                    .inspect_err(|error| {
                        tracing::info!(error = format!("{error:#}"), "pane not found in Rex");
                    })
                    .ok();
                self.tell(News::Place(place));
            }
            Request::FindDevice => {
                let device = self.device().unwrap_or_else(|error| {
                    tracing::info!(error = format!("{error:#}"), "device not found");
                    Device::Computer
                });
                self.tell(News::Device(device));
            }
            Request::Zoom(window) => {
                if let Err(error) = self.zoom(&window, true) {
                    tracing::warn!(error = format!("{error:#}"), "zooming the pane failed");
                    self.tell(News::ZoomFailed);
                }
            }
            Request::Unzoom => {
                let place = self
                    .unzoom()
                    .inspect_err(|error| {
                        tracing::warn!(error = format!("{error:#}"), "unzooming the pane failed");
                    })
                    .ok();
                self.tell(News::Place(place));
            }
            Request::GoToAgent => {
                if let Err(error) = self.go_to_agent() {
                    tracing::warn!(error = format!("{error:#}"), "going to the agent failed");
                    self.tell(News::NoAgentPane);
                }
            }
            Request::Float(float) => {
                if let Err(error) = self.float(&float) {
                    tracing::warn!(
                        error = format!("{error:#}"),
                        ?float,
                        "opening a float failed"
                    );
                    self.tell(News::FloatFailed);
                }
            }
            Request::WatchAgent | Request::UnwatchAgent => {
                unreachable!("serve keeps the watch itself")
            }
        }
    }

    fn tell(&self, news: News) {
        // Fails only once the companion is on its way out.
        let _ = self.news.send(news);
    }

    fn own(&self) -> anyhow::Result<&OwnBlock> {
        self.blocks.own.as_ref().context("not in a Rex pane")
    }

    /// The agent's pane, in Rex.
    fn agent(&self) -> anyhow::Result<&str> {
        self.own()?;
        self.blocks.agent.as_deref().context("no agent pane")
    }

    /// The companion's own pane, as an argument.
    fn own_id(&self) -> anyhow::Result<&str> {
        let own = self.own()?.as_os_str();
        own.to_str().context("a block id is not UTF-8")
    }

    /// The view of the session that holds the companion's pane.
    fn view(&self) -> anyhow::Result<Vec<u8>> {
        // A block id names its session wherever a session goes.
        self.ask(&["api", "call", "-s", self.own_id()?, "session.view"])
    }

    fn locate(&self) -> anyhow::Result<Place> {
        place::find(&self.view()?, self.own()?)
    }

    fn device(&self) -> anyhow::Result<Device> {
        let own = self.own_id()?;
        let size = self.ask(&["block", "call", "-s", own, "-b", own, "size"])?;
        let client = device::client(&size)?.context("no app shows the pane")?;
        let params = json!({"client_id": client}).to_string();

        device::parse(&self.ask(&["api", "call", "client.inspect", &params])?)
    }

    /// Zooms `window`'s focused pane, or puts the layout back. By window rather than by pane,
    /// because zooming a pane by name also gives it the focus and shows its window.
    fn zoom(&self, window: &Window, zoom: bool) -> anyhow::Result<()> {
        self.own()?;
        self.call(
            "session.zoom_block",
            &json!({"session_id": window.session, "window_id": window.id, "zoom": zoom}),
        )
    }

    fn unzoom(&self) -> anyhow::Result<Place> {
        let place = self.locate()?;
        if !place.is_zoomed || !place.has_window_focus {
            return Ok(place);
        }
        self.zoom(&place.window, false)?;

        self.locate()
    }

    fn go_to_agent(&self) -> anyhow::Result<()> {
        super::run(&self.rex, &["block", "focus", self.agent()?])
    }

    fn agent_status(&self) -> Option<AgentStatus> {
        let read = || {
            let agent = self.agent()?;
            let records =
                self.ask(&["block", "call", "-s", agent, "-b", agent, "program_status"])?;
            status::parse(&records)
        };

        read().unwrap_or_else(|error| {
            tracing::debug!(error = format!("{error:#}"), "agent status not read");
            None
        })
    }

    fn float(&self, float: &Float) -> anyhow::Result<()> {
        let Place { window, .. } = self.locate()?;
        let mut command = vec!["sh", "-c", FLOAT_SCRIPT, self.own_id()?];
        command.extend(float.command.iter().map(String::as_str));

        self.call(
            "session.new_layer",
            &json!({
                "session_id": window.session,
                "window_id": window.id,
                "bounds": FLOAT_BOUNDS,
                "focus": true,
                "layout": {"block": {
                    // Rex's own name for a pane that runs a command, from
                    // `rex api describe session.new_layer`.
                    "flavor": "com.superlogical.terminal.shell",
                    "label": float.label,
                    "options": {"command": command, "cwd": float.directory},
                }},
            }),
        )
    }

    /// Calls the API's `method` for what it does.
    fn call(&self, method: &str, arguments: &Value) -> anyhow::Result<()> {
        self.ask(&["api", "call", method, &arguments.to_string()])
            .map(drop)
    }

    /// What `rex` prints for `args`, never starting a server where none runs.
    fn ask(&self, args: &[&str]) -> anyhow::Result<Vec<u8>> {
        super::output(&self.rex, &[&["--autostart=false"], args].concat())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::process::Command;

    use super::*;
    use crate::rex::place::tests::{view, window_of};
    use crate::rex::{Focus, ReportedState};

    const POLL: Duration = Duration::from_millis(5);
    /// Long enough for a loaded machine to start a script.
    const LIMIT: Duration = Duration::from_secs(20);

    /// A folder holding a fake `rex` that answers `session.view`, `program_status`, `size` and
    /// `client.inspect` of `client:phone` with the files `view`, `status`, `size` and `client` in it,
    /// and fails when there is no such file or for another client. For anything else it adds a line
    /// with its arguments to `calls` and takes `next` for its `view`, if there is one.
    struct FakeRex(tempfile::TempDir);

    impl FakeRex {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let script = format!(
                "#!/bin/sh\ncd '{}'\ncase \"$*\" in\n*session.view*) cat view;;\n\
                 *program_status*) cat status;;\n\
                 *' -b block:tree size') cat size;;\n\
                 *client.inspect*'\"client_id\":\"client:phone\"'*) cat client;;\n\
                 *client.inspect*) exit 1;;\n\
                 *) echo \"$*\" >> calls\n[ ! -e next ] || mv next view;;\nesac\n",
                dir.path().display()
            );
            fs::write(dir.path().join("rex"), script).unwrap();
            fs::set_permissions(dir.path().join("rex"), fs::Permissions::from_mode(0o755)).unwrap();
            Self(dir)
        }

        /// Writes `name` whole, so a running `rex` never reads half of it.
        fn answers(&self, name: &str, text: impl AsRef<[u8]>) {
            let fresh = self.0.path().join("fresh");
            fs::write(&fresh, text).unwrap();
            fs::rename(fresh, self.0.path().join(name)).unwrap();
        }

        fn shows_the_tree(&self, focused: &str, zoomed: Option<&str>) {
            let window = window_of("window:w", focused, zoomed);
            self.answers("view", view("window:w", &[window]));
        }

        fn link(&self, own: Option<&str>) -> (Link, Receiver<News>) {
            let blocks = Blocks {
                own: OwnBlock::new(own.map(OsString::from)),
                agent: Some("block:agent".into()),
            };
            Link::spawn(self.0.path().join("rex").into(), blocks, POLL)
        }

        fn calls(&self) -> Vec<String> {
            let calls = fs::read_to_string(self.0.path().join("calls")).unwrap_or_default();
            calls.lines().map(str::to_owned).collect()
        }

        /// What a link in the tree's pane answers to `requests`, once it has run them all.
        fn run(&self, requests: impl IntoIterator<Item = Request>) -> Vec<News> {
            let (link, answers) = self.link(Some("block:tree"));
            for request in requests {
                link.submit(request);
            }
            drop(link);
            answers.iter().collect()
        }
    }

    fn window() -> Window {
        Window {
            session: "session:s".into(),
            id: "window:w".into(),
        }
    }

    #[test]
    fn locating_answers_with_the_panes_place() {
        let rex = FakeRex::new();
        rex.shows_the_tree("block:agent", None);

        let news = rex.run([Request::Locate]);

        let [News::Place(Some(place))] = &news[..] else {
            panic!("{news:?}");
        };
        assert_eq!((&place.window, place.focus), (&window(), Focus::Elsewhere));
    }

    #[test]
    fn a_rex_that_cannot_say_answers_with_no_place() {
        let rex = FakeRex::new();

        assert_eq!(rex.run([Request::Locate]), [News::Place(None)]);
    }

    #[test]
    fn the_device_is_the_owners_or_without_one_the_last_to_size_the_pane() {
        let asked = |client: &str, second: u8| {
            json!({
                "client_id": client,
                "columns": 38,
                "rows": 46,
                "updated_at": format!("2026-12-26T17:26:{second}.5-05:00"),
            })
        };
        let (phone, mac) = ("client:phone", "client:mac");
        for (owner, desired, device) in [
            (Some(phone), json!([asked(mac, 59)]), Device::Touchscreen),
            (Some(mac), json!([asked(phone, 59)]), Device::Computer),
            (
                None,
                json!([asked(phone, 57), asked(mac, 12)]),
                Device::Touchscreen,
            ),
            (
                None,
                json!([asked(phone, 12), asked(mac, 57)]),
                Device::Computer,
            ),
            (None, json!([]), Device::Computer),
            (None, json!(null), Device::Computer),
        ] {
            let rex = FakeRex::new();
            rex.answers("client", r#"{"client": {"info": {"platform": "ios"}}}"#);
            let size = json!({"columns": 38, "rows": 46, "owner": owner, "desired": desired});
            rex.answers("size", size.to_string());

            assert_eq!(
                rex.run([Request::FindDevice]),
                [News::Device(device)],
                "{size}"
            );
        }
    }

    #[test]
    fn outside_rex_every_request_fails_without_running_rex() {
        let rex = FakeRex::new();
        rex.shows_the_tree("block:tree", Some("block:tree"));
        let (link, answers) = rex.link(None);

        for request in [
            Request::Locate,
            Request::FindDevice,
            Request::Zoom(window()),
            Request::Unzoom,
            Request::GoToAgent,
            Request::Float(Float {
                label: "a.rs".into(),
                command: vec!["nvim".into(), "/r/a.rs".into()],
                directory: "/r".into(),
            }),
            Request::WatchAgent,
        ] {
            link.submit(request);
        }
        drop(link);

        assert_eq!(
            answers.iter().collect::<Vec<_>>(),
            [
                News::Place(None),
                News::Device(Device::Computer),
                News::ZoomFailed,
                News::Place(None),
                News::NoAgentPane,
                News::FloatFailed,
                News::Agent(None)
            ]
        );
        assert_eq!(rex.calls(), Vec::<String>::new());
    }

    #[test]
    fn a_zoom_names_the_window_so_rex_never_switches_to_another() {
        let rex = FakeRex::new();

        assert_eq!(rex.run([Request::Zoom(window())]), []);

        assert_eq!(
            rex.calls(),
            [concat!(
                "--autostart=false api call session.zoom_block ",
                r#"{"session_id":"session:s","window_id":"window:w","zoom":true}"#
            )]
        );
    }

    #[test]
    fn unzooming_puts_back_only_the_panes_own_zoom() {
        let cases = [
            ("block:tree", Some("block:tree"), 1),
            ("block:tree", None, 0),
            // By window, the call would act on the float or the agent instead.
            ("block:agent", Some("block:tree"), 0),
        ];
        for (focused, zoomed, calls) in cases {
            let rex = FakeRex::new();
            rex.shows_the_tree(focused, zoomed);

            rex.run([Request::Unzoom]);

            assert_eq!(rex.calls().len(), calls, "{focused} {zoomed:?}");
            assert!(
                rex.calls()
                    .iter()
                    .all(|call| call.contains(r#""zoom":false"#))
            );
        }
    }

    #[test]
    fn unzooming_answers_with_where_that_leaves_the_pane() {
        for (left, is_zoomed) in [(None, false), (Some("block:tree"), true)] {
            let rex = FakeRex::new();
            rex.shows_the_tree("block:tree", Some("block:tree"));
            let window = window_of("window:w", "block:tree", left);
            rex.answers("next", view("window:w", &[window]));

            let news = rex.run([Request::Unzoom]);

            let [News::Place(Some(place))] = &news[..] else {
                panic!("{news:?}");
            };
            assert_eq!(place.is_zoomed, is_zoomed);
        }
    }

    #[test]
    fn going_to_the_agent_focuses_its_pane() {
        let rex = FakeRex::new();

        assert_eq!(rex.run([Request::GoToAgent]), []);

        assert_eq!(rex.calls(), ["block focus block:agent"]);
    }

    #[test]
    fn a_float_opens_over_the_window_and_hands_the_focus_back_when_its_program_is_done() {
        let rex = FakeRex::new();
        rex.shows_the_tree("block:tree", None);

        rex.run([Request::Float(Float {
            label: "a b.rs".into(),
            command: vec!["nvim".into(), "+3".into(), "/r/a b.rs".into()],
            directory: Path::new("/r").into(),
        })]);

        let [call] = &rex.calls()[..] else {
            panic!("{:?}", rex.calls());
        };
        let json = call
            .strip_prefix("--autostart=false api call session.new_layer ")
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(json).unwrap(),
            serde_json::json!({
                "session_id": "session:s",
                "window_id": "window:w",
                "bounds": [0.03, 0.03, 0.94, 0.94],
                "focus": true,
                "layout": {"block": {
                    "flavor": "com.superlogical.terminal.shell",
                    "label": "a b.rs",
                    "options": {
                        "command": [
                            "sh", "-c", FLOAT_SCRIPT, "block:tree", "nvim", "+3", "/r/a b.rs"
                        ],
                        "cwd": "/r",
                    },
                }},
            })
        );
    }

    #[test]
    fn a_floats_program_gets_its_arguments_whole_and_keeps_the_focus_when_it_fails() {
        for (program, focused) in [("true", true), ("false", false)] {
            let rex = FakeRex::new();
            let path = std::env::join_paths([rex.0.path(), "/usr/bin".as_ref(), "/bin".as_ref()]);
            let arguments = rex.0.path().join("arguments");
            let program = format!(
                "printf '%s\\n' \"$@\" > '{}'; {program}",
                arguments.display()
            );

            let status = Command::new("sh")
                .args(["-c", FLOAT_SCRIPT, "block:tree"])
                .args(["sh", "-c", &program, "editor", "+3", "/r/a 'b'.rs"])
                .env("PATH", path.unwrap())
                .status()
                .unwrap();

            assert_eq!(status.success(), focused);
            assert_eq!(fs::read_to_string(arguments).unwrap(), "+3\n/r/a 'b'.rs\n");
            let calls: &[&str] = if focused {
                &["block focus block:tree"]
            } else {
                &[]
            };
            assert_eq!(rex.calls(), calls);
        }
    }

    #[test]
    fn a_watched_agent_reports_each_change_once() {
        let rex = FakeRex::new();
        let record =
            |state: &str| format!(r#"{{"records":[{{"state":"{state}","updated_at":"now"}}]}}"#);
        let (link, answers) = rex.link(Some("block:tree"));
        let next = || match answers.recv_timeout(LIMIT).unwrap() {
            News::Agent(status) => status.map(|status| status.state),
            news => panic!("{news:?}"),
        };

        link.submit(Request::WatchAgent);
        assert_eq!(next(), None, "the first read is always reported");

        rex.answers("status", record("working"));
        assert_eq!(next(), Some(ReportedState::Working));
        rex.answers("status", record("done"));
        assert_eq!(next(), Some(ReportedState::Done));

        link.submit(Request::UnwatchAgent);
        // Answered after the unwatch, so no later read can come before it.
        link.submit(Request::Locate);
        assert_eq!(answers.recv_timeout(LIMIT), Ok(News::Place(None)));
        rex.answers("status", record("error"));
        drop(link);
        assert_eq!(answers.iter().count(), 0);
    }
}
