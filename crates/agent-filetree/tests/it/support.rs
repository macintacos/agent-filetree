//! Shared fixtures for integration tests: git repos and a fake `OpenCode` service.
//!
//! [`FakeOpenCode`] serves a recorded event stream on 127.0.0.1 behind Basic auth.
//!
//! [`fixture_repo`] builds, on branch `main`:
//!
//! - committed: `README.md` (`hello\n`), `src/main.rs`, `binary.bin` (holds a NUL),
//!   `image.png` (1×1 PNG), `large.txt` (1,100,000 bytes), `.gitignore` (`*.log`),
//!   `link-good` → `README.md`, `link-broken` → `missing.txt`;
//! - conflicted (`UU`): `conflict.txt`, from an unresolved merge of branch `other`;
//! - staged rename (`R`): `old-name.txt` → `new-name.txt`;
//! - untracked: `untracked.txt`; ignored: `ignored.log`.
//!
//! [`tools_project`] builds a clean git worktree holding exactly the files the recorded tool calls
//! name, for a test that replays them or looks their paths up on disk.

use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use agent_filetree::commits;
use agent_filetree::follow::Followed;
use agent_filetree::opencode::TESTED_VERSION;
use agent_filetree::tool_paths::{Entry, RECOGNITION_LIMIT, Unresolved, World, resolve};
use agent_filetree::tree::{RealFs, SortOrder, Tree};
use agent_filetree_core::{Activity, Badge, Kind, Phase, Store};
use base64::prelude::{BASE64_STANDARD, Engine as _};
use tokio::time::timeout;

const PNG: [u8; 70] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x64, 0x60, 0xf8, 0x5f,
    0x0f, 0x00, 0x02, 0x87, 0x01, 0x80, 0xeb, 0x47, 0xba, 0x92, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

pub fn fixture_repo() -> tempfile::TempDir {
    let repo = tempfile::tempdir().unwrap();
    let dir = repo.path();
    let ok = |args: &[&str]| assert!(git(dir, args).status.success(), "git {args:?} failed");

    ok(&["init", "-q", "-b", "main", "."]);
    fs::create_dir(dir.join("src")).unwrap();
    fs::write(dir.join("README.md"), "hello\n").unwrap();
    fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
    fs::write(dir.join("binary.bin"), b"a\0b").unwrap();
    fs::write(dir.join("image.png"), PNG).unwrap();
    fs::write(dir.join("large.txt"), vec![b'x'; 1_100_000]).unwrap();
    fs::write(dir.join(".gitignore"), "*.log\n").unwrap();
    symlink("README.md", dir.join("link-good")).unwrap();
    symlink("missing.txt", dir.join("link-broken")).unwrap();
    fs::write(dir.join("conflict.txt"), "base\n").unwrap();
    fs::write(dir.join("old-name.txt"), "old\n").unwrap();
    ok(&["add", "-A"]);
    ok(&["commit", "-q", "-m", "base"]);

    ok(&["checkout", "-q", "-b", "other"]);
    fs::write(dir.join("conflict.txt"), "theirs\n").unwrap();
    ok(&["commit", "-q", "-am", "theirs"]);
    ok(&["checkout", "-q", "main"]);
    fs::write(dir.join("conflict.txt"), "ours\n").unwrap();
    ok(&["commit", "-q", "-am", "ours"]);
    assert!(!git(dir, &["merge", "other"]).status.success());

    ok(&["mv", "old-name.txt", "new-name.txt"]);
    fs::write(dir.join("untracked.txt"), "u\n").unwrap();
    fs::write(dir.join("ignored.log"), "i\n").unwrap();

    repo
}

/// A git worktree holding the files `tools-hooks.jsonl` and `tools-events.jsonl` name.
pub fn tools_project() -> tempfile::TempDir {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    assert!(git(dir, &["init", "-q"]).status.success());

    for file in [
        "src/app.rs",
        "src/feed.rs",
        "crates/a.rs",
        "crates/b.rs",
        "needle/keep.txt",
        "notes.md",
        "check.sh",
    ] {
        let path = dir.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }

    project
}

