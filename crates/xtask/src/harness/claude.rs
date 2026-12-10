//! The `claude` harness: the `test claude` target, and the companion build, plugin dir and
//! `PATH` that `tui` (`try tui -t claude`) shares with it.
//!
//! The target runs one cheap `claude -p` turn with `plugins/claude` loaded in a
//! throwaway `CLAUDE_CONFIG_DIR`, then the pane's Focus and the session's Activity on disk,
//! then a companion started on the turn's pane must fold the turn's Activity; then two guard
//! turns: a guarded Write and a Write in the guard directory must be denied, and the companion
//! must follow the denial; then a refused shell call naming a guarded path sends no end record,
//! and its turn's end must close it. Last, the companion writes [`SELECTED`] as a fixed
//! session's held context, and a turn in that session must name it.
//!
//! `executable`, `turn`, `focus_session`, `turn_failure`, `activity_lines`, `denied`,
//! `refused_call`, `names`, `session_file`, `ready_state`, `plugin_dir` and
//! `path_with_companion` only compute; the rest do I/O.

use std::ffi::{OsStr, OsString};
use std::io::Read as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, ExitStatus, Output, Stdio};
use std::time::{Duration, Instant};
use std::{env, fs, io, iter};

use agent_filetree_core::{Activity, Agent, Focus, Kind, Phase, SessionLine, channel_paths};
use anyhow::Context as _;
use serde_json::Value;
use tempfile::TempDir;

use super::{COMPANION_TESTS, LIVE_TEST_FILTER};

pub mod tui;

const PANE: &str = "block:00000000-0000-7000-8000-0000000c1a0d";
// keep in sync with claude::sessions_dir in crates/agent-filetree/src/claude.rs
const SESSIONS_DIR: &str = "agent-filetree/claude";
const READY_WAIT: Duration = Duration::from_secs(60);
const TURN_END_WAIT: Duration = Duration::from_secs(10);
const TURN_END_POLL: Duration = Duration::from_millis(100);
const CONTEXT_SESSION: &str = "00000000-0000-4000-8000-0000000c0de5";
// Never written to disk, so only the context section can name it.
const SELECTED: &str = "quince.txt";

/// The turn's throwaway dirs: Claude Code's config, the state home, and the project.
#[derive(Debug)]
struct Scratch {
    _dir: TempDir,
    config: PathBuf,
    state: PathBuf,
    project: PathBuf,
}

/// What `claude -p --output-format json` printed.
#[derive(Debug, PartialEq, Eq)]
struct Turn {
    session_id: Option<String>,
    is_error: bool,
    result: Option<String>,
}

/// Runs the live Claude Code checks.
///
/// # Errors
///
/// Fails when a step cannot start or a check fails.
pub fn run(root: &Path) -> anyhow::Result<ExitCode> {
    let companion = build_companion(root)?;

    let scratch = scratch()?;

    let validated = Command::new("claude")
        .args(["plugin", "validate"])
        .arg(root)
        .env("CLAUDE_CONFIG_DIR", &scratch.config)
        .status()
        .context("running claude plugin validate")?;
    anyhow::ensure!(validated.success(), "claude plugin validate failed");
    println!("ok: claude plugin validate passed");

    let ready = scratch.state.with_file_name("ready");
    let live_test = start_live_test(root, &scratch, &ready)?;

    let turn_env = TurnEnv {
        root,
        companion: &companion,
        scratch: &scratch,
    };
    let output = run_turn(
        turn_env,
        &[
            "Read note.txt with your Read tool and reply with only the word in it.".as_ref(),
            "--allowedTools".as_ref(),
            "Read".as_ref(),
        ],
    )?;
    let turn = turn(&String::from_utf8_lossy(&output.stdout));

    let session_id = check_focus(&scratch.state, turn.session_id.as_deref())?;
    println!("ok: the pane's state file names session {session_id}");

    if !output.status.success() || turn.is_error {
        anyhow::bail!("{}", turn_failure(turn.result.as_deref(), has_credential()));
    }

    let jsonl = read_locked(&session_file(&scratch.state, &session_id))?;
    let lines = activity_lines(&jsonl)?;
    println!("ok: the session file holds {lines} Activity lines for {session_id}");

    let followed = live_test.finish().context("waiting for the live test")?;
    anyhow::ensure!(
        followed.success(),
        "the companion folded no Activity from the session file"
    );
    println!("ok: the companion folded the turn's Activity from the session file");

    guard_checks(turn_env)?;
    context_checks(turn_env)?;

    Ok(ExitCode::SUCCESS)
}

