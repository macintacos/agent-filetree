//! The user's own Neovim, run without a terminal: it describes its screen, which the companion draws
//! beside the tree, and the companion passes on the keys and the mouse. A thread writes to it, and
//! another reads from it, so the UI loop never waits on either.

mod grid;

use std::ffi::{OsStr, OsString};
use std::io::{self, BufReader, BufWriter, Write};
use std::num::NonZeroUsize;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::Context;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use ratatui::layout::{Position, Size};
use rmpv::Value;

use crate::keymap::{Key, KeySequence};
use crate::worker::Worker;
use grid::Grid;
pub use grid::{Colours, CursorShape, Screen};

const SETUP: &str = include_str!("nvim/setup.lua");
/// How long Neovim may take to put its unsaved text in swap files and end.
const END_LIMIT: Duration = Duration::from_secs(3);
/// How much news waits here before Neovim does. More waits in the UI loop's own queue of events.
const NEWS_QUEUE: usize = 8;

/// A place in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spot {
    pub path: PathBuf,
    /// `None` leaves the cursor where Neovim puts it.
    pub line: Option<NonZeroUsize>,
}

/// What a new Neovim starts with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    pub directory: PathBuf,
    pub spot: Spot,
    pub size: Size,
    /// `None` when the terminal has not said its colours.
    pub background: Option<Background>,
    /// The way from Neovim to the tree.
    pub tree_side: TreeSide,
    /// The keys that stay the companion's.
    pub maps: Vec<Map>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Background {
    Light,
    Dark,
}

impl Background {
    fn name(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeSide {
    Left,
    Right,
}

/// A key that runs one of the companion's actions from inside Neovim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Map {
    pub keys: String,
    /// The action's name.
    pub action: &'static str,
    pub description: &'static str,
}

/// Whether `keys` can run the companion's action inside Neovim, where any other key types or edits:
/// a Ctrl chord first, or `]` or `[`, which only move.
#[must_use]
pub fn works_inside(keys: &KeySequence) -> bool {
    keys.events().next().is_some_and(|key| {
        key.modifiers.contains(KeyModifiers::CONTROL)
            || matches!(key.code, KeyCode::Char(']' | '['))
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

impl Button {
    fn name(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Middle => "middle",
        }
    }
}

/// Which way the wheel turned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wheel {
    Up,
    Down,
    Left,
    Right,
}

impl Wheel {
    fn name(self) -> &'static str {
        match self {
            Self::Up => "up",
            Self::Down => "down",
            Self::Left => "left",
            Self::Right => "right",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gesture {
    Press(Button),
    Drag(Button),
    Release(Button),
    Wheel(Wheel),
}

/// Something the mouse did over Neovim's screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mouse {
    pub gesture: Gesture,
    pub modifiers: KeyModifiers,
    /// The cell of the screen.
    pub at: Position,
}

/// Which way to step through a file's changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Next,
    Prev,
}

impl Step {
    /// The action whose key does the same inside.
    fn name(self) -> &'static str {
        match self {
            Self::Next => "next_change",
            Self::Prev => "prev_change",
        }
    }
}

/// What the companion asks of Neovim. All but [`Request::Start`] do nothing while none runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// Start Neovim on a file, once the one before has ended.
    Start(Box<Start>),
    Open(Spot),
    Resize(Size),
    Press(KeyEvent),
    Mouse(Mouse),
    Paste(String),
    Focus(bool),
    /// Go to another change of the file, as its key does inside.
    Step(Step),
    /// Read again the files that changed on disk.
    ReadDisk,
    /// Read again what git holds of the file shown.
    ReadHead,
    SetBackground(Background),
}

/// What Neovim told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum News {
    Screen(Box<Screen>),
    /// It shows a file: the one asked for, or one the user went to inside.
    Shows {
        path: PathBuf,
        by_user: bool,
    },
    /// One of the companion's keys was pressed inside; the action's name.
    Action(String),
    /// How many files hold unsaved edits.
    Unsaved(usize),
    /// It ended, or never started.
    Ended,
}

/// The thread that runs Neovim. Dropping it ends Neovim, which leaves swap files of unsaved text.
#[derive(Debug)]
pub struct Link {
    worker: Worker<Request>,
}