/// A command for `program` in `dir` whose git has no inherited `GIT_*` variables, no user config
/// and a neutral identity.
pub fn isolated_command(program: &str, dir: &Path) -> Command {
    let mut cmd = Command::new(program);
    // Git hooks export GIT_DIR and GIT_INDEX_FILE; hk's pre-push runs these tests inside one.
    for (key, _) in std::env::vars_os() {
        if key.as_encoded_bytes().starts_with(b"GIT_") {
            cmd.env_remove(key);
        }
    }

    cmd.current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "fixture")
        .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
        .env("GIT_COMMITTER_NAME", "fixture")
        .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid");
    cmd
}

/// Writes to `path` a script that runs `command`'s program in its environment, with the script's
/// own arguments and folder, for code that takes only a program to run.
pub fn write_script(command: &Command, path: &Path) {
    let quoted = |text: &OsStr| format!("'{}'", text.to_str().unwrap().replace('\'', r"'\''"));
    let environment = command.get_envs().map(|(name, value)| {
        let name = name.to_str().unwrap();
        value.map_or_else(
            || format!("unset {name}\n"),
            |value| format!("export {name}={}\n", quoted(value)),
        )
    });
    let script = format!(
        "#!/bin/sh\n{}exec {} \"$@\"\n",
        environment.collect::<String>(),
        quoted(command.get_program())
    );

    fs::write(path, script).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// Runs git in `dir` through [`isolated_command`].
pub fn git(dir: &Path, args: &[&str]) -> Output {
    isolated_command("git", dir)
        .args(args)
        // Git's default `auto` colour is off when TERM is unset or `dumb`, as on CI.
        .env("TERM", "xterm-256color")
        .output()
        .unwrap()
}

/// [`git`] as a `GitRunner`, so code under test reads no user config.
pub fn isolated_git(dir: &Path, args: &[&str]) -> anyhow::Result<Vec<u8>> {
    let output = git(dir, args);
    anyhow::ensure!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(output.stdout)
}

#[test]
fn fixture_repo_has_every_git_state() {
    let repo = fixture_repo();
    let dir = repo.path();

    let status = git(dir, &["status", "--porcelain=v1", "--ignored"]);
    assert!(status.status.success());
    let status = String::from_utf8(status.stdout).unwrap();
    for line in [
        "UU conflict.txt",
        "R  old-name.txt -> new-name.txt",
        "?? untracked.txt",
        "!! ignored.log",
    ] {
        assert!(
            status.lines().any(|l| l == line),
            "missing {line:?} in:\n{status}"
        );
    }

    assert_eq!(
        std::fs::canonicalize(dir.join("link-good")).unwrap(),
        std::fs::canonicalize(dir.join("README.md")).unwrap(),
    );
    assert!(std::fs::symlink_metadata(dir.join("link-broken")).is_ok());
    assert!(std::fs::metadata(dir.join("link-broken")).is_err());
    assert!(
        std::fs::read(dir.join("image.png"))
            .unwrap()
            .starts_with(b"\x89PNG\r\n\x1a\n")
    );
    assert!(std::fs::read(dir.join("binary.bin")).unwrap().contains(&0));
    assert!(std::fs::metadata(dir.join("large.txt")).unwrap().len() > 1_000_000);
}

#[test]
fn fixture_repo_ignores_an_inherited_git_dir() {
    let decoy = tempfile::tempdir().unwrap();
    let decoy_dir = decoy.path();
    assert!(
        git(decoy_dir, &["init", "-q", "-b", "main", "."])
            .status
            .success()
    );
    fs::write(decoy_dir.join("keep.txt"), "keep\n").unwrap();
    assert!(git(decoy_dir, &["add", "-A"]).status.success());
    assert!(
        git(decoy_dir, &["commit", "-q", "-m", "decoy"])
            .status
            .success()
    );
    let snapshot = |args: &[&str]| git(decoy_dir, args).stdout;
    let before = (
        snapshot(&["rev-parse", "HEAD"]),
        snapshot(&["status", "--porcelain"]),
        snapshot(&["branch", "--list"]),
    );

    let child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "support::fixture_repo_has_every_git_state"])
        .env("GIT_DIR", decoy_dir.join(".git"))
        .env("GIT_WORK_TREE", decoy_dir)
        .output()
        .unwrap();

    assert!(
        child.status.success(),
        "{}",
        String::from_utf8_lossy(&child.stdout)
    );
    let after = (
        snapshot(&["rev-parse", "HEAD"]),
        snapshot(&["status", "--porcelain"]),
        snapshot(&["branch", "--list"]),
    );
    assert_eq!(before, after);
}

