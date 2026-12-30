use std::env;
use std::fs::{self, File};
use std::io::{PipeReader, PipeWriter, Read, Write};
use std::num::NonZeroUsize;
use std::os::fd::AsFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use nix::fcntl::{FcntlArg, FdFlag, fcntl};
use nix::pty::{Winsize, openpty};
use nix::sys::select::{FdSet, select};
use nix::sys::signal::{Signal, kill};
use nix::sys::stat::Mode;
use nix::unistd::{Pid, mkfifo};
use tempfile::TempDir;

use agent_filetree::claude::{self, SessionId};
use agent_filetree::theme;
use agent_filetree_core::{Activity, Prompted, Reference, Replied, channel_paths};

use crate::support::{FakeOpenCode, FakeReporter, assert_secret_absent, fixture_repo, git};

const LEAVE_ALTERNATE_SCREEN: &str = "\x1b[?1049l";
const DISABLE_MOUSE: &str = "\x1b[?1000l";
const ENABLE_FOCUS: &str = "\x1b[?1004h";
const DISABLE_FOCUS: &str = "\x1b[?1004l";
/// What holds the terminal's picture until the frame is whole, and what shows it.
const HOLD: &str = "\x1b[?2026h";
const SHOW: &str = "\x1b[?2026l";
const WIPE: &str = "\x1b[2J";
/// The header shows the root directory's name once the first frame is drawn.
const ROOT_NAME: &str = "tree-root";
/// A file in the root, which the tree lists.
const ROOT_FILE: &str = "root-file.txt";
/// The ground of an unfocused pane's cursor row in Van Helsing, and in Alucard.
const VAN_HELSING_HOVER: &str = "48;2;28;29;31";
const ALUCARD_HOVER: &str = "48;2;232;230;227";
/// How long to wait for something that must happen; long, because a busy machine is slow.
const LIMIT: Duration = Duration::from_secs(30);

/// The sequence that sets the terminal's title to `text`.
fn title(text: &str) -> String {
    format!("\x1b]0;{text}\x07")
}

/// The companion running under a pseudo-terminal, with everything it writes collected.
struct Companion {
    child: Child,
    terminal: Option<File>,
    reader: Option<Reader>,
    chunks: mpsc::Receiver<Vec<u8>>,
    output: Vec<u8>,
    sandbox: TempDir,
    /// The `XDG_STATE_HOME` it was started with.
    state: PathBuf,
}

/// The thread copying the pty's output into `chunks`; dropping `stop` ends it.
struct Reader {
    stop: PipeWriter,
    thread: JoinHandle<()>,
}

impl Companion {
    fn start(args: &[&str], env: &[(&str, &str)]) -> Self {
        Self::start_at(None, args, env)
    }