impl Link {
    /// Starts the thread, which runs `program`, a name looked up on `PATH` or a path, when it is
    /// first asked to; what Neovim tells arrives on the returned receiver.
    #[must_use]
    pub fn spawn(program: OsString, colours: Colours) -> (Self, Receiver<News>) {
        let (news, told) = mpsc::sync_channel(NEWS_QUEUE);
        let worker = Worker::spawn(move |queue, _shutdown| {
            let mut running = None;
            for request in queue {
                serve(&mut running, request, &program, colours, &news);
            }
        });

        (Self { worker }, told)
    }

    /// Queues `request` behind those already queued.
    pub fn submit(&self, request: Request) {
        self.worker.submit(request);
    }
}

fn serve(
    running: &mut Option<Process>,
    request: Request,
    program: &OsStr,
    colours: Colours,
    news: &SyncSender<News>,
) {
    if let Request::Start(start) = request {
        // The one before has ended; dropping it reaps it.
        *running = None;
        match Process::start(program, *start, colours, news.clone()) {
            Ok(process) => *running = Some(process),
            Err(error) => {
                tracing::warn!(error = format!("{error:#}"), ?program, "nvim did not start");
                let _ = news.send(News::Ended);
            }
        }
        return;
    }

    if let Some(process) = running
        && let Err(error) = process.ask(request)
    {
        // It has ended, which its reader tells.
        tracing::info!(%error, "nvim took no request");
    }
}

/// A running Neovim.
#[derive(Debug)]
struct Process {
    child: Child,
    input: BufWriter<ChildStdin>,
    reader: Option<JoinHandle<()>>,
}

impl Process {
    fn start(
        program: &OsStr,
        start: Start,
        colours: Colours,
        news: SyncSender<News>,
    ) -> anyhow::Result<Self> {
        let mut child = Command::new(program)
            // With the file, so a config that greets an empty Neovim doesn't.
            .args(["--embed", "--"])
            .arg(&start.spot.path)
            .current_dir(&start.directory)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("starting it")?;
        let input = child.stdin.take().context("no stdin")?;
        let output = child.stdout.take().context("no stdout")?;
        let reader = thread::Builder::new()
            .name("read nvim".to_owned())
            .spawn(move || read(output, colours, &news))
            .context("starting its reader")?;
        let mut process = Self {
            child,
            input: BufWriter::new(input),
            reader: Some(reader),
        };

        process.set_up(start, colours).context("setting it up")?;

        Ok(process)
    }

    fn set_up(&mut self, start: Start, colours: Colours) -> io::Result<()> {
        let is_true_colour = colours == Colours::True;
        let maps = start.maps.iter().map(|map| {
            table([
                ("keys", map.keys.as_str().into()),
                ("action", map.action.into()),
                ("desc", map.description.into()),
            ])
        });
        let edge = match start.tree_side {
            TreeSide::Left => "h",
            TreeSide::Right => "l",
        };
        let mut options = vec![
            ("truecolor", is_true_colour.into()),
            ("edge", edge.into()),
            ("maps", Value::Array(maps.collect())),
        ];
        options.extend(start.background.map(|it| ("background", it.name().into())));

        // Neovim reads the user's config only once a UI attaches.
        self.run_lua(SETUP, vec![table(options)])?;
        let ui = table([
            ("rgb", is_true_colour.into()),
            ("ext_linegrid", true.into()),
            // Or it makes up colours for a config that leaves them to the terminal.
            ("ext_termcolors", true.into()),
        ]);
        let Size { width, height } = start.size;
        self.notify("nvim_ui_attach", vec![width.into(), height.into(), ui])?;

        self.ask(Request::Open(start.spot))
    }

    fn ask(&mut self, request: Request) -> io::Result<()> {
        match request {
            Request::Start(_) => unreachable!("serve starts it"),
            Request::Open(Spot { path, line }) => {
                let line = line.map(|line| Value::from(line.get()));
                let args = [Some(path_value(&path)), line];
                self.call("open", args.into_iter().flatten().collect())?;
            }
            Request::Resize(Size { width, height }) => {
                self.notify("nvim_ui_try_resize", vec![width.into(), height.into()])?;
            }
            Request::Press(key) => {
                if let Some(keys) = notation(key) {
                    self.notify("nvim_input", vec![keys.into()])?;
                }
            }
            Request::Mouse(mouse) => self.notify("nvim_input_mouse", mouse_args(mouse))?,
            Request::Paste(text) => {
                // The -1 says that this is all of it.
                let args = vec![text.into(), false.into(), (-1).into()];
                self.notify("nvim_paste", args)?;
            }
            Request::Focus(has_focus) => {
                self.notify("nvim_ui_set_focus", vec![has_focus.into()])?;
            }
            Request::Step(step) => self.call("step", vec![step.name().into()])?,
            Request::ReadDisk => self.call("read_disk", Vec::new())?,
            Request::ReadHead => self.call("read_head", Vec::new())?,
            Request::SetBackground(background) => {
                self.call("set_background", vec![background.name().into()])?;
            }
        }

        self.input.flush()
    }