/// Parses each non-blank line of `jsonl` as JSON.
pub fn lines(jsonl: &str) -> impl Iterator<Item = serde_json::Value> + '_ {
    jsonl
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).unwrap())
}

/// The Activity `records` give on a disk that holds nothing.
pub fn on_empty_disk(records: Vec<Unresolved>) -> Vec<Activity> {
    resolve(
        records,
        &World {
            entry: &|_| None,
            names: &|_| Vec::new(),
            clock: &Instant::now,
            projects: &|home, _| vec![home.to_path_buf()],
        },
    )
}

/// The Activity `records` give on the real disk when the time to recognize paths is up at once.
pub fn past_the_time_limit(records: Vec<Unresolved>) -> Vec<Activity> {
    let start = Instant::now();
    let is_started = Cell::new(false);

    resolve(
        records,
        &World {
            entry: &|path| {
                let meta = fs::metadata(path).ok()?;
                Some(if meta.is_dir() {
                    Entry::Folder
                } else {
                    Entry::File
                })
            },
            names: &|_| Vec::new(),
            clock: &|| {
                if is_started.replace(true) {
                    start + RECOGNITION_LIMIT
                } else {
                    start
                }
            },
            projects: &|home, _| vec![home.to_path_buf()],
        },
    )
}

/// The kind of a call's record, and the paths its start and its end light.
pub type Lights = (Kind, &'static [&'static str], &'static [&'static str]);

/// What [`lit`] gives for a call that succeeded and lights `lights`.
pub fn expected_lights(lights: &[Lights]) -> Vec<(Kind, Phase, Vec<String>)> {
    let owned = |paths: &[&str]| paths.iter().map(ToString::to_string).collect::<Vec<_>>();
    let starts = lights
        .iter()
        .map(|(kind, start, _)| (*kind, Phase::Started, owned(start)));
    let ends = lights
        .iter()
        .map(|(kind, _, end)| (*kind, Phase::Succeeded, owned(end)));

    starts
        .chain(ends)
        .filter(|(_, _, paths)| !paths.is_empty())
        .collect()
}

/// The kind and phase of each record that lights something, with its paths relative to `project`.
pub fn lit(project: &Path, activity: &[Activity]) -> Vec<(Kind, Phase, Vec<String>)> {
    activity
        .iter()
        .filter(|record| !record.paths.is_empty())
        .map(|record| {
            let paths = record.paths.iter().map(|path| {
                let path = path.strip_prefix(project).unwrap_or(path);
                path.to_str().unwrap().to_owned()
            });
            (record.kind, record.phase, paths.collect())
        })
        .collect()
}

/// The badge `activity` leaves on `file`'s row in a tree of `root`, looked up as the tree view
/// looks it up.
pub fn row_badge(root: &Path, file: &str, activity: &[Activity]) -> Option<Badge> {
    let mut store = Store::default();
    for activity in activity {
        store.apply(activity);
    }
    let tree = Tree::new(root, SortOrder::Name, &RealFs).unwrap();
    let row = tree.path(tree.find(Path::new(file)).unwrap());

    let family = store.family(&activity[0].root_session_id)?;
    family.badges.get(&row).map(|file| file.badge)
}