    /// Starts at `root`, or at the sandbox's own fixture root when `None`.
    fn start_at(root: Option<&Path>, args: &[&str], env: &[(&str, &str)]) -> Self {
        let sandbox = tempfile::tempdir().unwrap();
        fs::create_dir(sandbox.path().join(ROOT_NAME)).unwrap();
        fs::write(sandbox.path().join(ROOT_NAME).join(ROOT_FILE), "").unwrap();
        fs::create_dir(sandbox.path().join(ROOT_NAME).join("folder")).unwrap();
        fs::write(
            sandbox.path().join(ROOT_NAME).join("folder/lines.txt"),
            "line\n".repeat(3_000),
        )
        .unwrap();
        let size = Winsize {
            ws_row: 24,
            ws_col: 80,
            ws_xpixel: 80 * 19,
            ws_ypixel: 24 * 38,
        };
        let pty = openpty(Some(&size), None).unwrap();
        // openpty leaves the master inheritable; a companion holding it could never see a hangup.
        fcntl(&pty.master, FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC)).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_agent-filetree"));
        command
            .arg("--root")
            .arg(root.map_or_else(|| sandbox.path().join(ROOT_NAME), Path::to_path_buf))
            .args(args)
            .env("XDG_STATE_HOME", sandbox.path().join("state"))
            .env("XDG_CONFIG_HOME", sandbox.path().join("config"))
            // Inside Rex, an inherited block would let `e` and `t` open panes in the developer's
            // own session.
            .env_remove("REX_BLOCK")
            .env_remove("NO_COLOR")
            .envs(env.iter().copied())
            .stdin(Stdio::from(pty.slave.try_clone().unwrap()))
            .stdout(Stdio::from(pty.slave.try_clone().unwrap()))
            .stderr(Stdio::from(pty.slave));
        let child = command.spawn().unwrap();
        let state = env
            .iter()
            .find(|(name, _)| *name == "XDG_STATE_HOME")
            .map_or_else(
                || sandbox.path().join("state"),
                |(_, value)| PathBuf::from(value),
            );
        // Closes this process's copies of the pty's child end, so the reader sees EOF when the companion exits.
        drop(command);
        let terminal = File::from(pty.master);
        let (stop_rx, stop) = std::io::pipe().unwrap();
        let (sink, chunks) = mpsc::channel();
        let master = terminal.try_clone().unwrap();
        let thread = thread::spawn(move || copy_output(&master, &stop_rx, &sink));
        Self {
            child,
            terminal: Some(terminal),
            reader: Some(Reader { stop, thread }),
            chunks,
            output: Vec::new(),
            state,
            sandbox,
        }
    }

    fn text(&mut self) -> String {
        self.output.extend(self.chunks.try_iter().flatten());
        String::from_utf8_lossy(&self.output).into_owned()
    }

    fn wait_for_first_frame(&mut self) {
        self.wait_for(ROOT_NAME);
    }

    /// Waits for one word, never a phrase: ratatui's diff writes cursor moves between words.
    fn wait_for(&mut self, word: &str) {
        assert!(
            self.shows_within(word, LIMIT),
            "{word:?} never drawn: {:?}",
            self.text()
        );
    }

    /// Waits until `word` was last drawn in the foreground the SGR code `colour` sets.
    fn wait_for_colour(&mut self, word: &str, colour: &str) {
        let deadline = Instant::now() + LIMIT;
        while foreground_of_last(&self.text(), word) != Some(colour) {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let Ok(chunk) = self.chunks.recv_timeout(remaining) else {
                panic!("{word:?} never drawn in {colour}: {:?}", self.text());
            };
            self.output.extend(chunk);
        }
    }

    /// Waits until `count` frames have been drawn.
    fn wait_for_frames(&mut self, count: usize) {
        let deadline = Instant::now() + LIMIT;
        while self.text().matches(SHOW).count() < count {
            assert!(Instant::now() < deadline, "too few frames");
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// How much it has drawn, once it has drawn nothing for half a second.
    fn settled_len(&mut self) -> usize {
        let deadline = Instant::now() + LIMIT;
        let mut len = self.text().len();
        loop {
            thread::sleep(Duration::from_millis(500));
            let now = self.text().len();
            if now == len {
                return len;
            }
            assert!(Instant::now() < deadline, "still drawing");
            len = now;
        }
    }

    /// Whether one word is drawn within `within`.
    fn shows_within(&mut self, word: &str, within: Duration) -> bool {
        let deadline = Instant::now() + within;
        while !self.text().contains(word) {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let Ok(chunk) = self.chunks.recv_timeout(remaining) else {
                return false;
            };
            self.output.extend(chunk);
        }

        true
    }

    fn press(&mut self, bytes: &[u8]) {
        self.terminal.as_ref().unwrap().write_all(bytes).unwrap();
    }

    /// Makes the terminal `columns` wide.
    fn resize(&self, columns: u16) {
        let resized = Command::new("stty")
            .args(["cols", &columns.to_string()])
            .stdin(self.terminal.as_ref().unwrap().try_clone().unwrap())
            .status()
            .unwrap();
        assert!(resized.success());
        // The pty is not the companion's controlling terminal, so nothing signals it.
        self.signal(Signal::SIGWINCH);
    }

    fn signal(&self, signal: Signal) {
        kill(
            Pid::from_raw(i32::try_from(self.child.id()).unwrap()),
            signal,
        )
        .unwrap();
    }

    /// Closes every handle on the pty's terminal end, as closing the split does.
    fn hang_up(&mut self) {
        if let Some(Reader { stop, thread }) = self.reader.take() {
            drop(stop);
            thread.join().unwrap();
        }
        self.terminal = None;
    }

    fn wait_for_exit(&mut self, within: Duration) -> ExitStatus {
        let deadline = Instant::now() + within;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                if let Some(Reader { stop, thread }) = self.reader.take() {
                    thread.join().unwrap();
                    drop(stop);
                }
                return status;
            }
            assert!(
                Instant::now() < deadline,
                "still running after {within:?}: {}",
                self.log()
            );
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// Waits until the log contains `text`, and returns the log.
    fn wait_for_log(&self, text: &str, within: Duration) -> String {
        let deadline = Instant::now() + within;
        loop {
            let log = self.log();
            if log.contains(text) {
                return log;
            }
            assert!(
                Instant::now() < deadline,
                "no {text:?} in the log after {within:?}: {log}"
            );
            thread::sleep(Duration::from_millis(50));
        }
    }

    fn log(&self) -> String {
        let logs: Vec<_> = fs::read_dir(self.state.join("agent-filetree/logs"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(logs.len(), 1, "{logs:?}");
        let name = logs[0].file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            name.starts_with("agent-filetree.")
                && logs[0].extension().is_some_and(|ext| ext == "log"),
            "{name}"
        );
        fs::read_to_string(&logs[0]).unwrap()
    }
}

impl Drop for Companion {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.hang_up();
    }
}

/// Copies `master`'s output to `sink` until it reaches EOF or `stop` closes.
fn copy_output(mut master: &File, stop: &PipeReader, sink: &mpsc::Sender<Vec<u8>>) {
    let mut buf = [0u8; 4096];
    loop {
        // select, not poll: macOS poll does not support tty devices.
        let mut ready = FdSet::new();
        ready.insert(master.as_fd());
        ready.insert(stop.as_fd());
        select(None, &mut ready, None, None, None).unwrap();
        if ready.contains(stop.as_fd()) {
            return;
        }
        match master.read(&mut buf) {
            Ok(n @ 1..) => {
                let _ = sink.send(buf[..n].to_vec());
            }
            _ => return,
        }
    }
}

/// A process killed when the test ends, pass or fail.
struct KillOnDrop(Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn assert_quits_and_restores(mut companion: Companion, quit: impl FnOnce(&mut Companion)) {
    companion.wait_for_first_frame();
    quit(&mut companion);
    let status = companion.wait_for_exit(LIMIT);
    assert!(status.success(), "{status:?}");
    assert!(companion.text().contains(LEAVE_ALTERNATE_SCREEN));
    assert!(companion.text().contains(DISABLE_MOUSE));
    assert!(companion.text().contains(ENABLE_FOCUS));
    assert!(companion.text().contains(DISABLE_FOCUS));
}

fn assert_exits_cleanly_after_hangup(mut companion: Companion, quit: impl FnOnce(&mut Companion)) {
    companion.wait_for_first_frame();
    companion.hang_up();
    quit(&mut companion);
    let status = companion.wait_for_exit(LIMIT);
    let log = companion.log();
    assert!(status.success(), "{status:?}: {log}");
    assert!(!log.contains("panicked"), "{log}");
}

#[test]
fn quits_on_q_and_restores_the_terminal() {
    assert_quits_and_restores(Companion::start(&[], &[]), |c| {
        c.press(b"q");
    });
}

#[test]
fn the_pane_is_titled_with_the_projects_name_until_it_quits() {
    let mut companion = Companion::start(&[], &[]);
    companion.wait_for(&title(ROOT_NAME));

    companion.press(b"q");

    assert!(companion.wait_for_exit(LIMIT).success());
    let text = companion.text();
    assert!(
        text.rfind(&title("")) > text.rfind(&title(ROOT_NAME)),
        "{text:?}"
    );
}

#[test]
fn the_panes_title_starts_with_the_icon_the_config_names() {
    let config_home = config_home("[theme]\nglyphs = \"text\"\n\n[pane]\ntitle_icon = \"🌲\"\n");
    let config_home = config_home.path().to_str().unwrap();

    let mut companion = Companion::start(&[], &[("XDG_CONFIG_HOME", config_home)]);

    companion.wait_for(&title(&format!("🌲 {ROOT_NAME}")));
}

#[test]
fn a_tree_inside_a_project_git_cannot_read_shows_the_project_and_its_path_there() {
    let sandbox = tempfile::tempdir().unwrap();
    let project = sandbox.path().join("monorepo");
    let root = project.join("packages/inner");
    fs::create_dir_all(&root).unwrap();
    // git fails on an empty `.git`, so only the filesystem can name the project.
    fs::create_dir(project.join(".git")).unwrap();

    let mut companion = Companion::start_at(Some(&root), &[], &[]);

    companion.wait_for("monorepo");
    companion.wait_for("packages/inner");
}

#[test]
fn a_new_size_never_shows_the_wiped_screen() {
    let mut companion = Companion::start(&[], &[]);
    companion.wait_for(ROOT_FILE);
    companion.text();
    companion.output.clear();

    companion.resize(60);
    companion.wait_for(ROOT_FILE);

    let text = companion.text();
    let frame = text.split(SHOW).find(|frame| frame.contains(WIPE)).unwrap();
    let [held, wiped, drawn] = [HOLD, WIPE, ROOT_FILE].map(|part| frame.find(part));
    assert!(held.is_some() && held < wiped && wiped < drawn, "{text:?}");
}

#[test]
fn falls_back_to_halfblocks_when_the_terminal_does_not_answer() {
    assert_quits_and_restores(Companion::start(&[], &[]), |c| {
        c.wait_for_log("protocol=Halfblocks", LIMIT);
        c.press(b"q");
    });
}

/// The foreground, the background and slots 0–15, as a terminal reports them.
fn colour_replies(foreground: &str, background: &str, slots: [&str; 16]) -> String {
    let slots = slots
        .iter()
        .enumerate()
        .map(|(slot, colour)| format!("\x1b]4;{slot};rgb:{colour}\x07"));

    let mut replies = format!("\x1b]10;rgb:{foreground}\x07\x1b]11;rgb:{background}\x07");
    replies.extend(slots);
    replies
}

/// The replies of a terminal in Van Helsing, a dark theme.
fn van_helsing_replies() -> String {
    colour_replies(
        "f8/f8/f2",
        "0b/0d/0f",
        [
            "22/21/2c", "ff/95/80", "8a/ff/80", "ff/ff/80", "95/80/ff", "ff/80/bf", "80/ff/ea",
            "f8/f8/f2", "70/8c/a9", "ff/aa/99", "a2/ff/99", "ff/ff/99", "aa/99/ff", "ff/99/cc",
            "99/ff/ee", "ff/ff/ff",
        ],
    )
}

/// The replies of a terminal in Alucard, a light theme.
fn alucard_replies() -> String {
    colour_replies(
        "1f/1f/1f",
        "f7/f5/f2",
        [
            "f7/f5/f2", "de/12/1d", "14/71/0a", "c0/25/ba", "77/4c/fb", "c7/0f/6f", "0c/77/a7",
            "1f/1f/1f", "63/5d/97", "f8/16/22", "19/8d/0c", "db/44/d3", "86/6e/fc", "e4/13/80",
            "11/8d/c5", "2c/2b/31",
        ],
    )
}

/// Starts with `env` in a terminal that answers in Van Helsing's colours, and waits for their
/// band.
fn start_in_van_helsing(env: &[(&str, &str)]) -> Companion {
    let mut companion = Companion::start(&[], env);

    // Sent before the companion asks: a busy machine could miss its 200 ms limit otherwise.
    companion.press(van_helsing_replies().as_bytes());
    companion.press(b"\x1b[?62;22c");
    companion.wait_for("\x1b[5n");
    companion.press(b"\x1b[0n");

    companion.wait_for("48;2;35;36;38");
    companion
}

/// Everything a companion started with `env` writes until it quits, in a terminal that shows
/// pictures and reports the colours in `colours`.
fn output_with_pictures(colours: &str, env: &[(&str, &str)]) -> String {
    let mut companion = Companion::start(&[], env);
    companion.press(colours.as_bytes());
    companion.press(b"\x1b[?62;22c");
    companion.wait_for("\x1b[5n");
    companion.press(b"\x1b_Gi=31;OK\x1b\\\x1b[6;38;19t\x1b[0n");
    companion.wait_for_first_frame();

    companion.press(b"jq");
    let status = companion.wait_for_exit(LIMIT);
    assert!(status.success(), "{status:?}");

    companion.text()
}

#[test]
fn round_corners_show_with_their_frame_and_go_when_it_quits() {
    let output = output_with_pictures(&van_helsing_replies(), &[]);

    let mut updates = output.split(HOLD);
    let before = updates.next().unwrap();
    assert!(!before.contains("\x1b_Ga="), "{before:?}");
    let first = updates.next().unwrap();
    let (frame, _) = first.split_once(SHOW).unwrap();
    assert!(frame.contains("48;2;35;36;38"), "the band: {frame:?}");
    let shown_at = |z: &str| frame.matches(&format!(",z={z},C=1")).count();
    assert_eq!(shown_at("1"), 2, "each end of the row: {frame:?}");
    assert_eq!(shown_at("-1"), 2, "the room above and below: {frame:?}");
    assert_eq!(shown_at("2"), 4, "each end of that room: {frame:?}");

    let (shown, after) = output.rsplit_once(SHOW).unwrap();
    let (cleared, _) = after.split_once("\x1b[?1049l").unwrap();
    assert_eq!(
        cleared.matches("\x1b_Ga=d,d=I").count(),
        shown.matches("\x1b_Ga=t").count(),
        "{cleared:?}"
    );
}

#[test]
fn nothing_is_sent_for_corners_that_cannot_be_round() {
    let text_glyphs = config_home("[theme]\nglyphs = \"text\"\n");
    let text_glyphs = text_glyphs.path().to_str().unwrap();
    let colours = van_helsing_replies();

    for (colours, env) in [
        (colours.as_str(), ("XDG_CONFIG_HOME", text_glyphs)),
        ("", ("NO_COLOR", "1")),
        ("", ("LANG", "C.UTF-8")),
        (colours.as_str(), ("TERM_PROGRAM", "tmux")),
    ] {
        let output = output_with_pictures(colours, &[env]);
        assert!(!output.contains("\x1b_Ga="), "{env:?}: {output:?}");
    }

    let mut without_pictures = start_in_van_helsing(&[]);
    without_pictures.press(b"jq");
    without_pictures.wait_for_exit(LIMIT);
    let output = without_pictures.text();
    assert!(!output.contains("\x1b_Ga="), "{output:?}");
}

/// Clears `output`, reports a focus gain, and waits for the last colour query it brings.
fn gain_focus(companion: &mut Companion) {
    companion.output.clear();
    companion.press(b"\x1b[I");
    companion.wait_for("\x1b]4;15;?");
}

#[test]
fn draws_the_cursor_band_from_the_terminals_colours() {
    start_in_van_helsing(&[]);
}

#[test]
fn the_cursor_band_follows_a_theme_switch_on_focus() {
    let mut companion = start_in_van_helsing(&[]);

    gain_focus(&mut companion);
    companion.press(alucard_replies().as_bytes());
    companion.wait_for("48;2;225;224;221");

    companion.press(b"q");
    let status = companion.wait_for_exit(LIMIT);
    assert!(status.success(), "{status:?}");
}

#[test]
fn an_unfocused_tree_keeps_asking_for_the_colours() {
    let mut companion = start_in_van_helsing(&[]);

    companion.press(b"\x1b[O");
    for _ in 0..2 {
        companion.wait_for("\x1b]4;15;?");
        companion.output.clear();
    }
    companion.press(alucard_replies().as_bytes());

    companion.wait_for(ALUCARD_HOVER);
}

#[test]
fn a_palette_override_shows_on_the_cursor_row() {
    let config_home = config_home("[theme.palette]\ncyan = \"#f0e0d0\"\n");
    let config_home = config_home.path().to_str().unwrap();

    let mut companion = start_in_van_helsing(&[("XDG_CONFIG_HOME", config_home)]);

    // The keys on the `?` palette's cursor row, on the band.
    companion.press(b"?");
    companion.wait_for("38;2;240;224;208;48;2;35;36;38");
}

#[test]
fn a_palette_override_survives_a_theme_switch() {
    let config_home = config_home("[theme.palette]\ncyan = \"#102030\"\n");
    let config_home = config_home.path().to_str().unwrap();
    let mut companion = start_in_van_helsing(&[("XDG_CONFIG_HOME", config_home)]);

    gain_focus(&mut companion);
    companion.press(alucard_replies().as_bytes());

    // The keys on the `?` palette's cursor row, on Alucard's band.
    companion.wait_for("48;2;225;224;221");
    companion.press(b"?");
    companion.wait_for("38;2;16;32;48;48;2;225;224;221");
}

#[test]
fn a_silent_start_gets_its_band_on_focus() {
    let mut companion = Companion::start(&[], &[]);
    companion.wait_for("\x1b[7m");

    gain_focus(&mut companion);
    companion.press(van_helsing_replies().as_bytes());

    companion.wait_for("48;2;35;36;38");
}

#[test]
fn an_unanswered_re_read_keeps_the_band_and_the_next_key() {
    let mut companion = start_in_van_helsing(&[]);

    gain_focus(&mut companion);
    // Whatever the first frame still had to write came before the query, so it goes too.
    companion.output.clear();
    companion.press(b"j");
    companion.wait_for("48;2;35;36;38");

    companion.press(b"q");
    let status = companion.wait_for_exit(LIMIT);
    assert!(status.success(), "{status:?}");
}

#[test]
fn a_late_colour_reply_presses_no_key() {
    let mut companion = Companion::start(&[], &[]);
    companion.wait_for_first_frame();

    companion.press(b"\x1b]11;rgb:0b0b/0d0d/0f0f\x1b\\");
    companion.press(b"\x1b]11;rgb:0b0b/0d0d/0f0f\x07");
    // Read as keys, the reply's `/` would open the search, which would take the `q`.
    companion.press(b"q");

    let status = companion.wait_for_exit(LIMIT);
    assert!(status.success(), "{status:?}");
}

#[test]
fn a_late_answer_draws_the_cursor_band() {
    let mut companion = Companion::start(&[], &[]);
    companion.wait_for("\x1b[7m");

    companion.press(van_helsing_replies().as_bytes());
    companion.wait_for("48;2;35;36;38");

    companion.press(b"q");
    let status = companion.wait_for_exit(LIMIT);
    assert!(status.success(), "{status:?}");
}

#[test]
fn escape_still_works_while_late_replies_are_filtered() {
    let mut companion = Companion::start(&[], &[]);
    companion.wait_for_first_frame();

    companion.press(b"/");
    companion.press(b"\x1b");
    // Sent at once, crossterm would read the two as Alt+q.
    thread::sleep(Duration::from_millis(100));
    companion.press(b"q");

    let status = companion.wait_for_exit(LIMIT);
    assert!(status.success(), "{status:?}");
}

#[test]
fn a_silent_terminal_gets_a_reverse_video_cursor_row() {
    let mut companion = Companion::start(&[], &[]);

    companion.wait_for("\x1b[7m");

    let text = companion.text();
    assert!(!text.contains("48;2;"), "{text:?}");
}

#[test]
fn no_color_leaves_the_terminal_unasked() {
    let mut companion = Companion::start(&[], &[("NO_COLOR", "1")]);

    companion.wait_for_first_frame();
    companion.press(b"\x1b[I");
    companion.press(b"q");
    companion.wait_for_exit(LIMIT);

    let text = companion.text();
    assert!(!text.contains("\x1b]11;?"), "{text:?}");
}

#[test]
fn no_color_keeps_the_cursor_row_in_reverse_video() {
    let mut companion = Companion::start(&[], &[("NO_COLOR", "1")]);
    companion.wait_for("\x1b[7m");
    companion.wait_for(ROOT_FILE);

    let text = companion.text();
    let (_, reversed) = text.split_once("\x1b[7m").unwrap();
    let (reversed, _) = reversed.split_once('\x1b').unwrap();
    assert!(reversed.contains("folder"), "{text:?}");
}

#[test]
fn quits_on_a_remapped_quit_key() {
    let config_home = config_home("[keymap]\nquit = [\"x\"]\n");
    let config_home = config_home.path().to_str().unwrap();

    assert_quits_and_restores(
        Companion::start(&[], &[("XDG_CONFIG_HOME", config_home)]),
        |c| {
            c.press(b"x");
        },
    );
}

/// An `XDG_CONFIG_HOME` whose config file holds `text`.
fn config_home(text: &str) -> TempDir {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("agent-filetree");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("config.toml"), text).unwrap();

    home
}

/// The Nerd Font set's closed folder.
const NERD_FOLDER: &str = "\u{f07b}";
/// The Plain set's closed folder.
const PLAIN_FOLDER: &str = "\u{25b8}";

/// Starts on `config` in a terminal that isn't `dumb` or `linux`, under the locale `lc_all`.
fn start_with_locale(config: &str, lc_all: &str) -> Companion {
    let config_home = config_home(config);
    let mut companion = Companion::start(
        &[],
        &[
            ("XDG_CONFIG_HOME", config_home.path().to_str().unwrap()),
            ("TERM", "xterm-256color"),
            ("LC_ALL", lc_all),
        ],
    );

    // The config must outlive start-up, and the root file is drawn after the folder.
    companion.wait_for(ROOT_FILE);
    companion
}

#[test]
fn draws_the_glyph_set_the_config_names() {
    let mut companion = start_with_locale("[theme]\nglyphs = \"plain\"\n", "en_US.UTF-8");

    let text = companion.text();
    assert!(text.contains(PLAIN_FOLDER), "{text:?}");
}

#[test]
fn draws_nerd_glyphs_with_nothing_set() {
    let mut companion = Companion::start(&[], &[("TERM", "xterm-256color"), ("LC_ALL", "C")]);
    companion.wait_for(ROOT_FILE);

    let text = companion.text();
    assert!(text.contains(NERD_FOLDER), "{text:?}");
}

#[test]
fn auto_glyphs_follow_the_locale() {
    let mut companion = start_with_locale("[theme]\nglyphs = \"auto\"\n", "C");

    let text = companion.text();
    assert!(!text.contains(NERD_FOLDER), "{text:?}");
}

#[test]
fn the_configured_name_filter_reaches_the_tree() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join(".env"), "").unwrap();
    fs::create_dir(root.path().join("vendor")).unwrap();
    fs::write(root.path().join("zzz.txt"), "").unwrap();
    let config_home = config_home("[tree]\nshow_dotfiles = false\nignore = [\"vendor\"]\n");
    let mut companion = Companion::start_at(
        Some(root.path()),
        &[],
        &[("XDG_CONFIG_HOME", config_home.path().to_str().unwrap())],
    );

    // It sorts last, so any row above it is already drawn.
    companion.wait_for("zzz.txt");
    let text = companion.text();
    assert!(
        !text.contains(".env") && !text.contains("vendor"),
        "{text:?}"
    );

    companion.press(b"H");

    companion.wait_for(".env");
    let text = companion.text();
    assert!(!text.contains("vendor"), "{text:?}");
}