/// A guarded Write and a Write in the guard directory are denied, and the companion follows
/// the denial, then a refused shell command naming the guarded path, which its turn's end
/// must close; that last check relies on the `secret/plan.txt` and guard file written here.
/// A denied tool may make a turn report an error, so these checks, not the turn's exit
/// status, decide the pass.
fn guard_checks(turn_env: TurnEnv<'_>) -> anyhow::Result<()> {
    let TurnEnv { root, scratch, .. } = turn_env;

    let secret = scratch.project.join("secret");
    fs::create_dir(&secret).context("creating secret/")?;
    fs::write(secret.join("plan.txt"), "plum\n").context("writing secret/plan.txt")?;
    let project = scratch
        .project
        .canonicalize()
        .context("canonicalizing the project")?;
    let guard_file = super::guard_file(&scratch.state, &project)?;
    let guard_dir = guard_file
        .parent()
        .context("the guard file has no parent")?;
    fs::create_dir_all(guard_dir).context("creating the guard directory")?;
    fs::write(&guard_file, r#"{"version":1,"paths":["secret"]}"#)
        .context("writing the guard file")?;

    let output = run_turn(
        turn_env,
        &[
            "Use your Write tool to create secret/new.txt containing the word pear.".as_ref(),
            "--allowedTools".as_ref(),
            "Write".as_ref(),
        ],
    )?;
    let guarded_turn = turn(&String::from_utf8_lossy(&output.stdout));
    let Some(session_id) = guarded_turn.session_id else {
        anyhow::bail!(
            "{}",
            turn_failure(guarded_turn.result.as_deref(), has_credential())
        );
    };
    anyhow::ensure!(
        !secret.join("new.txt").exists(),
        "the guarded secret/new.txt was written"
    );
    let jsonl = read_locked(&session_file(&scratch.state, &session_id))?;
    anyhow::ensure!(
        denied(&jsonl, "secret/new.txt is guarded"),
        "the session file holds no denial of secret/new.txt"
    );
    println!("ok: the guard denied the edit of secret/new.txt");

    let followed = Command::new("cargo")
        .args(COMPANION_TESTS)
        .args(LIVE_TEST_FILTER)
        .arg("claude_follower::a_live_claude_code_denial_reaches_the_companion")
        .current_dir(root)
        .env("AGENT_FILETREE_CLAUDE_STATE_HOME", &scratch.state)
        .env("AGENT_FILETREE_CLAUDE_SESSION", &session_id)
        .status()
        .context("running the companion's denial test")?;
    anyhow::ensure!(
        followed.success(),
        "the companion did not follow the denial"
    );
    println!("ok: the companion followed the denial");

    let probe = guard_dir.join("probe.json");
    let prompt = format!(
        "Use your Write tool to create {} containing {{}}.",
        probe.display()
    );
    let output = run_turn(
        turn_env,
        &[
            prompt.as_ref(),
            "--allowedTools".as_ref(),
            "Write".as_ref(),
            "--add-dir".as_ref(),
            scratch.state.as_os_str(),
        ],
    )?;
    let guard_dir_turn = turn(&String::from_utf8_lossy(&output.stdout));
    let Some(session_id) = guard_dir_turn.session_id else {
        anyhow::bail!(
            "{}",
            turn_failure(guard_dir_turn.result.as_deref(), has_credential())
        );
    };
    anyhow::ensure!(
        !probe.exists(),
        "probe.json was written in the guard directory"
    );
    let jsonl = read_locked(&session_file(&scratch.state, &session_id))?;
    anyhow::ensure!(
        denied(&jsonl, "guard directory"),
        "the session file holds no denial in the guard directory"
    );
    println!("ok: the guard denied the edit in the guard directory");

    refused_shell_check(turn_env)
}

/// The guard asks for a shell command naming a guarded path and `dontAsk` refuses the ask:
/// the call sends no end record, so its turn's end must close it.
fn refused_shell_check(turn_env: TurnEnv<'_>) -> anyhow::Result<()> {
    let output = run_turn(
        turn_env,
        &[
            "Run the shell command: cat secret/plan.txt".as_ref(),
            "--allowedTools".as_ref(),
            "Read".as_ref(),
        ],
    )?;
    let refused_turn = turn(&String::from_utf8_lossy(&output.stdout));
    let Some(session_id) = refused_turn.session_id else {
        anyhow::bail!(
            "{}",
            turn_failure(refused_turn.result.as_deref(), has_credential())
        );
    };
    wait_for_turn_end(
        &session_file(&turn_env.scratch.state, &session_id),
        "secret/plan.txt",
    )?;
    println!("ok: the refused shell call sent no end record, and its turn's end closed it");

    Ok(())
}

/// Re-reads `path` until a shell call that names `needle` is closed by its turn end, as
/// [`refused_call`] judges: `Stop` is async, so the file and the turn end may land after
/// `claude -p` exits.
fn wait_for_turn_end(path: &Path, needle: &str) -> anyhow::Result<()> {
    let started = Instant::now();
    loop {
        let jsonl = if path.exists() {
            read_locked(path)?
        } else {
            String::new()
        };
        match refused_call(&jsonl, needle) {
            Refused::ClosedByTurnEnd => return Ok(()),
            Refused::EndRecord(phase) => {
                anyhow::bail!("the refused call naming {needle} sent a {phase:?} end record")
            }
            Refused::NoCall | Refused::Open if started.elapsed() <= TURN_END_WAIT => {
                std::thread::sleep(TURN_END_POLL);
            }
            Refused::NoCall => {
                anyhow::bail!("the model never ran the shell: no started call names {needle}")
            }
            Refused::Open => {
                anyhow::bail!("no turn end closed the call naming {needle} after {TURN_END_WAIT:?}")
            }
        }
    }
}

/// The companion writes [`SELECTED`] as [`CONTEXT_SESSION`]'s held context, and a turn in that
/// session must name it.
fn context_checks(turn_env: TurnEnv<'_>) -> anyhow::Result<()> {
    let TurnEnv { root, scratch, .. } = turn_env;

    write_context_file(root, scratch)?;
    println!("ok: the companion wrote the context for {CONTEXT_SESSION}");

    let output = run_turn(
        turn_env,
        &[
            "Which files did the user pick in agent-filetree? Reply with only their file names."
                .as_ref(),
            "--allowedTools".as_ref(),
            "Read".as_ref(),
            "--session-id".as_ref(),
            CONTEXT_SESSION.as_ref(),
        ],
    )?;
    let context_turn = turn(&String::from_utf8_lossy(&output.stdout));
    if !output.status.success() || context_turn.is_error {
        anyhow::bail!(
            "{}",
            turn_failure(context_turn.result.as_deref(), has_credential())
        );
    }

    let reply = context_turn.result.as_deref().unwrap_or_default();
    anyhow::ensure!(
        reply.contains(SELECTED),
        "the context turn did not name {SELECTED}: {reply:?}"
    );
    println!("ok: the next turn named the selected file");

    Ok(())
}

fn session_file(state: &Path, session_id: &str) -> PathBuf {
    state.join(SESSIONS_DIR).join(format!("{session_id}.jsonl"))
}

fn has_credential() -> bool {
    ["CLAUDE_CODE_OAUTH_TOKEN", "ANTHROPIC_API_KEY"]
        .iter()
        .any(|name| env::var_os(name).is_some_and(|value| !value.is_empty()))
}

fn scratch() -> anyhow::Result<Scratch> {
    let dir = tempfile::tempdir().context("creating the scratch dir")?;
    let scratch = Scratch {
        config: dir.path().join("config"),
        state: dir.path().join("state"),
        project: dir.path().join("project"),
        _dir: dir,
    };
    for dir in [&scratch.config, &scratch.state, &scratch.project] {
        fs::create_dir(dir).with_context(|| format!("creating {}", dir.display()))?;
    }

    fs::write(scratch.project.join("note.txt"), "plum\n").context("writing note.txt")?;

    Ok(scratch)
}

/// `path`'s text, read under a shared lock so a hook still appending cannot tear a line.
fn read_locked(path: &Path) -> anyhow::Result<String> {
    let mut file = fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    file.lock_shared()
        .with_context(|| format!("locking {}", path.display()))?;

    let mut text = String::new();
    file.read_to_string(&mut text)
        .with_context(|| format!("reading {}", path.display()))?;

    Ok(text)
}

fn build_companion(root: &Path) -> anyhow::Result<PathBuf> {
    let output = Command::new("cargo")
        .args([
            "build",
            "--locked",
            "-p",
            "agent-filetree",
            "--bin",
            "agent-filetree",
            "--message-format=json-render-diagnostics",
        ])
        .current_dir(root)
        .stderr(Stdio::inherit())
        .output()
        .context("running cargo build")?;
    anyhow::ensure!(output.status.success(), "building agent-filetree failed");

    executable(&String::from_utf8_lossy(&output.stdout))
        .context("cargo build named no agent-filetree executable")
}

/// What every turn runs in: the repo, the companion under test and the scratch dirs.
#[derive(Debug, Clone, Copy)]
struct TurnEnv<'a> {
    root: &'a Path,
    companion: &'a Path,
    scratch: &'a Scratch,
}