/// The badge `activity` leaves on `file`, a path relative to `project`.
pub fn badge_in(project: &Path, file: &str, activity: &[Activity]) -> Option<Badge> {
    let path = project.join(file);
    let name = path.file_name().unwrap().to_str().unwrap();

    row_badge(path.parent().unwrap(), name, activity)
}

/// What a commit run by one of [`EDIT_AND_COMMIT`] prints.
pub const COMMIT_OUTPUT: &str = "[main abc1234] wip";

/// Command lines that edit and commit `src/feed.rs`, and the badge the last step leaves on it.
pub const EDIT_AND_COMMIT: [(&str, Badge); 3] = [
    (
        "sed -i.bak s/a/b/ src/feed.rs && git commit -am wip",
        Badge::Committed,
    ),
    (
        "sed -i.bak s/a/b/ src/feed.rs && git commit -am wip && git push",
        Badge::Pushed,
    ),
    (
        "git commit -am wip && sed -i.bak s/a/b/ src/feed.rs",
        Badge::Edited,
    ),
];

/// The badge `activity` leaves on `src/feed.rs` in `project`, when each commit holds that file.
pub fn committed_feed_badge(project: &Path, mut activity: Vec<Activity>) -> Option<Badge> {
    let feed = "src/feed.rs";
    let gap = commits::resolve(&mut activity, |_, _| Ok(vec![project.join(feed)]));

    assert_eq!(gap, None);
    badge_in(project, feed, &activity)
}

/// The rows of the session `root` that still shimmer at `now` once `activity` is folded.
pub fn running<'a>(
    root: &str,
    activity: impl IntoIterator<Item = &'a Activity>,
    now: u64,
) -> Vec<PathBuf> {
    let mut store = Store::default();
    for activity in activity {
        store.apply(activity);
    }
    let touches = &store.family(root).unwrap().touches;
    assert!(!touches.is_empty());

    touches
        .iter()
        .filter(|(_, touches)| touches.iter().any(|touch| touch.is_running(now)))
        .map(|(path, _)| path.clone())
        .collect()
}

/// Replays one `shell` call in a session at `/work/control/sandbox` that ends with `output` and
/// `exit`, run in `workdir`, on a disk that holds nothing.
pub fn shell_call(
    command: &str,
    workdir: &str,
    output: &str,
    exit: Option<i64>,
) -> Vec<agent_filetree_core::Activity> {
    let location = serde_json::json!({ "directory": "/work/control/sandbox" });
    let mut metadata = serde_json::json!({ "status": "completed", "truncated": false });
    if let Some(exit) = exit {
        metadata["exit"] = serde_json::json!(exit);
    }
    let events = [
        serde_json::json!({"created": 1, "type": "session.created", "location": location,
               "data": {"sessionID": "ses_shell", "location": location}}),
        serde_json::json!({"created": 2, "type": "session.tool.input.started", "location": location,
               "data": {"sessionID": "ses_shell", "id": "call_shell", "name": "shell"}}),
        serde_json::json!({"created": 3, "type": "session.tool.called", "location": location,
               "data": {"sessionID": "ses_shell", "id": "call_shell",
                        "input": {"command": command, "workdir": workdir}}}),
        serde_json::json!({"created": 4, "type": "session.tool.success", "location": location,
               "data": {"sessionID": "ses_shell", "id": "call_shell",
                        "content": [{"type": "text", "text": output}], "metadata": metadata}}),
    ];

    let mut adapter = agent_filetree::opencode::Adapter::default();
    let records = events.iter().flat_map(|event| adapter.event(event));
    on_empty_disk(records.collect())
}

/// A session family the backfill routes serve: a root and, optionally, one child, both in
/// `dir`.
pub struct FamilyIds<'a> {
    pub root: &'a str,
    pub child: &'a str,
    pub dir: &'a str,
}

/// The first page of `session`'s assistant messages, newest first.
pub fn messages_path(session: &str) -> String {
    format!("/api/session/{session}/message?type=assistant&order=desc&limit=200")
}

/// The newest turn ends of `session`, newest first.
pub fn turn_ends_path(session: &str) -> String {
    format!("/api/session/{session}/message?type=idle&order=desc&limit=200")
}