#[test]
fn the_configured_diff_groups_reach_the_diff() {
    let repo = fixture_repo();
    let src = repo.path().join("src");
    fs::write(src.join("main.rs"), "fn main() {}\n// edited\n").unwrap();
    fs::write(src.join("Cargo.lock"), "x\n").unwrap();
    // The companion reads the user's own git config, whose global gitignore could hide an
    // untracked file, so the new one is staged.
    let staged = git(repo.path(), &["add", "src/Cargo.lock"]);
    assert!(staged.status.success());

    let config_home = tempfile::tempdir().unwrap();
    let config_dir = config_home.path().join("agent-filetree");
    fs::create_dir(&config_dir).unwrap();
    fs::write(
        config_dir.join("config.toml"),
        "[preview]\ndiff_groups = \"kind\"\n",
    )
    .unwrap();

    let mut companion = Companion::start_at(
        Some(repo.path()),
        &[],
        &[("XDG_CONFIG_HOME", config_home.path().to_str().unwrap())],
    );
    companion.wait_for("src");
    companion.press(b"d");

    companion.wait_for("src/main.rs");
    companion.wait_for("src/Cargo.lock");
    let text = companion.text();
    let position_of = |name: &str| text.find(name).expect("both were drawn");
    assert!(
        position_of("src/main.rs") < position_of("src/Cargo.lock"),
        "{text:?}"
    );
}