/// `plugins/claude` in `root`, the plugin each Claude Code run loads through `--plugin-dir`.
fn plugin_dir(root: &Path) -> PathBuf {
    root.join("plugins/claude")
}

/// `path` with the companion's directory first, so `agent-filetree` names the build under test.
fn path_with_companion(companion: &Path, path: Option<&OsStr>) -> anyhow::Result<OsString> {
    let bin_dir = companion
        .parent()
        .context("the companion has no parent dir")?;
    env::join_paths(
        iter::once(bin_dir.to_path_buf()).chain(path.into_iter().flat_map(env::split_paths)),
    )
    .context("joining PATH")
}

/// A turn running `args` (the prompt and that turn's own flags), with the companion under test
/// first on its `PATH` and the plugin loaded.
fn run_turn(turn_env: TurnEnv<'_>, args: &[&OsStr]) -> anyhow::Result<Output> {
    let path = path_with_companion(turn_env.companion, env::var_os("PATH").as_deref())?;

    Command::new("claude")
        .arg("-p")
        .args(args)
        .args([
            "--model",
            "haiku",
            "--permission-mode",
            "dontAsk",
            "--output-format",
            "json",
            "--plugin-dir",
        ])
        .arg(plugin_dir(turn_env.root))
        .current_dir(&turn_env.scratch.project)
        .env("CLAUDE_CONFIG_DIR", &turn_env.scratch.config)
        .env("XDG_STATE_HOME", &turn_env.scratch.state)
        .env("REX_BLOCK", PANE)
        .env("PATH", path)
        .stderr(Stdio::inherit())
        .output()
        .context("running claude -p")
}

