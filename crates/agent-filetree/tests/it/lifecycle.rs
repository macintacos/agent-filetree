use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use nix::pty::{Winsize, openpty};
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;

const LEAVE_ALTERNATE_SCREEN: &str = "\x1b[?1049l";
/// The header shows the root directory's name once the first frame is drawn.
const ROOT_NAME: &str = "tree-root";

/// The companion running under a pseudo-terminal, with everything it writes collected.
struct Companion {
    child: Child,
    terminal: File,
    output: Arc<Mutex<Vec<u8>>>,
    sandbox: PathBuf,
}

impl Companion {
    fn start(test: &str, args: &[&str], env: &[(&str, &str)]) -> Self {
        let sandbox = Path::new(env!("CARGO_TARGET_TMPDIR")).join(test);
        let _ = fs::remove_dir_all(&sandbox);
        fs::create_dir_all(sandbox.join(ROOT_NAME)).unwrap();
        let size = Winsize {
            ws_row: 24,
            ws_col: 80,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let pty = openpty(Some(&size), None).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_agent-filetree"));
        command
            .arg("--root")
            .arg(sandbox.join(ROOT_NAME))
            .args(args)
            .env("XDG_STATE_HOME", sandbox.join("state"))
            .envs(env.iter().copied())
            .stdin(Stdio::from(pty.slave.try_clone().unwrap()))
            .stdout(Stdio::from(pty.slave.try_clone().unwrap()))
            .stderr(Stdio::from(pty.slave));
        let child = command.spawn().unwrap();
        // Closes this process's copies of the pty's child end, so the reader sees EOF when the companion exits.
        drop(command);
        let terminal = File::from(pty.master);
        let output = Arc::new(Mutex::new(Vec::new()));
        let (mut reader, sink) = (terminal.try_clone().unwrap(), Arc::clone(&output));
        thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n @ 1..) = reader.read(&mut buf) {
                sink.lock().unwrap().extend_from_slice(&buf[..n]);
            }
        });
        Self {
            child,
            terminal,
            output,
            sandbox,
        }
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.output.lock().unwrap()).into_owned()
    }

    /// Waits for one word, never a phrase: ratatui's diff writes cursor moves between words.
    fn wait_for_first_frame(&self) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !self.text().contains(ROOT_NAME) {
            assert!(
                Instant::now() < deadline,
                "no frame drawn: {:?}",
                self.text()
            );
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn press(&mut self, bytes: &[u8]) {
        self.terminal.write_all(bytes).unwrap();
    }

    fn signal(&self, signal: Signal) {
        kill(
            Pid::from_raw(i32::try_from(self.child.id()).unwrap()),
            signal,
        )
        .unwrap();
    }

    fn wait_for_exit(&mut self, within: Duration) -> ExitStatus {
        let deadline = Instant::now() + within;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                thread::sleep(Duration::from_millis(100)); // lets the reader drain
                return status;
            }
            assert!(Instant::now() < deadline, "still running after {within:?}");
            thread::sleep(Duration::from_millis(20));
        }
    }
}

fn assert_quits_and_restores(mut companion: Companion, quit: impl FnOnce(&mut Companion)) {
    companion.wait_for_first_frame();
    quit(&mut companion);
    assert!(companion.wait_for_exit(Duration::from_secs(2)).success());
    assert!(companion.text().contains(LEAVE_ALTERNATE_SCREEN));
}

#[test]
fn quits_on_q_and_restores_the_terminal() {
    assert_quits_and_restores(Companion::start("quits_on_q", &[], &[]), |c| {
        c.press(b"q");
    });
}

#[test]
fn quits_on_ctrl_c_and_restores_the_terminal() {
    assert_quits_and_restores(Companion::start("quits_on_ctrl_c", &[], &[]), |c| {
        c.press(b"\x03");
    });
}

#[test]
fn quits_on_sigterm_and_restores_the_terminal() {
    assert_quits_and_restores(Companion::start("quits_on_sigterm", &[], &[]), |c| {
        c.signal(Signal::SIGTERM);
    });
}

#[test]
fn quits_on_sighup_and_restores_the_terminal() {
    assert_quits_and_restores(Companion::start("quits_on_sighup", &[], &[]), |c| {
        c.signal(Signal::SIGHUP);
    });
}

#[test]
#[cfg_attr(
    not(debug_assertions),
    ignore = "the panic trigger exists only in debug builds"
)]
fn restores_the_terminal_after_a_forced_panic() {
    let mut companion = Companion::start(
        "restores_after_panic",
        &[],
        &[("AGENT_FILETREE_TEST_PANIC", "1")],
    );

    assert!(!companion.wait_for_exit(Duration::from_secs(5)).success());

    let text = companion.text();
    let restored = text
        .find(LEAVE_ALTERNATE_SCREEN)
        .expect("terminal not restored");
    let panicked = text
        .find("AGENT_FILETREE_TEST_PANIC is set")
        .expect("panic message missing");
    assert!(restored < panicked, "{text:?}");
}

#[test]
fn exits_within_a_second_of_its_parent_dying() {
    let mut parent = Command::new("sleep").arg("30").spawn().unwrap();
    let pid = parent.id().to_string();
    let mut companion = Companion::start("parent_dies", &["--parent-pid", &pid], &[]);
    companion.wait_for_first_frame();

    parent.kill().unwrap();
    parent.wait().unwrap();

    assert!(
        companion
            .wait_for_exit(Duration::from_millis(1500))
            .success()
    );
}

#[test]
fn stays_quiet_while_idle() {
    let mut companion = Companion::start("stays_quiet", &[], &[]);
    companion.wait_for_first_frame();
    thread::sleep(Duration::from_millis(500));

    let settled = companion.output.lock().unwrap().len();
    thread::sleep(Duration::from_secs(2));

    assert_eq!(companion.output.lock().unwrap().len(), settled);
    companion.press(b"q");
    companion.wait_for_exit(Duration::from_secs(2));
}

#[test]
fn writes_its_log_under_xdg_state_home() {
    let mut companion = Companion::start("writes_log", &["--pane", "test-pane"], &[]);
    companion.wait_for_first_frame();
    companion.press(b"q");
    assert!(companion.wait_for_exit(Duration::from_secs(2)).success());

    let logs: Vec<_> = fs::read_dir(companion.sandbox.join("state/agent-filetree/logs"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(logs.len(), 1, "{logs:?}");
    let name = logs[0].file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        name.starts_with("agent-filetree.") && logs[0].extension().is_some_and(|ext| ext == "log"),
        "{name}"
    );
    let log = fs::read_to_string(&logs[0]).unwrap();
    assert!(
        log.contains("starting") && log.contains("pane=\"test-pane\""),
        "{log}"
    );
}