/// The page of the messages that mark turns ended at each of `ats`.
pub fn turn_ends_page(ats: &[u64]) -> String {
    let messages: Vec<serde_json::Value> = ats
        .iter()
        .map(|at| {
            serde_json::json!({
                "id": format!("msg_{at}"), "type": "idle", "outcome": "succeeded",
                "time": { "created": at },
            })
        })
        .collect();

    serde_json::json!({ "data": messages, "cursor": {} }).to_string()
}

/// The event of a turn of `session` ending at `created` with `outcome`, which has the recorded
/// events' shape: no location.
pub fn turn_ended(session: &str, outcome: &str, created: u64) -> String {
    serde_json::json!({
        "created": created, "type": format!("session.execution.{outcome}"),
        "data": { "sessionID": session },
    })
    .to_string()
}

pub fn info(id: &str, parent: Option<&str>, dir: &str) -> serde_json::Value {
    let mut info = serde_json::json!({ "id": id, "location": { "directory": dir } });
    if let Some(parent) = parent {
        info["parentID"] = serde_json::json!(parent);
    }
    info
}

/// A completed `read` part.
pub fn settled(id: &str, created: u64) -> serde_json::Value {
    serde_json::json!({
        "type": "tool",
        "id": id,
        "name": "read",
        "state": { "status": "completed", "input": { "path": format!("{id}.txt") }, "content": [], "metadata": {} },
        "time": { "created": created, "ran": created + 1, "completed": created + 2 },
    })
}

/// Routes for `ids`' root and its optional child, each session answering with one message
/// holding its `parts`.
pub fn family(
    ids: &FamilyIds<'_>,
    root_parts: &[serde_json::Value],
    child_parts: Option<&[serde_json::Value]>,
) -> HashMap<String, String> {
    use serde_json::json;
    let FamilyIds { root, child, dir } = *ids;
    let page = |parts: &[serde_json::Value]| {
        json!({ "data": [{ "id": "msg", "type": "assistant", "content": parts }], "cursor": {} })
            .to_string()
    };
    let children: Vec<serde_json::Value> = child_parts
        .iter()
        .map(|_| info(child, Some(root), dir))
        .collect();
    let mut routes = HashMap::from([
        (
            format!("/api/session/{root}"),
            json!({ "data": info(root, None, dir) }).to_string(),
        ),
        (
            format!("/api/session?parentID={root}"),
            json!({ "data": children, "cursor": {} }).to_string(),
        ),
        (messages_path(root), page(root_parts)),
    ]);
    if let Some(child_parts) = child_parts {
        routes.extend([
            (
                format!("/api/session/{child}"),
                json!({ "data": info(child, Some(root), dir) }).to_string(),
            ),
            (
                format!("/api/session?parentID={child}"),
                json!({ "data": [], "cursor": {} }).to_string(),
            ),
            (messages_path(child), page(child_parts)),
        ]);
    }
    routes
}

/// The Basic auth credential the service expects for `password`.
fn basic_credential(password: &str) -> String {
    BASE64_STANDARD.encode(format!("opencode:{password}"))
}

/// Asserts `text` holds `password` neither in plain text nor as its Basic credential.
pub fn assert_secret_absent(text: &str, password: &str) {
    assert!(!text.contains(password), "{text}");
    assert!(!text.contains(&basic_credential(password)), "{text}");
}

/// A fake `OpenCode` service on 127.0.0.1. `GET /api/event` with Basic auth for `opencode`
/// and its password gets `stream` as a server-sent events body, and the connection then
/// stays open until the fake drops, which closes it as a stopping service does. An authorized
/// GET whose request target is a key of its routes gets that JSON body, and any other
/// authorized GET a 404. An authorized PUT or DELETE gets `204 No Content`. Every authorized
/// request is recorded as a [`Call`]. An unauthorized request gets the service's 401.
pub struct FakeOpenCode {
    addr: SocketAddr,
    password: String,
    subscriptions: Arc<AtomicUsize>,
    calls: Arc<Mutex<Vec<Call>>>,
    held: Arc<Mutex<HashMap<String, mpsc::Receiver<()>>>>,
    stopping: Arc<AtomicBool>,
    open_connections: Arc<Mutex<Vec<TcpStream>>>,
    accept_loop: Option<JoinHandle<()>>,
}