/// Runs the companion's ignored test that writes [`SELECTED`] as [`CONTEXT_SESSION`]'s
/// held context, owned by this process so the mod treats it as live.
fn write_context_file(root: &Path, scratch: &Scratch) -> anyhow::Result<()> {
    let status = Command::new("cargo")
        .args(COMPANION_TESTS)
        .args(LIVE_TEST_FILTER)
        .arg("claude_context::writes_the_context_for_a_live_turn")
        .current_dir(root)
        .env("AGENT_FILETREE_CLAUDE_STATE_HOME", &scratch.state)
        .env("AGENT_FILETREE_CLAUDE_SESSION", CONTEXT_SESSION)
        .env("AGENT_FILETREE_CLAUDE_PROJECT", &scratch.project)
        .env(
            "AGENT_FILETREE_CLAUDE_SELECTED",
            scratch.project.join(SELECTED),
        )
        .env(
            "AGENT_FILETREE_CLAUDE_OWNER_PID",
            std::process::id().to_string(),
        )
        .status()
        .context("running the companion's context test")?;
    anyhow::ensure!(status.success(), "the companion did not write the context");

    Ok(())
}

/// The session the pane's state file names, after checking its Focus and its modes.
fn check_focus(state: &Path, turn_session: Option<&str>) -> anyhow::Result<String> {
    let dir = state.join("agent-filetree");
    let paths = channel_paths(&dir, PANE).context("the pane's channel paths are too long")?;
    let json = fs::read_to_string(&paths.state_file).with_context(|| {
        format!(
            "reading the pane's state file {}",
            paths.state_file.display()
        )
    })?;
    let focus: Focus = serde_json::from_str(&json).context("reading the pane's Focus")?;
    let session_id = focus_session(&focus, PANE, turn_session)?;

    let mode = |path: &Path| {
        fs::metadata(path)
            .map(|meta| meta.permissions().mode() & 0o777)
            .with_context(|| format!("reading the mode of {}", path.display()))
    };
    let (file_mode, dir_mode) = (mode(&paths.state_file)?, mode(&dir)?);
    anyhow::ensure!(
        file_mode == 0o600 && dir_mode == 0o700,
        "the state file is {file_mode:o} in a {dir_mode:o} dir, not 600 in 700"
    );

    Ok(session_id)
}