    /// Calls `function` of the module that `SETUP` left.
    fn call(&mut self, function: &str, args: Vec<Value>) -> io::Result<()> {
        self.run_lua(&format!("require('agent_filetree').{function}(...)"), args)
    }

    fn run_lua(&mut self, code: &str, args: Vec<Value>) -> io::Result<()> {
        self.notify("nvim_exec_lua", vec![code.into(), Value::Array(args)])
    }

    /// Calls `method` without waiting for what it returns.
    fn notify(&mut self, method: &str, args: Vec<Value>) -> io::Result<()> {
        let message = Value::Array(vec![2.into(), method.into(), Value::Array(args)]);
        rmpv::encode::write_value(&mut self.input, &message)?;

        Ok(())
    }

    /// Whether it has ended by `deadline`.
    fn ends_by(&mut self, deadline: Instant) -> bool {
        loop {
            match self.child.try_wait() {
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(5)),
                Ok(None) => return false,
                Ok(Some(_)) | Err(_) => return true,
            }
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            // On this signal Neovim puts unsaved text in the swap files before it ends.
            if let Ok(pid) = i32::try_from(self.child.id()) {
                let _ = kill(Pid::from_raw(pid), Signal::SIGTERM);
            }
            if !self.ends_by(Instant::now() + END_LIMIT) {
                tracing::warn!("nvim did not end in time");
                let _ = self.child.kill();
                let _ = self.child.wait();
            }
        }

        if let Some(reader) = self.reader.take() {
            // A panic on the thread was already reported by the panic hook.
            let _ = reader.join();
        }
    }
}

/// Reads what Neovim writes until it ends, and tells `news`.
fn read(output: ChildStdout, colours: Colours, news: &SyncSender<News>) {
    let mut output = BufReader::new(output);
    let mut grid = Grid::new(colours);
    while let Ok(message) = rmpv::decode::read_value(&mut output) {
        if let Some(told) = heard(&mut grid, &message)
            && news.send(told).is_err()
        {
            return;
        }
    }

    let _ = news.send(News::Ended);
}

/// What `message` says that the companion acts on. Neovim sends notifications as
/// `[2, name, args]`.
fn heard(grid: &mut Grid, message: &Value) -> Option<News> {
    let [kind, name, args] = message.as_array()?.as_slice() else {
        return None;
    };
    let args = args.as_array().filter(|_| kind.as_u64() == Some(2))?;
    match name.as_str()? {
        "redraw" => grid
            .redraw(args)
            .map(|screen| News::Screen(Box::new(screen))),
        "agent_filetree" => match args.first()?.as_str()? {
            "file" => Some(News::Shows {
                path: OsString::from_vec(bytes(args.get(1)?)?.to_vec()).into(),
                by_user: args.get(2)?.as_bool()?,
            }),
            "action" => Some(News::Action(args.get(1)?.as_str()?.to_owned())),
            "unsaved" => Some(News::Unsaved(usize::try_from(args.get(1)?.as_u64()?).ok()?)),
            _ => None,
        },
        "nvim_error_event" => {
            let message = args.get(1).and_then(Value::as_str);
            tracing::warn!(message, "nvim refused a call");
            None
        }
        _ => None,
    }
}

/// The bytes of a string, which need not be UTF-8.
fn bytes(value: &Value) -> Option<&[u8]> {
    match value {
        Value::String(text) => Some(text.as_bytes()),
        Value::Binary(bytes) => Some(bytes),
        _ => None,
    }
}

fn path_value(path: &Path) -> Value {
    Value::Binary(path.as_os_str().as_bytes().to_vec())
}