/// What [`answer`] shares with the fake across connections.
struct Service {
    auth: String,
    stream: &'static [u8],
    routes: HashMap<String, String>,
    subscriptions: Arc<AtomicUsize>,
    calls: Arc<Mutex<Vec<Call>>>,
    held: Arc<Mutex<HashMap<String, mpsc::Receiver<()>>>>,
}

/// One authorized request a [`FakeOpenCode`] answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    pub method: String,
    pub target: String,
    pub body: String,
}

impl FakeOpenCode {
    pub fn start(password: &str, stream: &'static [u8]) -> Self {
        Self::start_with_routes(password, stream, HashMap::new())
    }

    pub fn start_with_routes(
        password: &str,
        stream: &'static [u8],
        routes: HashMap<String, String>,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let subscriptions = Arc::new(AtomicUsize::new(0));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let held = Arc::new(Mutex::new(HashMap::new()));
        let service = Service {
            auth: format!("Basic {}", basic_credential(password)),
            stream,
            routes,
            subscriptions: Arc::clone(&subscriptions),
            calls: Arc::clone(&calls),
            held: Arc::clone(&held),
        };
        let stopping = Arc::new(AtomicBool::new(false));
        let open_connections = Arc::new(Mutex::new(Vec::new()));
        let accept_loop = thread::spawn({
            let stopping = Arc::clone(&stopping);
            let open_connections = Arc::clone(&open_connections);
            move || {
                for conn in listener.incoming() {
                    if stopping.load(Ordering::SeqCst) {
                        return;
                    }
                    let Ok(conn) = conn else { continue };
                    // A test can end after its follower connects but before it sends a request;
                    // without a timeout, this read would block the accept loop, and `drop` with
                    // it.
                    let _ = conn.set_read_timeout(Some(WAIT));
                    if answer(&conn, &service) {
                        open_connections.lock().unwrap().push(conn);
                    }
                }
            }
        });
        Self {
            addr,
            password: password.to_owned(),
            subscriptions,
            calls,
            held,
            stopping,
            open_connections,
            accept_loop: Some(accept_loop),
        }
    }

    /// Holds the answer to the next request for `target` until the returned sender sends or
    /// drops; other requests are answered meanwhile.
    pub fn hold_route(&self, target: &str) -> mpsc::Sender<()> {
        let (release, held) = mpsc::channel();
        self.held.lock().unwrap().insert(target.to_owned(), held);
        release
    }

    /// Every authorized request target this fake has answered, in order.
    pub fn requests(&self) -> Vec<String> {
        self.calls().into_iter().map(|call| call.target).collect()
    }

    /// Every authorized request this fake has answered, in order.
    pub fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// How many authorized subscriptions this fake has answered.
    pub fn subscriptions(&self) -> usize {
        self.subscriptions.load(Ordering::SeqCst)
    }

    /// Sends `event` to every open `/api/event` subscription, waiting up to a few seconds for
    /// the first to open.
    pub fn push(&self, event: &str) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while self.open_connections.lock().unwrap().is_empty() {
            assert!(
                std::time::Instant::now() < deadline,
                "no subscription to push to"
            );
            thread::sleep(std::time::Duration::from_millis(10));
        }
        for mut conn in self.open_connections.lock().unwrap().iter() {
            let _ = write!(conn, "data: {event}\n\n");
        }
    }

    /// Writes a service file naming this fake, replacing `path` in one step.
    pub fn write_service_file(&self, path: &Path) {
        let json = format!(
            r#"{{"id":"fake","version":"{TESTED_VERSION}","url":"{}","pid":1,"password":"{}"}}"#,
            self.url(),
            self.password
        );
        let staged = path.with_extension("staged");
        fs::write(&staged, json).unwrap();
        fs::rename(&staged, path).unwrap();
    }
}