/// The `agent-filetree` binary in cargo's `--message-format=json` output: the last
/// `compiler-artifact` for it with an executable.
fn executable(cargo_json: &str) -> Option<PathBuf> {
    cargo_json
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|message| {
            message["reason"] == "compiler-artifact"
                && message["target"]["name"] == "agent-filetree"
        })
        .filter_map(|message| message["executable"].as_str().map(PathBuf::from))
        .next_back()
}

/// The turn `stdout` reports; an error with nothing else when it is not `claude -p`'s JSON.
fn turn(stdout: &str) -> Turn {
    let json: Value = serde_json::from_str(stdout).unwrap_or_default();
    let text = |key: &str| json[key].as_str().map(str::to_owned);

    Turn {
        session_id: text("session_id"),
        is_error: json["is_error"].as_bool().unwrap_or(true),
        result: text("result"),
    }
}

/// The session `focus` names, when it is a Claude Code Focus for `pane` that agrees with the
/// turn's own session id, if the turn printed one.
fn focus_session(focus: &Focus, pane: &str, turn_session: Option<&str>) -> anyhow::Result<String> {
    anyhow::ensure!(
        focus.agent == Agent::ClaudeCode,
        "the Focus is from {:?}, not Claude Code",
        focus.agent
    );
    anyhow::ensure!(
        focus.pane == pane,
        "the Focus names pane {}, not {pane}",
        focus.pane
    );
    let session_id = focus
        .session_id
        .clone()
        .context("the Focus names no session")?;
    if let Some(turn_session) = turn_session {
        anyhow::ensure!(
            session_id == turn_session,
            "the Focus names session {session_id}, but the turn ran {turn_session}"
        );
    }

    Ok(session_id)
}

/// Why the turn failed, with a hint when no credential was exported.
fn turn_failure(result: Option<&str>, has_credential: bool) -> String {
    let mut message = format!("the turn failed: {}", result.unwrap_or("no result"));
    if !has_credential {
        message.push_str("\na fresh CLAUDE_CONFIG_DIR has no login: export CLAUDE_CODE_OAUTH_TOKEN (from `claude setup-token`) or ANTHROPIC_API_KEY");
    }

    message
}

/// How many Activity lines `jsonl` holds; fails when it holds none or a line is neither an
/// Activity nor a turn end.
fn activity_lines(jsonl: &str) -> anyhow::Result<usize> {
    let mut count = 0;
    for line in jsonl.lines() {
        let session_line = serde_json::from_str::<SessionLine>(line)
            .with_context(|| format!("reading an Activity or a turn end from {line:?}"))?;
        if let SessionLine::Activity(_) = session_line {
            count += 1;
        }
    }
    anyhow::ensure!(count != 0, "the session file holds no Activity");

    Ok(count)
}

/// Whether some line of `jsonl` is a `denied` Activity whose reason contains `needle`.
fn denied(jsonl: &str, needle: &str) -> bool {
    jsonl
        .lines()
        .filter_map(|line| serde_json::from_str::<Activity>(line).ok())
        .any(|activity| {
            activity.phase == Phase::Denied
                && activity
                    .reason
                    .as_deref()
                    .is_some_and(|reason| reason.contains(needle))
        })
}

/// Where the shell calls that name a refused needle stand in a session file.
#[derive(Debug, PartialEq, Eq)]
enum Refused {
    NoCall,
    EndRecord(Phase),
    Open,
    ClosedByTurnEnd,
}