#[test]
fn quits_on_ctrl_c_and_restores_the_terminal() {
    assert_quits_and_restores(Companion::start(&[], &[]), |c| {
        c.press(b"\x03");
    });
}

#[test]
fn quits_on_sigterm_and_restores_the_terminal() {
    assert_quits_and_restores(Companion::start(&[], &[]), |c| {
        c.signal(Signal::SIGTERM);
    });
}

#[test]
fn exits_cleanly_on_sighup_after_the_terminal_hangs_up() {
    assert_exits_cleanly_after_hangup(Companion::start(&[], &[]), |c| {
        c.signal(Signal::SIGHUP);
    });
}

#[test]
fn exits_cleanly_when_its_parent_dies_after_the_terminal_hangs_up() {
    let mut parent = KillOnDrop(Command::new("sleep").arg("30").spawn().unwrap());
    let pid = parent.0.id().to_string();
    assert_exits_cleanly_after_hangup(Companion::start(&["--parent-pid", &pid], &[]), |_| {
        parent.0.kill().unwrap();
        parent.0.wait().unwrap();
    });
}

#[test]
#[cfg_attr(
    not(debug_assertions),
    ignore = "the panic trigger exists only in debug builds"
)]
fn restores_the_terminal_after_a_forced_panic() {
    let mut companion = Companion::start(&[], &[("AGENT_FILETREE_TEST_PANIC", "1")]);

    assert!(!companion.wait_for_exit(LIMIT).success());

    let text = companion.text();
    let untitled = text.find(&title("")).expect("title not cleared");
    let restored = text
        .find(LEAVE_ALTERNATE_SCREEN)
        .expect("terminal not restored");
    let mouse_released = text
        .find(DISABLE_MOUSE)
        .expect("mouse capture not released");
    let focus_released = text
        .find(DISABLE_FOCUS)
        .expect("focus reporting not released");
    let held = text.rfind(HOLD).expect("no frame begun");
    let shown = text.rfind(SHOW).expect("the frame still holds the screen");
    let panicked = text
        .find("AGENT_FILETREE_TEST_PANIC is set")
        .expect("panic message missing");
    assert!(untitled < panicked, "{text:?}");
    assert!(restored < panicked, "{text:?}");
    assert!(mouse_released < panicked, "{text:?}");
    assert!(focus_released < panicked, "{text:?}");
    assert!(held < shown && shown < panicked, "{text:?}");
    let log = companion.log();
    assert!(log.contains("AGENT_FILETREE_TEST_PANIC is set"), "{log}");
}

#[test]
fn exits_cleanly_when_its_parent_dies() {
    let mut parent = KillOnDrop(Command::new("sleep").arg("30").spawn().unwrap());
    let pid = parent.0.id().to_string();
    let mut companion = Companion::start(&["--parent-pid", &pid], &[]);
    companion.wait_for_first_frame();

    parent.0.kill().unwrap();
    parent.0.wait().unwrap();

    let status = companion.wait_for_exit(LIMIT);
    assert!(status.success(), "{status:?}");
}

#[test]
fn stays_quiet_while_idle() {
    let mut companion = Companion::start(&[], &[]);
    companion.wait_for_first_frame();
    companion.press(b"I");
    companion.wait_for("3.0k");
    // The root file's scan has nothing on screen to wait for.
    thread::sleep(Duration::from_millis(500));

    let settled_len = companion.text().len();
    thread::sleep(Duration::from_secs(2));

    assert_eq!(companion.text().len(), settled_len);
    companion.press(b"q");
    let status = companion.wait_for_exit(LIMIT);
    assert!(status.success(), "{status:?}");
}

#[test]
fn a_tree_off_screen_draws_nothing_and_shows_what_it_missed_once_back() {
    let bin = tempfile::tempdir().unwrap();
    let mut layouts = rex_layouts(bin.path());
    let (search_path, _) = recording_rex(bin.path());
    let mut companion = Companion::start(
        &["--pane", "test-pane", "--log-level", "debug"],
        &[("PATH", &search_path), ("REX_BLOCK", "block:T")],
    );
    let root = fs::canonicalize(companion.sandbox.path().join(ROOT_NAME)).unwrap();
    let state = companion.state.join("agent-filetree");
    let session = "0123abcd-5678-4ef0-9abc-def012345678";
    focus_claude_pane(&state, session, &root);
    companion.wait_for(ROOT_FILE);

    // The agent's pane fills the window.
    let covered = rex_view("block:O", Some("block:O"));
    writeln!(layouts, "{covered}").unwrap();
    companion.wait_for_log("Visibility(Hidden)", LIMIT);
    let hidden_len = companion.settled_len();

    fs::write(root.join("missed.txt"), "").unwrap();
    let running: Activity = serde_json::from_value(serde_json::json!({
        "agent": "claude-code",
        "sessionId": session,
        "rootSessionId": session,
        "callId": "toolu_1",
        "tool": "Read",
        "kind": "read",
        "paths": [root.join(ROOT_FILE)],
        "location": root,
        "commands": [],
        "phase": "started",
        "at": u64::try_from(SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis()).unwrap(),
    }))
    .unwrap();
    claude::append(
        &state.join("claude"),
        &SessionId::try_from(session.to_owned()).unwrap(),
        &[running.into()],
    )
    .unwrap();
    companion.wait_for_log("folded activity", LIMIT);
    companion.wait_for_log("outside changes paths=1", LIMIT);
    thread::sleep(Duration::from_secs(1));
    assert_eq!(companion.text().len(), hidden_len);

    companion.output.clear();
    writeln!(layouts, "{}", rex_view("block:O", None)).unwrap();
    companion.wait_for("missed.txt");
    // The running call's light needs a frame for each of its steps.
    companion.wait_for_frames(10);

    companion.press(b"q");
    assert!(companion.wait_for_exit(LIMIT).success());
}

#[test]
fn an_outside_file_shows_in_the_tree() {
    let mut companion = Companion::start(&[], &[]);
    companion.wait_for_first_frame();

    // Sorts after the root file onto a blank line, so the screen diff writes the whole name.
    // Writes a fresh file until one shows, since the native stream starts a little late.
    let root = companion.sandbox.path().join(ROOT_NAME);
    let deadline = Instant::now() + LIMIT;
    let mut attempt = 0;
    loop {
        fs::write(root.join(format!("zzz-outside-{attempt}.txt")), "").unwrap();
        if companion.shows_within("zzz-outside", Duration::from_millis(300)) {
            break;
        }
        assert!(Instant::now() < deadline, "no outside file drawn");
        attempt += 1;
    }

    companion.press(b"q");
    let status = companion.wait_for_exit(LIMIT);
    assert!(status.success(), "{status:?}");
}

#[test]
fn the_first_frame_lists_the_roots_files() {
    let mut companion = Companion::start(&[], &[]);
    companion.wait_for(ROOT_FILE);
    companion.press(b"q");
    assert!(companion.wait_for_exit(LIMIT).success());
}

#[test]
fn y_copies_the_selected_path_to_the_terminal_clipboard() {
    let mut companion = Companion::start(&[], &[]);
    companion.wait_for(ROOT_FILE);
    companion.press(b"y");
    companion.wait_for("\x1b]52;c;");
    companion.press(b"q");
    assert!(companion.wait_for_exit(LIMIT).success());
}

#[test]
fn a_ctrl_click_on_a_tree_row_marks_it() {
    let mut companion = Companion::start(&[], &[]);
    companion.wait_for(ROOT_FILE);
    let (row, column) = cursor_before(&companion.text(), ROOT_FILE);
    companion.press(format!("\x1b[<16;{column};{row}M\x1b[<16;{column};{row}m").as_bytes());
    companion.wait_for("marked");
    companion.press(b"q");
    assert!(companion.wait_for_exit(LIMIT).success());
}

#[test]
fn a_tap_on_a_phone_acts_with_no_input_after_it() {
    let bin = tempfile::tempdir().unwrap();
    fs::write(bin.path().join("view"), rex_view("block:T", None)).unwrap();
    fs::write(bin.path().join("size"), r#"{"owner":"client:phone"}"#).unwrap();
    fs::write(
        bin.path().join("client"),
        r#"{"client":{"info":{"platform":"ios"}}}"#,
    )
    .unwrap();
    let (mut companion, _) = start_from_origin_pane(bin.path(), "block:T");
    companion.wait_for(ROOT_FILE);
    companion.wait_for_log("Device(Touchscreen)", LIMIT);

    // The cursor is on the folder, so a tap on the blank rows below opens that.
    companion.press(b"\x1b[<0;10;15M\x1b[<0;10;15m");

    // Not `lines.txt`, whose last letter is already on screen, in the row it takes the place of.
    companion.wait_for("lines");
}

#[test]
fn the_header_shows_its_toggles_under_the_pointer_and_drops_them_on_focus_loss() {
    let mut companion = Companion::start(&[], &[]);
    companion.wait_for(ROOT_FILE);
    let sort = theme::GlyphSet::Nerd.glyphs().toggles.sort_name;

    companion.press(b"\x1b[<35;1;1M");
    companion.wait_for(sort);
    let (row, column) = cursor_before(&companion.text(), sort);
    companion.press(format!("\x1b[<35;{column};{row}M").as_bytes());
    companion.wait_for("sort:");

    // The hint takes blank cells, so all that a redraw writes over it are blanks.
    companion.output.clear();
    companion.press(b"\x1b[O");
    companion.wait_for("          ");

    companion.press(b"q");
    assert!(companion.wait_for_exit(LIMIT).success());
}

/// The 1-based row and column of the last cursor move written before `word` first appears.
fn cursor_before(output: &str, word: &str) -> (u16, u16) {
    let before = &output[..output.find(word).expect("word should be drawn")];
    let (row, column) = before
        .split("\x1b[")
        .filter_map(|escape| escape.split_once('H')?.0.split_once(';'))
        .last()
        .expect("a cursor move precedes the word");

    (row.parse().unwrap(), column.parse().unwrap())
}

/// The SGR code of the foreground in force where `output` last draws `word`, less the background
/// set with it.
fn foreground_of_last<'a>(output: &'a str, word: &str) -> Option<&'a str> {
    output[..output.rfind(word)?]
        .split("\x1b[")
        .filter_map(|escape| escape.split_once('m'))
        .map(|(code, _)| code.trim_end_matches(";49"))
        .filter(|code| *code == "39" || code.starts_with("38;"))
        .last()
}