impl Drop for FakeOpenCode {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::SeqCst);
        // Wakes the accept loop so it sees `stopping`.
        let _ = TcpStream::connect(self.addr);
        if let Some(accept_loop) = self.accept_loop.take() {
            let _ = accept_loop.join();
        }
        for conn in self.open_connections.lock().unwrap().drain(..) {
            let _ = conn.shutdown(Shutdown::Both);
        }
    }
}

/// Reads one request: its head lines, then its full `content-length` body.
fn read_request(conn: &TcpStream) -> (Vec<String>, String) {
    let mut reader = BufReader::new(conn);
    let head: Vec<String> = reader
        .by_ref()
        .lines()
        .map_while(Result::ok)
        .take_while(|line| !line.is_empty())
        .collect();
    let length = head
        .iter()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse().ok())
        .unwrap_or(0);
    let mut body = vec![0; length];
    let _ = reader.read_exact(&mut body);
    (head, String::from_utf8_lossy(&body).into_owned())
}

/// Answers one request; returns whether it was an authorized subscription.
fn answer(conn: &TcpStream, service: &Service) -> bool {
    // Read the body even before a 401: closing on unread bytes can reset the connection.
    let (head, body) = read_request(conn);
    let request_line = head
        .first()
        .and_then(|line| line.split_once(' '))
        .and_then(|(method, rest)| Some((method, rest.split_once(' ')?.0)));
    let authorized = head.iter().any(|line| {
        line.split_once(':').is_some_and(|(name, value)| {
            name.eq_ignore_ascii_case("authorization") && value.trim() == service.auth
        })
    });
    let mut conn = conn;
    if let Some((method, target)) = request_line.filter(|_| authorized) {
        let target = target.to_owned();
        service.calls.lock().unwrap().push(Call {
            method: method.to_owned(),
            target: target.clone(),
            body,
        });
        if matches!(method, "PUT" | "DELETE") {
            let _ = conn.write_all(b"HTTP/1.1 204 No Content\r\nconnection: close\r\n\r\n");
            return false;
        }
        if target == "/api/event" {
            service.subscriptions.fetch_add(1, Ordering::SeqCst);
            let _ = conn.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncache-control: no-cache\r\nconnection: close\r\n\r\n");
            let _ = conn.write_all(service.stream);
            return true;
        }
        let (status, body) = service.routes.get(&target).map_or(
            (
                "404 Not Found",
                r#"{"_tag":"NotFoundError","message":"Not found"}"#,
            ),
            |body| ("200 OK", body.as_str()),
        );
        let response = format!(
            "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        match service.held.lock().unwrap().remove(&target) {
            Some(released) => {
                let mut conn = conn.try_clone().unwrap();
                thread::spawn(move || {
                    let _ = released.recv();
                    let _ = conn.write_all(response.as_bytes());
                });
            }
            None => {
                let _ = conn.write_all(response.as_bytes());
            }
        }
        false
    } else {
        let _ = conn.write_all(b"HTTP/1.1 401 Unauthorized\r\ncontent-type: application/json\r\ncontent-length: 64\r\nconnection: close\r\n\r\n{\"_tag\":\"UnauthorizedError\",\"message\":\"Authentication required\"}");
        false
    }
}

/// A pane reporter's socket: each client gets the last published line on connect.
pub struct FakeReporter {
    socket: PathBuf,
    last: Arc<Mutex<Option<String>>>,
    clients: Arc<Mutex<Vec<UnixStream>>>,
    stopping: Arc<AtomicBool>,
    accept_loop: Option<JoinHandle<()>>,
}