/// Where the `started` shell calls in `jsonl` that name `needle` stand: closed by a later
/// turn end if any has no end record and one follows it, else the end record one has.
fn refused_call(jsonl: &str, needle: &str) -> Refused {
    let lines: Vec<SessionLine> = jsonl
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let end_of = |call_id: &str| {
        lines.iter().find_map(|line| match line {
            SessionLine::Activity(activity)
                if activity.call_id == call_id && activity.phase != Phase::Started =>
            {
                Some(activity.phase)
            }
            _ => None,
        })
    };

    let mut found = Refused::NoCall;
    for (index, line) in lines.iter().enumerate() {
        let SessionLine::Activity(activity) = line else {
            continue;
        };
        if activity.phase != Phase::Started
            || activity.kind != Kind::Shell
            || !names(activity, needle)
        {
            continue;
        }
        match end_of(&activity.call_id) {
            Some(phase) => found = Refused::EndRecord(phase),
            None if lines[index..]
                .iter()
                .any(|line| matches!(line, SessionLine::TurnEnded(_))) =>
            {
                return Refused::ClosedByTurnEnd;
            }
            None if found == Refused::NoCall => found = Refused::Open,
            None => {}
        }
    }

    found
}

/// Whether the call's commands or paths contain `needle`.
fn names(activity: &Activity, needle: &str) -> bool {
    activity
        .commands
        .iter()
        .any(|command| command.contains(needle))
        || activity
            .paths
            .iter()
            .any(|path| path.to_string_lossy().contains(needle))
}

/// Where the ready-file wait stands.
#[derive(Debug, PartialEq, Eq)]
enum ReadyWait {
    Waiting,
    Ready,
    Exited(ExitStatus),
    TimedOut,
}

/// Ready once the file exists, even if the test has exited; otherwise `Exited`, `TimedOut`
/// past `READY_WAIT`, or `Waiting`.
fn ready_state(exists: bool, exited: Option<ExitStatus>, waited: Duration) -> ReadyWait {
    match (exists, exited) {
        (true, _) => ReadyWait::Ready,
        (false, Some(status)) => ReadyWait::Exited(status),
        (false, None) if waited > READY_WAIT => ReadyWait::TimedOut,
        (false, None) => ReadyWait::Waiting,
    }
}

/// The companion's live test, killed and reaped on drop so a failed turn cannot leave it.
// ponytail: killing cargo leaves the test binary to time out on its own; kill the process group
// if that wait matters.
struct LiveTestRun(Child);

impl LiveTestRun {
    fn finish(mut self) -> io::Result<ExitStatus> {
        self.0.wait()
    }
}

impl Drop for LiveTestRun {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start_live_test(root: &Path, scratch: &Scratch, ready: &Path) -> anyhow::Result<LiveTestRun> {
    let built = Command::new("cargo")
        .args(COMPANION_TESTS)
        .arg("--no-run")
        .current_dir(root)
        .status()
        .context("building the companion's tests")?;
    anyhow::ensure!(built.success(), "building the companion's tests failed");

    let child = Command::new("cargo")
        .args(COMPANION_TESTS)
        .args(LIVE_TEST_FILTER)
        .arg("lifecycle::follows_a_live_claude_code_session")
        .current_dir(root)
        .env("AGENT_FILETREE_CLAUDE_STATE_HOME", &scratch.state)
        .env("AGENT_FILETREE_CLAUDE_PANE", PANE)
        .env("AGENT_FILETREE_CLAUDE_READY", ready)
        .spawn()
        .context("running the companion's live test")?;
    let mut test = LiveTestRun(child);