#[test]
fn a_folders_scan_fills_in_its_line_count() {
    let mut companion = Companion::start(&[], &[]);
    companion.wait_for_first_frame();
    companion.press(b"I");
    companion.wait_for("3.0k");
    companion.press(b"q");
    assert!(companion.wait_for_exit(LIMIT).success());
}

#[test]
fn reveals_a_name_search_match_in_a_never_opened_folder() {
    let mut companion = Companion::start(&[], &[]);
    companion.wait_for_first_frame();

    companion.press(b"/line\r");

    // The match highlight splits "line" from "s.txt", so only the revealed row writes "s.txt".
    companion.wait_for("s.txt");
    companion.press(b"q");
    assert!(companion.wait_for_exit(LIMIT).success());
}

#[test]
fn e_opens_the_file_under_the_cursor_over_the_rex_window() {
    let bin = tempfile::tempdir().unwrap();
    fs::write(bin.path().join("view"), rex_view("block:T", None)).unwrap();
    let (mut companion, calls) = start_from_origin_pane(bin.path(), "block:T");
    companion.wait_for(ROOT_FILE);

    // Folders sort first, so the root file is the row below the cursor.
    companion.press(b"je");

    let arguments = wait_for_recorded(&companion, &calls, 5);
    let (json, call) = arguments.split_last().unwrap();
    assert_eq!(
        call,
        ["--autostart=false", "api", "call", "session.new_layer"]
    );
    let request: serde_json::Value = serde_json::from_str(json).unwrap();
    let root = fs::canonicalize(companion.sandbox.path().join(ROOT_NAME)).unwrap();
    let options = &request["layout"]["block"]["options"];
    let command = options["command"].as_array().unwrap();
    assert_eq!(
        command[command.len() - 3..],
        ["block:T", "nvim", root.join(ROOT_FILE).to_str().unwrap()]
    );
    assert_eq!(options["cwd"], root.to_str().unwrap());
    assert_eq!(request["window_id"], "window:W");
}