fn table<'a>(pairs: impl IntoIterator<Item = (&'a str, Value)>) -> Value {
    let pairs = pairs.into_iter();
    Value::Map(pairs.map(|(name, value)| (name.into(), value)).collect())
}

/// `key` in the notation `nvim_input` reads; `None` for one that has no name in it.
fn notation(mut key: KeyEvent) -> Option<String> {
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        // A terminal sends the same byte for each of these, and crossterm names the digit.
        key.code = match key.code {
            KeyCode::Char('4') => KeyCode::Char('\\'),
            KeyCode::Char('5') => KeyCode::Char(']'),
            KeyCode::Char('6') => KeyCode::Char('^'),
            KeyCode::Char('7') => KeyCode::Char('_'),
            code => code,
        };
    }

    Key::from(&key).notation()
}

fn mouse_args(mouse: Mouse) -> Vec<Value> {
    let (button, action) = match mouse.gesture {
        Gesture::Press(button) => (button.name(), "press"),
        Gesture::Drag(button) => (button.name(), "drag"),
        Gesture::Release(button) => (button.name(), "release"),
        Gesture::Wheel(wheel) => ("wheel", wheel.name()),
    };
    let modifiers: String = [
        (KeyModifiers::CONTROL, 'C'),
        (KeyModifiers::ALT, 'A'),
        (KeyModifiers::SHIFT, 'S'),
    ]
    .into_iter()
    .filter(|&(modifier, _)| mouse.modifiers.contains(modifier))
    .map(|(_, letter)| letter)
    .collect();

    // The 0 is the only grid there is.
    vec![
        button.into(),
        action.into(),
        modifiers.into(),
        0.into(),
        mouse.at.y.into(),
        mouse.at.x.into(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_goes_in_neovims_notation() {
        let plain = KeyModifiers::NONE;
        let ctrl = KeyModifiers::CONTROL;
        for (code, modifiers, expected) in [
            (KeyCode::Char('a'), plain, Some("a")),
            (KeyCode::Char('A'), KeyModifiers::SHIFT, Some("A")),
            (KeyCode::Char(' '), plain, Some("<Space>")),
            (KeyCode::Char('<'), plain, Some("<lt>")),
            (KeyCode::Char('é'), plain, Some("é")),
            (KeyCode::Char('w'), ctrl, Some("<C-w>")),
            (KeyCode::Char('4'), ctrl, Some("<C-\\>")),
            (KeyCode::Char('5'), ctrl, Some("<C-]>")),
            (KeyCode::Char('x'), KeyModifiers::ALT, Some("<A-x>")),
            (KeyCode::BackTab, KeyModifiers::SHIFT, Some("<S-Tab>")),
            (KeyCode::F(5), plain, Some("<F5>")),
            (KeyCode::CapsLock, plain, None),
        ] {
            let key = KeyEvent::new(code, modifiers);

            assert_eq!(notation(key).as_deref(), expected, "{key:?}");
        }
    }

    #[test]
    fn only_chords_and_brackets_stay_the_companions_inside() {
        for (keys, expected) in [
            ("<C-w>w", true),
            ("]f", true),
            ("[c", true),
            ("w", false),
            ("<Tab>", false),
            ("<Space>", false),
            ("ga", false),
        ] {
            assert_eq!(works_inside(&keys.parse().unwrap()), expected, "{keys}");
        }
    }

    #[test]
    fn a_message_of_another_form_says_nothing() {
        let mut grid = Grid::new(Colours::True);
        let told = |name: &str, args: Vec<Value>| {
            Value::Array(vec![2.into(), name.into(), Value::Array(args)])
        };
        for message in [
            Value::Nil,
            Value::Array(vec![1.into(), 1.into(), Value::Nil, Value::Nil]),
            told("agent_filetree", vec![]),
            told("agent_filetree", vec!["file".into()]),
            told("agent_filetree", vec!["later".into(), 1.into()]),
            told("nvim_error_event", vec![0.into(), "why".into()]),
        ] {
            assert_eq!(heard(&mut grid, &message), None, "{message}");
        }

        let file = Value::Binary(b"/w/\xff".to_vec());
        let shows = told("agent_filetree", vec!["file".into(), file, true.into()]);
        assert_eq!(
            heard(&mut grid, &shows),
            Some(News::Shows {
                path: OsStr::from_bytes(b"/w/\xff").into(),
                by_user: true,
            })
        );
    }
}