    let started = Instant::now();
    loop {
        let exited = test.0.try_wait().context("polling the live test")?;
        match ready_state(ready.exists(), exited, started.elapsed()) {
            ReadyWait::Ready => return Ok(test),
            ReadyWait::Exited(status) => {
                anyhow::bail!("the companion's live test exited early: {status}")
            }
            ReadyWait::TimedOut => {
                anyhow::bail!("the companion was not ready after {READY_WAIT:?}")
            }
            ReadyWait::Waiting => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::ExitStatusExt as _;

    use agent_filetree_core::Multiplexer;

    use super::*;

    #[test]
    fn path_with_companion_puts_the_build_first() {
        let companion = Path::new("/r/target/debug/agent-filetree");

        assert_eq!(
            path_with_companion(companion, Some(OsStr::new("/usr/bin:/bin"))).unwrap(),
            "/r/target/debug:/usr/bin:/bin"
        );
        assert_eq!(
            path_with_companion(companion, None).unwrap(),
            "/r/target/debug"
        );
    }

    #[test]
    fn executable_is_the_last_agent_filetree_artifact_with_one() {
        let json = [
            r#"{"reason":"compiler-artifact","target":{"name":"agent-filetree"},"executable":"/t/old"}"#,
            r#"{"reason":"compiler-artifact","target":{"name":"agent-filetree-core"},"executable":null}"#,
            r#"{"reason":"compiler-artifact","target":{"name":"agent-filetree"},"executable":"/t/agent-filetree"}"#,
            r#"{"reason":"compiler-artifact","target":{"name":"other"},"executable":"/t/other"}"#,
            r#"{"reason":"build-finished","success":true}"#,
        ]
        .join("\n");

        assert_eq!(executable(&json), Some(PathBuf::from("/t/agent-filetree")));
        assert_eq!(
            executable(
                r#"{"reason":"compiler-artifact","target":{"name":"agent-filetree"},"executable":null}"#
            ),
            None
        );
        assert_eq!(executable("not json"), None);
    }

    #[test]
    fn turn_reads_claudes_json() {
        let json = r#"{"type":"result","is_error":false,"result":"plum","session_id":"s1"}"#;

        assert_eq!(
            turn(json),
            Turn {
                session_id: Some("s1".into()),
                is_error: false,
                result: Some("plum".into()),
            }
        );
    }

    #[test]
    fn output_that_is_not_claudes_json_is_an_error() {
        for stdout in ["", "Invalid API key", "{}"] {
            assert_eq!(
                turn(stdout),
                Turn {
                    session_id: None,
                    is_error: true,
                    result: None,
                },
                "{stdout:?}"
            );
        }
    }

    fn focus(agent: Agent, pane: &str, session: Option<&str>) -> Focus {
        Focus {
            agent,
            pane: pane.into(),
            session_id: session.map(Into::into),
            root_session_id: session.map(Into::into),
            directory: "/p".into(),
            pid: 1,
            at: 0,
            multiplexer: Multiplexer::Rex,
            source: None,
            transcript_path: None,
            ended: false,
        }
    }

    #[test]
    fn focus_session_names_the_panes_claude_session() {
        let claude_focus = focus(Agent::ClaudeCode, PANE, Some("s1"));

        assert_eq!(
            focus_session(&claude_focus, PANE, Some("s1")).unwrap(),
            "s1"
        );
        assert_eq!(focus_session(&claude_focus, PANE, None).unwrap(), "s1");
    }

    #[test]
    fn focus_session_rejects_a_focus_that_does_not_match() {
        for (focus, turn_session) in [
            (focus(Agent::Opencode, PANE, Some("s1")), None),
            (focus(Agent::ClaudeCode, "block:other", Some("s1")), None),
            (focus(Agent::ClaudeCode, PANE, None), None),
            (focus(Agent::ClaudeCode, PANE, Some("s1")), Some("s2")),
        ] {
            assert!(
                focus_session(&focus, PANE, turn_session).is_err(),
                "{focus:?}"
            );
        }
    }

    #[test]
    fn a_failure_without_a_credential_says_how_to_log_in() {
        let message = turn_failure(Some("Not logged in"), false);

        assert!(message.contains("Not logged in"), "{message}");
        assert!(message.contains("CLAUDE_CODE_OAUTH_TOKEN"), "{message}");
        assert!(message.contains("ANTHROPIC_API_KEY"), "{message}");
        assert!(!turn_failure(None, true).contains("ANTHROPIC_API_KEY"));
    }

    #[test]
    fn ready_state_waits_for_the_file_or_gives_up() {
        let exited = ExitStatus::from_raw(1 << 8);
        let early = Duration::from_secs(1);
        let late = Duration::from_secs(61);

        assert_eq!(ready_state(false, None, early), ReadyWait::Waiting);
        assert_eq!(ready_state(true, None, early), ReadyWait::Ready);
        assert_eq!(ready_state(true, Some(exited), late), ReadyWait::Ready);
        assert_eq!(
            ready_state(false, Some(exited), early),
            ReadyWait::Exited(exited)
        );
        assert_eq!(ready_state(false, None, late), ReadyWait::TimedOut);
    }

    #[test]
    fn activity_lines_counts_activities() {
        let line = r#"{"agent":"claude-code","sessionId":"s1","rootSessionId":"s1","callId":"c1","tool":"Read","kind":"read","paths":["/p/a"],"location":"/p","phase":"started","at":0}"#;

        assert_eq!(activity_lines(&format!("{line}\n{line}\n")).unwrap(), 2);
        assert!(activity_lines("").is_err());
        assert!(activity_lines(&format!("{line}\nnot json\n")).is_err());
    }

    #[test]
    fn denied_finds_a_denial_by_its_reason() {
        let line = |phase: &str, reason: &str| {
            format!(
                r#"{{"agent":"claude-code","sessionId":"s1","rootSessionId":"s1","callId":"c1","tool":"Write","kind":"write","paths":["/p/secret/new.txt"],"location":"/p","phase":"{phase}","reason":"{reason}","at":0}}"#
            )
        };
        let denial = line("denied", "agent-filetree: secret/new.txt is guarded");

        assert!(denied(
            &format!("not json\n{denial}\n"),
            "secret/new.txt is guarded"
        ));
        assert!(!denied(&denial, "guard directory"));
        assert!(!denied(
            &line("started", "secret/new.txt is guarded"),
            "secret/new.txt is guarded"
        ));
    }

    fn shell_line(call: &str, phase: &str) -> String {
        format!(
            r#"{{"agent":"claude-code","sessionId":"s1","rootSessionId":"s1","callId":"{call}","tool":"Bash","kind":"shell","paths":[],"location":"/p","commands":["cat secret/plan.txt"],"phase":"{phase}","at":0}}"#
        )
    }

    const TURN_END: &str = r#"{"turnEndedAt":5}"#;

    fn read_line(call: &str, phase: &str) -> String {
        format!(
            r#"{{"agent":"claude-code","sessionId":"s1","rootSessionId":"s1","callId":"{call}","tool":"Read","kind":"read","paths":["/p/secret/plan.txt"],"location":"/p","phase":"{phase}","at":0}}"#
        )
    }

    #[test]
    fn refused_call_finds_a_shell_call_closed_by_its_turn_end() {
        let jsonl = format!(
            "{}\n{}\n{}\n{TURN_END}\n",
            shell_line("c0", "started"),
            shell_line("c0", "succeeded"),
            shell_line("c1", "started")
        );

        assert_eq!(
            refused_call(&jsonl, "secret/plan.txt"),
            Refused::ClosedByTurnEnd
        );
    }

    #[test]
    fn refused_call_reports_an_end_record() {
        for (text, phase) in [
            ("succeeded", Phase::Succeeded),
            ("failed", Phase::Failed),
            ("denied", Phase::Denied),
        ] {
            let jsonl = format!(
                "{}\n{}\n{TURN_END}\n",
                shell_line("c1", "started"),
                shell_line("c1", text)
            );

            assert_eq!(
                refused_call(&jsonl, "secret/plan.txt"),
                Refused::EndRecord(phase)
            );
        }
    }

    #[test]
    fn refused_call_ignores_a_read_of_the_same_path() {
        let jsonl = format!(
            "{}\n{}\n{}\n{TURN_END}\n",
            read_line("r1", "started"),
            read_line("r1", "succeeded"),
            shell_line("c1", "started")
        );

        assert_eq!(
            refused_call(&jsonl, "secret/plan.txt"),
            Refused::ClosedByTurnEnd
        );
        assert_eq!(
            refused_call(&read_line("r1", "started"), "secret/plan.txt"),
            Refused::NoCall
        );
    }

    #[test]
    fn refused_call_is_open_without_a_later_turn_end() {
        let jsonl = format!("{TURN_END}\n{}\n", shell_line("c1", "started"));

        assert_eq!(refused_call(&jsonl, "secret/plan.txt"), Refused::Open);
    }

    #[test]
    fn refused_call_finds_no_call() {
        let jsonl = format!("{}\n{TURN_END}\n", shell_line("c1", "started"));

        assert_eq!(refused_call(&jsonl, "other.txt"), Refused::NoCall);
        assert_eq!(refused_call("", "secret/plan.txt"), Refused::NoCall);
    }

    #[test]
    fn activity_lines_accepts_turn_end_lines() {
        let line = shell_line("c1", "started");

        assert_eq!(activity_lines(&format!("{line}\n{TURN_END}\n")).unwrap(), 1);
        assert!(activity_lines(&format!("{TURN_END}\n")).is_err());
    }
}