/// The arguments of the call that zooms the window's focused pane, or puts the layout back.
fn zoom_call(on: bool) -> [String; 5] {
    [
        "--autostart=false".to_owned(),
        "api".to_owned(),
        "call".to_owned(),
        "session.zoom_block".to_owned(),
        format!(r#"{{"session_id":"session:S","window_id":"window:W","zoom":{on}}}"#),
    ]
}

/// A companion with a look open across the window, its fake `rex` in `bin`, and the file of
/// rex's calls, whose first five lines are the zoom's.
fn start_with_look(bin: &Path) -> (Companion, PathBuf) {
    let view = bin.join("view");
    fs::write(&view, rex_view("block:T", None)).unwrap();
    fs::write(
        bin.join("status"),
        r#"{"records":[{"state":"blocked","kind":"permission","effective_app":"claude-code"}]}"#,
    )
    .unwrap();
    let (mut companion, calls) = start_from_origin_pane(bin, "block:T");
    companion.wait_for(ROOT_FILE);

    companion.press(b"j ");
    assert_eq!(wait_for_recorded(&companion, &calls, 5), zoom_call(true));

    fs::write(&view, rex_view("block:T", Some("block:T"))).unwrap();
    companion.resize(200);
    companion.wait_for("permission");

    (companion, calls)
}

#[test]
fn space_shows_the_file_across_the_window_and_exiting_puts_the_layout_back() {
    let bin = tempfile::tempdir().unwrap();
    let (mut companion, calls) = start_with_look(bin.path());

    companion.signal(Signal::SIGTERM);

    assert!(companion.wait_for_exit(LIMIT).success());
    assert_eq!(recorded(&calls)[5..], zoom_call(false));
}

#[test]
fn quitting_from_a_look_puts_the_layout_back_before_it_hands_over_the_focus() {
    let bin = tempfile::tempdir().unwrap();
    let (mut companion, calls) = start_with_look(bin.path());

    companion.press(b"qq");

    assert!(companion.wait_for_exit(LIMIT).success());
    let calls = recorded(&calls);
    assert_eq!(calls[5..10], zoom_call(false));
    assert_eq!(calls[10..], ["block", "focus", "block:O"]);
}

#[test]
fn a_rex_that_never_answers_holds_up_quitting_for_one_call_at_most() {
    let bin = tempfile::tempdir().unwrap();
    // Outlasts the limit by little, because the last call outlives the companion.
    let search_path = path_with_fake(bin.path(), "rex", "sleep 8");
    let mut companion = Companion::start(
        &["--pane", "block:O"],
        &[("PATH", &search_path), ("REX_BLOCK", "block:T")],
    );
    companion.wait_for(ROOT_FILE);

    // Two pastes and two requests of the Rex link, each of which would take its whole limit.
    companion.press(b"@@gagaq");

    // One call's limit is 5 s; the rest is for a slow machine.
    let status = companion.wait_for_exit(Duration::from_secs(9));
    assert!(status.success(), "{status:?}");
}

#[test]
fn ga_focuses_the_agents_pane() {
    let bin = tempfile::tempdir().unwrap();
    let (mut companion, calls) = start_from_origin_pane(bin.path(), "block:T");

    companion.press(b"ga");

    assert_eq!(
        wait_for_recorded(&companion, &calls, 3),
        ["block", "focus", "block:O"]
    );
}

#[test]
fn a_tree_opened_without_the_focus_starts_dimmed() {
    let bin = tempfile::tempdir().unwrap();
    fs::write(bin.path().join("view"), rex_view("block:O", None)).unwrap();
    let (search_path, _) = recording_rex(bin.path());

    let mut companion = start_in_van_helsing(&[("PATH", &search_path), ("REX_BLOCK", "block:T")]);

    companion.wait_for(VAN_HELSING_HOVER);
}

#[test]
fn at_pastes_each_path_into_the_origin_pane_in_order() {
    let bin = tempfile::tempdir().unwrap();
    let (mut companion, calls) = start_from_origin_pane(bin.path(), "block:T");
    companion.wait_for(ROOT_FILE);

    // Folders sort first, so the root file is the row below the cursor.
    companion.press(b"@j@");

    let root = fs::canonicalize(companion.sandbox.path().join(ROOT_NAME)).unwrap();
    let paste = |name: &str| format!("\x1b[200~ @{} \x1b[201~", root.join(name).display());
    let (folder_paste, file_paste) = (paste("folder"), paste(ROOT_FILE));
    let expected = [
        "send",
        "-b",
        "block:O",
        "--",
        &folder_paste,
        "send",
        "-b",
        "block:O",
        "--",
        &file_paste,
    ];
    let deadline = Instant::now() + LIMIT;
    while recorded(&calls).len() < expected.len() {
        assert!(
            Instant::now() < deadline,
            "rex ran with only {:?}: {}",
            recorded(&calls),
            companion.log()
        );
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(recorded(&calls), expected);
}

#[test]
fn at_without_a_pane_runs_no_rex_and_says_why() {
    assert_at_runs_no_rex(&[], &[("REX_BLOCK", "block:T")], "attached");
}

#[test]
fn at_outside_rex_runs_no_rex_and_says_why() {
    assert_at_runs_no_rex(&["--pane", "block:O"], &[], "needs");
}

/// Presses `@` in a companion started with `args` and `env` and checks the footer draws
/// `word` and `rex` never ran.
fn assert_at_runs_no_rex(args: &[&str], env: &[(&str, &str)], word: &str) {
    let bin = tempfile::tempdir().unwrap();
    let (search_path, calls) = recording_rex(bin.path());
    let env = [&[("PATH", search_path.as_str())], env].concat();
    let mut companion = Companion::start(args, &env);
    companion.wait_for(ROOT_FILE);

    companion.press(b"@");

    companion.wait_for(word);
    assert!(recorded(&calls).is_empty(), "{:?}", recorded(&calls));
}

#[test]
fn a_failed_paste_shows_in_the_footer() {
    let bin = tempfile::tempdir().unwrap();
    let search_path = path_with_fake(bin.path(), "rex", "echo no such block >&2; exit 1");
    let mut companion = Companion::start(
        &["--pane", "block:O"],
        &[("PATH", &search_path), ("REX_BLOCK", "block:T")],
    );
    companion.wait_for(ROOT_FILE);

    companion.press(b"@");

    companion.wait_for("couldn't");
    companion.wait_for_log("no such block", LIMIT);
}

#[test]
fn quitting_hands_focus_back_to_the_pane_it_opened_from() {
    assert_quit_focuses_origin_pane(b"q");
}

#[test]
fn ctrl_x_d_hands_focus_back_to_the_pane_it_opened_from() {
    assert_quit_focuses_origin_pane(b"\x18d");
}

/// Presses `keys` in a companion opened from `block:O` and checks it runs
/// `rex block focus block:O` on the way out.
fn assert_quit_focuses_origin_pane(keys: &[u8]) {
    let bin = tempfile::tempdir().unwrap();
    let (mut companion, calls) = start_from_origin_pane(bin.path(), "block:T");

    companion.press(keys);

    let status = companion.wait_for_exit(LIMIT);
    assert!(status.success(), "{status:?}");
    assert_eq!(recorded(&calls), ["block", "focus", "block:O"]);
}

#[test]
fn a_signal_quit_leaves_focus_where_it_is() {
    let bin = tempfile::tempdir().unwrap();
    let (mut companion, calls) = start_from_origin_pane(bin.path(), "block:T");

    companion.signal(Signal::SIGTERM);

    companion.wait_for_exit(LIMIT);
    assert!(recorded(&calls).is_empty(), "{:?}", recorded(&calls));
}

#[test]
fn quitting_with_an_empty_rex_block_runs_no_rex() {
    let bin = tempfile::tempdir().unwrap();
    let (mut companion, calls) = start_from_origin_pane(bin.path(), "");

    companion.press(b"q");

    let status = companion.wait_for_exit(LIMIT);
    assert!(status.success(), "{status:?}");
    assert!(recorded(&calls).is_empty(), "{:?}", recorded(&calls));
}

/// A companion whose `REX_BLOCK` is `own_block`, opened from `block:O`, with a recording
/// `rex` in `bin`; returns it once drawn, with the file of rex's calls.
fn start_from_origin_pane(bin: &Path, own_block: &str) -> (Companion, PathBuf) {
    let (search_path, calls) = recording_rex(bin);
    let mut companion = Companion::start(
        &["--pane", "block:O"],
        &[("PATH", &search_path), ("REX_BLOCK", own_block)],
    );
    companion.wait_for_first_frame();

    (companion, calls)
}

/// A `PATH` whose `rex` appends each argument to the returned file, one per line. It prints the
/// files `view`, `status` and `client` in `bin` for a session's layout, an agent's status and an
/// app instead, and fails when there is no such file. The layouts a session goes through come from
/// `layouts`, a pipe [`rex_layouts`] makes.
fn recording_rex(bin: &Path) -> (String, PathBuf) {
    let calls = bin.join("rex-calls");
    let search_path = path_with_fake(
        bin,
        "rex",
        &format!(
            "case \"$*\" in\n*session_view_changed*) exec cat '{0}/layouts';;\n\
             *session.view*) exec cat '{0}/view';;\n\
             *program_status*) exec cat '{0}/status';;\n\
             *client.inspect*) exec cat '{0}/client';;\n\
             *' size') exec cat '{0}/size';;\nesac\n\
             for arg in \"$@\"; do echo \"$arg\" >> '{1}'; done",
            bin.display(),
            calls.display()
        ),
    );
    (search_path, calls)
}

/// Makes the pipe the `rex` of [`recording_rex`] in `bin` reads layouts from; each line written to
/// the returned file is the session's next one.
fn rex_layouts(bin: &Path) -> File {
    let pipe = bin.join("layouts");
    mkfifo(&pipe, Mode::S_IRWXU).unwrap();
    // Reading too, so that opening it doesn't wait for the companion.
    File::options().read(true).write(true).open(pipe).unwrap()
}

/// What Rex says of a window with `block:O` on the left and `block:T`, 40% wide, on the right:
/// `focused` has the focus, and `zoomed` fills the window.
fn rex_view(focused: &str, zoomed: Option<&str>) -> String {
    let leaf = |block: &str, left: f64, width: f64| serde_json::json!({"rect": [left, 0.0, width, 1.0], "block_id": block});
    serde_json::json!({
        "session_id": "session:S",
        "active_window_id": "window:W",
        "windows": [{
            "window_id": "window:W",
            "focused_block_id": focused,
            "tiled_zoomed_block_id": zoomed,
            "layers": [{"kind": "tiled", "layout": {
                "rect": [0.0, 0.0, 1.0, 1.0],
                "split": {
                    "before": leaf("block:O", 0.0, 0.6),
                    "after": leaf("block:T", 0.6, 0.4),
                },
            }}],
        }],
    })
    .to_string()
}

/// Waits until the fake `rex` has recorded `count` arguments, and returns them.
fn wait_for_recorded(companion: &Companion, calls: &Path, count: usize) -> Vec<String> {
    let deadline = Instant::now() + LIMIT;
    while recorded(calls).len() < count {
        assert!(
            Instant::now() < deadline,
            "rex ran with only {:?}: {}",
            recorded(calls),
            companion.log()
        );
        thread::sleep(Duration::from_millis(50));
    }

    recorded(calls)
}

/// The arguments the fake `rex` recorded, in order; empty when it never ran.
fn recorded(calls: &Path) -> Vec<String> {
    fs::read_to_string(calls)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// A `PATH` with `name`, a shell script running `body`, first.
fn path_with_fake(bin: &std::path::Path, name: &str, body: &str) -> String {
    let fake = bin.join(name);
    fs::write(&fake, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let search_path = env::join_paths(
        std::iter::once(bin.to_path_buf()).chain(env::split_paths(&env::var_os("PATH").unwrap())),
    )
    .unwrap();
    search_path.into_string().unwrap()
}

/// A folder named `jump-target` holding `arrived.txt`, inside a temp folder. The file's
/// name shares no cell with the `folder` row it replaces, so ratatui's diff writes it whole.
fn jump_target() -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("jump-target");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("arrived.txt"), "").unwrap();
    (dir, target)
}

#[test]
fn zi_jumps_to_a_folder_zoxide_ranks() {
    let (_dir, target) = jump_target();
    let bin = tempfile::tempdir().unwrap();
    let search_path = path_with_fake(
        bin.path(),
        "zoxide",
        &format!("echo '{}'", target.display()),
    );
    let mut companion = Companion::start(&[], &[("PATH", &search_path)]);
    companion.wait_for_first_frame();

    companion.press(b"zi");
    companion.wait_for("jump-target");
    companion.press(b"\r");

    assert!(
        companion.shows_within("arrived.txt", LIMIT),
        "never jumped: {}",
        companion.log()
    );
}

#[test]
fn zi_falls_back_to_the_roots_history_without_zoxide() {
    let (_dir, target) = jump_target();
    let bin = tempfile::tempdir().unwrap();
    let search_path = path_with_fake(bin.path(), "zoxide", "exit 1");
    let state = tempfile::tempdir().unwrap();
    fs::create_dir(state.path().join("agent-filetree")).unwrap();
    fs::write(
        state.path().join("agent-filetree/roots"),
        format!("{}\n", target.display()),
    )
    .unwrap();
    let mut companion = Companion::start(
        &[],
        &[
            ("PATH", &search_path),
            ("XDG_STATE_HOME", state.path().to_str().unwrap()),
        ],
    );
    companion.wait_for_first_frame();

    companion.press(b"zi");
    companion.wait_for("jump-target");
    companion.press(b"\r");

    // The log lands under the overridden state folder, not where `Companion::log` looks.
    let logs = state.path().join("agent-filetree/logs");
    assert!(
        companion.shows_within("arrived.txt", LIMIT),
        "never jumped: {:?}",
        fs::read_dir(&logs)
            .into_iter()
            .flatten()
            .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
            .collect::<Vec<_>>()
    );
}

#[test]
fn writes_its_log_under_xdg_state_home() {
    let mut companion = Companion::start(&["--pane", "test-pane"], &[]);
    companion.wait_for_first_frame();
    companion.press(b"q");
    assert!(companion.wait_for_exit(LIMIT).success());

    let log = companion.log();
    assert!(
        log.contains("starting") && log.contains("pane=\"test-pane\""),
        "{log}"
    );
}

#[test]
fn follows_the_service_file_flag_without_logging_the_password() {
    const PASSWORD: &str = "sentinel-5d1e8b";
    let server = FakeOpenCode::start(
        PASSWORD,
        b"data: {\"id\":\"evt_1\",\"type\":\"server.connected\",\"data\":{}}\n\n",
    );
    let dir = tempfile::tempdir().unwrap();
    let service_file = dir.path().join("service.json");
    server.write_service_file(&service_file);
    let mut companion = Companion::start(
        &[
            "--service-file",
            service_file.to_str().unwrap(),
            "--log-level",
            "trace",
        ],
        &[],
    );
    companion.wait_for_first_frame();

    companion.wait_for_log("server.connected", LIMIT);
    companion.press(b"q");
    assert!(companion.wait_for_exit(LIMIT).success());

    let log = companion.log();
    assert!(log.contains("Connected"), "{log}");
    assert_secret_absent(&log, PASSWORD);
}

#[test]
#[ignore = "live: needs the private OpenCode server that mise run test opencode starts"]
fn streams_live_events_from_a_private_server() {
    let service_file =
        env::var("OPENCODE_SANDBOX_SERVICE_FILE").expect("run it through mise run test opencode");
    let project = PathBuf::from(
        env::var("OPENCODE_SANDBOX_DIR").expect("run it through mise run test opencode"),
    );
    fs::write(project.join("note.txt"), "plum\n").unwrap();
    let mut companion = Companion::start_at(
        Some(&project),
        &["--service-file", &service_file, "--log-level", "debug"],
        &[],
    );
    companion.wait_for(&project.file_name().unwrap().to_string_lossy());
    // Subscribed before the turn creates its session, so the live switch sees it.
    companion.wait_for_log("Connected", LIMIT);

    let turn = Command::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../.mise/tasks/try"
    ))
    .arg("turn")
    .arg("Read note.txt with your read tool and reply with only the word in it.")
    .stdout(Stdio::null())
    .status()
    .unwrap();
    assert!(turn.success(), "{turn:?}");

    companion.wait_for_log("session.tool.success", LIMIT);
    companion.wait_for_log("folded activity", LIMIT);
}