impl FakeReporter {
    /// Serves on `socket`, creating its parent directory; binding again at a closed
    /// reporter's path is a hot reload's new socket.
    pub fn bind(socket: &Path) -> Self {
        fs::create_dir_all(socket.parent().unwrap()).unwrap();
        // Bound elsewhere, because a watcher that hears of the path before it listens is refused.
        let staged = socket.with_extension("new");
        let listener = UnixListener::bind(&staged).unwrap();
        fs::rename(&staged, socket).unwrap();
        let last = Arc::new(Mutex::new(None::<String>));
        let clients = Arc::new(Mutex::new(Vec::new()));
        let stopping = Arc::new(AtomicBool::new(false));
        let accept_loop = thread::spawn({
            let (last, clients, stopping) = (
                Arc::clone(&last),
                Arc::clone(&clients),
                Arc::clone(&stopping),
            );
            move || {
                for conn in listener.incoming() {
                    if stopping.load(Ordering::SeqCst) {
                        return;
                    }
                    let Ok(mut conn) = conn else { continue };
                    let last = last.lock().unwrap();
                    if let Some(line) = last.as_ref() {
                        let _ = writeln!(conn, "{line}");
                    }
                    clients.lock().unwrap().push(conn);
                }
            }
        });
        Self {
            socket: socket.to_owned(),
            last,
            clients,
            stopping,
            accept_loop: Some(accept_loop),
        }
    }

    /// Writes `line` to every client and keeps it for the next to connect.
    pub fn publish(&self, line: &str) {
        let mut last = self.last.lock().unwrap();
        for client in self.clients.lock().unwrap().iter_mut() {
            let _ = writeln!(client, "{line}");
        }
        *last = Some(line.to_owned());
    }

    /// Drops every client and removes the socket, as a hot reload does.
    pub fn close(mut self) {
        self.shut_down();
    }

    fn shut_down(&mut self) {
        let Some(accept_loop) = self.accept_loop.take() else {
            return;
        };
        self.stopping.store(true, Ordering::SeqCst);
        // Wakes the accept loop so it sees `stopping`.
        let _ = UnixStream::connect(&self.socket);
        let _ = accept_loop.join();
        for client in self.clients.lock().unwrap().drain(..) {
            let _ = client.shutdown(Shutdown::Both);
        }
        let _ = fs::remove_file(&self.socket);
    }
}

impl Drop for FakeReporter {
    fn drop(&mut self) {
        self.shut_down();
    }
}

/// How long a follower test waits for a message it expects.
pub const WAIT: Duration = Duration::from_secs(5);
/// How long a follower test waits to be sure a message doesn't come.
pub const QUIET: Duration = Duration::from_millis(500);

pub async fn next(out: &mut tokio::sync::mpsc::Receiver<Followed>) -> Followed {
    timeout(WAIT, out.recv())
        .await
        .expect("the follower should send in time")
        .expect("the follower stopped")
}

/// The next message that isn't a connection change.
pub async fn next_but_connection(out: &mut tokio::sync::mpsc::Receiver<Followed>) -> Followed {
    loop {
        match next(out).await {
            Followed::Connection(_) => {}
            followed => return followed,
        }
    }
}

/// Every Activity batch up to the one holding `call`'s success, flattened.
pub async fn activity_until(
    out: &mut tokio::sync::mpsc::Receiver<Followed>,
    call: &str,
) -> Vec<Activity> {
    let mut all = Vec::new();
    loop {
        match next_but_connection(out).await {
            Followed::Activity(batch) => {
                let done = batch
                    .iter()
                    .any(|a| a.call_id == call && a.phase == Phase::Succeeded);
                all.extend(batch);
                if done {
                    return all;
                }
            }
            other => panic!("expected Activity, got {other:?}"),
        }
    }
}

/// Each run of lines' call id, once per run.
pub fn calls(activity: &[Activity]) -> Vec<&str> {
    let mut calls: Vec<&str> = activity.iter().map(|a| a.call_id.as_str()).collect();
    calls.dedup();
    calls
}

pub async fn assert_no_activity(out: &mut tokio::sync::mpsc::Receiver<Followed>) {
    let quiet = timeout(QUIET, async {
        loop {
            if let Followed::Activity(batch) = next(out).await {
                return batch;
            }
        }
    })
    .await;
    assert!(quiet.is_err(), "unexpected Activity: {quiet:?}");
}