#[test]
fn follows_the_panes_focus() {
    let mut companion = Companion::start(&["--pane", "test-pane"], &[]);
    let sandbox = companion.sandbox.path().to_path_buf();
    let followed = sandbox.join("followed-root");
    fs::create_dir(&followed).unwrap();
    let paths = channel_paths(&sandbox.join("state/agent-filetree"), "test-pane").unwrap();
    let reporter = FakeReporter::bind(&paths.socket);
    // The reporter replays only its last line on connect, so this one reaches the
    // companion before the Focus does.
    reporter.publish("not json");
    companion.wait_for_first_frame();
    companion.wait_for_log("malformed", LIMIT);

    reporter.publish(
        &serde_json::json!({
            "agent": "opencode",
            "pane": "test-pane",
            "sessionId": "ses_0123abcd5678",
            "rootSessionId": "ses_0123abcd5678",
            "directory": followed,
            "pid": std::process::id(),
            "at": 1,
            "multiplexer": "rex",
        })
        .to_string(),
    );

    companion.wait_for("followed-root");
    companion.wait_for("OpenCode isn't running");
}

#[test]
fn shows_the_files_an_opencode_prompt_and_reply_name_without_logging_either() {
    let server = FakeOpenCode::start("password", b"");
    let dir = tempfile::tempdir().unwrap();
    let service_file = dir.path().join("service.json");
    server.write_service_file(&service_file);
    let service_file = service_file.to_str().unwrap();
    let mut companion = Companion::start(
        &[
            "--pane",
            "test-pane",
            "--service-file",
            service_file,
            "--log-level",
            "trace",
        ],
        &[],
    );
    let sandbox = companion.sandbox.path().canonicalize().unwrap();
    let closed = sandbox.join("followed-root/closed");
    fs::create_dir_all(&closed).unwrap();
    fs::write(closed.join("NAMED_MARK.txt"), "").unwrap();
    fs::write(closed.join("REPLY.txt"), "").unwrap();
    let paths = channel_paths(&sandbox.join("state/agent-filetree"), "test-pane").unwrap();
    let reporter = FakeReporter::bind(&paths.socket);
    let focus = serde_json::json!({
        "agent": "opencode", "pane": "test-pane", "sessionId": null, "rootSessionId": null,
        "directory": sandbox.join("followed-root"), "pid": std::process::id(), "at": 1,
        "multiplexer": "rex",
    });
    // The first Focus starts the follower, and the home screen keeps the tree where it is.
    reporter.publish(&focus.to_string());
    companion.wait_for_first_frame();
    companion.wait_for_log("Connected", LIMIT);

    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let prompt = serde_json::json!({
        "created": u64::try_from(now.as_millis()).unwrap(),
        "type": "session.inbox.enqueued",
        "data": { "sessionID": "ses_new", "item": { "type": "user", "payload": {
            "text": "sentinel-text @closed/NAMED_MARK.txt @sentinel-missing",
            "files": [{ "data": "sentinel-data", "mention": { "text": "@sentinel-mention" } }],
        } } },
    });
    server.push(&prompt.to_string());
    companion.wait_for_log("session.inbox.enqueued", LIMIT);
    let mut shown = focus;
    shown["sessionId"] = "ses_new".into();
    shown["rootSessionId"] = "ses_new".into();
    reporter.publish(&shown.to_string());
    companion.wait_for("NAMED_MARK.txt");

    let reply = serde_json::json!({
        "created": 2,
        "type": "session.text.ended",
        "data": {
            "sessionID": "ses_new",
            "text": "sentinel-reply closed/REPLY.txt:7 sentinel-gone.rs:8",
        },
    });
    server.push(&reply.to_string());
    companion.wait_for_log("followed replies", LIMIT);
    companion.press(b"gr");
    // It draws over `NAMED_MARK.txt`, and a letter both had in one cell would split the word.
    companion.wait_for("REPLY.txt:7");
    // Backspace on the empty filter closes the picker.
    companion.press(b"\x7fq");
    assert!(companion.wait_for_exit(LIMIT).success());
    let log = companion.log();
    assert!(log.contains("followed prompts"), "{log}");
    assert!(!log.contains("sentinel"), "{log}");
}

/// A turn recorded from `OpenCode` 2.4.5 as one of `session` in `directory` whose last event was
/// `ended_ago`; the recording is of `recorded_session` in `recorded_directory`.
fn replayed(
    recording: &str,
    (recorded_session, session): (&str, &str),
    (recorded_directory, directory): (&str, &str),
    ended_ago: Duration,
) -> Vec<String> {
    let moved = recording
        .replace(recorded_session, session)
        .replace(recorded_directory, directory);
    let mut events: Vec<serde_json::Value> = moved
        .lines()
        .map(|line| line.strip_prefix("data: ").unwrap_or(line))
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();

    let last = events
        .iter()
        .filter_map(|event| event["created"].as_u64())
        .max();
    let ended = SystemTime::now().checked_sub(ended_ago).unwrap();
    let ended_ms = ended.duration_since(UNIX_EPOCH).unwrap().as_millis();
    let shift = u64::try_from(ended_ms).unwrap() - last.unwrap();
    for event in &mut events {
        if let Some(created) = event["created"].as_u64() {
            event["created"] = (created + shift).into();
        }
    }

    events.iter().map(ToString::to_string).collect()
}

#[test]
fn an_opencode_turns_edit_loses_its_colour_at_the_next_turns_first_call() {
    const SESSION: &str = "ses_db328cbb8ffe3kPUAr32xnJO0p";
    const PLAIN: &str = "39";
    const YELLOW: &str = "38;5;3";
    let state = tempfile::tempdir().unwrap();
    let project = state.path().canonicalize().unwrap().join("project");
    let directory = project.to_str().unwrap();
    for file in ["src/a.ts", "note.txt"] {
        fs::create_dir_all(project.join(file).parent().unwrap()).unwrap();
        fs::write(project.join(file), "x\n").unwrap();
    }
    let paths = channel_paths(&state.path().join("agent-filetree"), "test-pane").unwrap();
    let reporter = FakeReporter::bind(&paths.socket);
    reporter.publish(
        &serde_json::json!({
            "agent": "opencode", "pane": "test-pane", "sessionId": SESSION,
            "rootSessionId": SESSION, "directory": directory, "pid": std::process::id(), "at": 1,
            "multiplexer": "rex",
        })
        .to_string(),
    );
    let server = FakeOpenCode::start("password", b"");
    let service_file = state.path().join("service.json");
    server.write_service_file(&service_file);

    let mut companion = Companion::start_at(
        Some(&project),
        &[
            "--pane",
            "test-pane",
            "--service-file",
            service_file.to_str().unwrap(),
        ],
        &[("XDG_STATE_HOME", state.path().to_str().unwrap())],
    );
    companion.wait_for("project");
    companion.wait_for_log("Connected", LIMIT);
    let first_turn = replayed(
        include_str!("../../../../tests/fixtures/opencode/control/s5-write-shell.jsonl"),
        (SESSION, SESSION),
        ("/work/control/sandbox", directory),
        Duration::from_mins(5),
    );
    for event in &first_turn {
        server.push(event);
    }
    companion.press(b"zR");
    companion.wait_for_colour("a.ts", YELLOW);

    let next_turn = replayed(
        include_str!("../../../../tests/fixtures/opencode/tool-turn.sse"),
        ("ses_db225e4beffevm305I0GqXDDD4", SESSION),
        ("/tmp/sandbox/project", directory),
        Duration::from_mins(1),
    );
    for event in &next_turn {
        server.push(event);
    }
    companion.wait_for_colour("a.ts", PLAIN);
}

/// Writes `test-pane`'s state file under `state`, naming a Claude Code `session` in `directory`.
fn focus_claude_pane(state: &Path, session: &str, directory: &Path) {
    let state_file = channel_paths(state, "test-pane").unwrap().state_file;
    fs::create_dir_all(state_file.parent().unwrap()).unwrap();

    fs::write(
        &state_file,
        serde_json::json!({
            "agent": "claude-code",
            "pane": "test-pane",
            "sessionId": session,
            "rootSessionId": session,
            "directory": directory,
            "pid": std::process::id(),
            "at": 1,
            "multiplexer": "rex",
        })
        .to_string(),
    )
    .unwrap();
}

#[test]
fn follows_a_claude_code_panes_session_file() {
    let mut companion = Companion::start(
        &["--pane", "test-pane", "--log-level", "debug"],
        &[("TZ", "Asia/Kolkata")],
    );
    let sandbox = companion.sandbox.path().to_path_buf();
    let followed = sandbox.join("followed-root");
    fs::create_dir(&followed).unwrap();
    let state = sandbox.join("state/agent-filetree");
    let session = "0123abcd-5678-4ef0-9abc-def012345678";
    focus_claude_pane(&state, session, &followed);
    let read: Activity = serde_json::from_value(serde_json::json!({
        "agent": "claude-code",
        "sessionId": session,
        "rootSessionId": session,
        "callId": "toolu_1",
        "tool": "Read",
        "kind": "read",
        "paths": [followed.join("a.rs")],
        "location": followed,
        "commands": [],
        "phase": "succeeded",
        "at": 1,
    }))
    .unwrap();
    claude::append(
        &state.join("claude"),
        &SessionId::try_from(session.to_owned()).unwrap(),
        &[read.into()],
    )
    .unwrap();

    companion.wait_for("followed-root");
    companion.wait_for_log("folded activity", LIMIT);

    // `<C-w>j` enters the feed, `<Space>` inspects the call, made 1 ms after the epoch, and
    // `<C-e>` scrolls to its time.
    companion.press(b"\x17j 9\x05");
    companion.wait_for("05:30:00");
}

/// A companion that shows a Claude Code session in a folder of a stand-in checkout of
/// agent-filetree, whose build task is the shell script `build`; returned with the checkout.
fn start_in_own_checkout(build: &str) -> (Companion, PathBuf) {
    let mut companion = Companion::start(&["--pane", "test-pane"], &[]);
    let sandbox = companion.sandbox.path().canonicalize().unwrap();
    let checkout = sandbox.join("checkout");
    let package = checkout.join("crates/agent-filetree");
    fs::create_dir_all(&package).unwrap();
    fs::write(package.join("Cargo.toml"), "").unwrap();
    let tasks = checkout.join(".mise/tasks");
    fs::create_dir_all(&tasks).unwrap();
    path_with_fake(&tasks, "build", build);
    focus_claude_pane(
        &sandbox.join("state/agent-filetree"),
        "0123abcd-5678-4ef0-9abc-def012345678",
        &package,
    );
    companion.wait_for("Cargo.toml");

    (companion, checkout)
}

#[test]
fn a_rebuild_starts_the_companion_again_on_the_same_session() {
    let (mut companion, checkout) = start_in_own_checkout("pwd > built-in");

    companion.press(b"R");
    companion.wait_for(LEAVE_ALTERNATE_SCREEN);
    let text = companion.text();
    let (_, restarted) = text.split_once(LEAVE_ALTERNATE_SCREEN).unwrap();
    companion.output = restarted.as_bytes().to_vec();

    // A file of the session's folder, not of `--root`.
    companion.wait_for("Cargo.toml");
    let built_in = fs::read_to_string(checkout.join("built-in")).unwrap();
    assert_eq!(Path::new(built_in.trim()), checkout);
    let starts = companion.log().matches("starting").count();
    assert_eq!(starts, 2, "{}", companion.log());
    assert_quits_and_restores(companion, |companion| companion.press(b"q"));
}

#[test]
fn a_failed_rebuild_leaves_the_companion_running_and_logs_why() {
    let (mut companion, _) = start_in_own_checkout("echo 'error[E0308]: mismatched' >&2; exit 101");

    companion.press(b"R");

    companion.wait_for("failed,");
    companion.wait_for_log("error[E0308]: mismatched", LIMIT);
    assert!(!companion.text().contains(LEAVE_ALTERNATE_SCREEN));
    assert_quits_and_restores(companion, |companion| companion.press(b"q"));
}

#[test]
fn reveals_the_file_a_claude_code_prompt_names() {
    let mut companion = Companion::start(&["--pane", "test-pane", "--log-level", "debug"], &[]);
    let sandbox = companion.sandbox.path().canonicalize().unwrap();
    let followed = sandbox.join("followed-root");
    let named = followed.join("closed/NAMED_MARK.txt");
    fs::create_dir_all(named.parent().unwrap()).unwrap();
    fs::write(&named, "").unwrap();
    let state = sandbox.join("state/agent-filetree");
    let session = "0123abcd-5678-4ef0-9abc-def012345678";
    focus_claude_pane(&state, session, &followed);
    companion.wait_for("followed-root");
    assert!(!companion.text().contains("NAMED_MARK"));

    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let prompted = Prompted {
        at: u64::try_from(now.as_millis()).unwrap(),
        paths: vec![named],
    };
    claude::append(
        &state.join("claude"),
        &SessionId::try_from(session.to_owned()).unwrap(),
        &[prompted.into()],
    )
    .unwrap();

    companion.wait_for("NAMED_MARK.txt");
}

#[test]
fn follows_the_agent_into_the_folder_a_cd_left_it_in() {
    let mut companion = Companion::start(&["--pane", "test-pane"], &[]);
    let sandbox = companion.sandbox.path().to_path_buf();
    let followed = sandbox.join("followed-root");
    let api = followed.join("services/api");
    fs::create_dir_all(&api).unwrap();
    fs::write(followed.join("ROOT_MARK.txt"), "").unwrap();
    fs::write(api.join("API_MARK.txt"), "").unwrap();
    let state = sandbox.join("state/agent-filetree");
    let session = "0123abcd-5678-4ef0-9abc-def012345678";
    let append = |record: serde_json::Value| {
        let mut activity = serde_json::json!({
            "agent": "claude-code",
            "sessionId": session,
            "rootSessionId": session,
        });
        activity
            .as_object_mut()
            .unwrap()
            .extend(record.as_object().unwrap().clone());
        let activity: Activity = serde_json::from_value(activity).unwrap();
        claude::append(
            &state.join("claude"),
            &SessionId::try_from(session.to_owned()).unwrap(),
            &[activity.into()],
        )
        .unwrap();
    };
    append(serde_json::json!({
        "callId": "toolu_1",
        "tool": "Read",
        "kind": "read",
        "paths": [followed.join("ROOT_MARK.txt")],
        "location": followed,
        "phase": "succeeded",
        "at": 1,
    }));
    focus_claude_pane(&state, session, &followed);
    // The row before it also ended in `.txt`, which the frame does not write again.
    companion.wait_for("ROOT_MARK");

    for (phase, location, at) in [("started", &followed, 2), ("succeeded", &api, 3)] {
        append(serde_json::json!({
            "callId": "toolu_2",
            "tool": "Bash",
            "kind": "shell",
            "paths": [],
            "location": location,
            "commands": ["cd services/api"],
            "phase": phase,
            "at": at,
        }));
    }

    // No record names this file, so only a tree rooted at its folder shows it.
    companion.wait_for("API_MARK.txt");
}

#[test]
fn sends_context_to_a_claude_code_panes_session() {
    let mut companion = Companion::start(&["--pane", "test-pane"], &[]);
    let sandbox = companion.sandbox.path().to_path_buf();
    let followed = sandbox.join("followed-root");
    fs::create_dir(&followed).unwrap();
    fs::write(followed.join("a.rs"), "").unwrap();
    let state = sandbox.join("state/agent-filetree");
    let session = "0123abcd-5678-4ef0-9abc-def012345678";
    focus_claude_pane(&state, session, &followed);
    let context_file = claude::context_file(
        &state.join("claude"),
        &SessionId::try_from(session.to_owned()).unwrap(),
    );
    companion.wait_for("a.rs");
    companion.wait_for("Claude Code");

    companion.press(b"a");
    companion.wait_for("1 in context");
    let written = fs::read_to_string(&context_file).unwrap();
    assert_eq!(
        written.lines().next(),
        Some(companion.child.id().to_string().as_str())
    );

    companion.press(b"gc");
    let deadline = Instant::now() + LIMIT;
    while context_file.exists() {
        assert!(
            Instant::now() < deadline,
            "context file still there after A"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
#[ignore = "live: needs the Claude Code turn that mise run test claude runs"]
fn follows_a_live_claude_code_session() {
    let var = |name| env::var(name).expect("run it through mise run test claude");
    let (state, pane, ready) = (
        var("AGENT_FILETREE_CLAUDE_STATE_HOME"),
        var("AGENT_FILETREE_CLAUDE_PANE"),
        var("AGENT_FILETREE_CLAUDE_READY"),
    );
    let mut companion = Companion::start(
        &["--pane", &pane, "--log-level", "debug"],
        &[("XDG_STATE_HOME", &state)],
    );
    companion.wait_for_first_frame();

    fs::write(ready, "").unwrap();
    companion.wait_for_log("folded activity", Duration::from_secs(120));
}

#[test]
fn lists_the_line_a_claude_code_reply_names() {
    let mut companion = Companion::start(&["--pane", "test-pane", "--log-level", "debug"], &[]);
    let sandbox = companion.sandbox.path().canonicalize().unwrap();
    let followed = sandbox.join("followed-root");
    fs::create_dir(&followed).unwrap();
    let named = followed.join("NAMED_MARK.txt");
    fs::write(&named, "").unwrap();
    let state = sandbox.join("state/agent-filetree");
    let session = "0123abcd-5678-4ef0-9abc-def012345678";
    focus_claude_pane(&state, session, &followed);
    companion.wait_for("followed-root");

    let replied = Replied {
        at: 1,
        references: vec![Reference {
            path: named,
            line: NonZeroUsize::new(12).unwrap(),
        }],
    };
    claude::append(
        &state.join("claude"),
        &SessionId::try_from(session.to_owned()).unwrap(),
        &[replied.into()],
    )
    .unwrap();
    companion.wait_for_log("followed replies", LIMIT);
    companion.press(b"gr");

    companion.wait_for("NAMED_MARK.txt:12");
}
