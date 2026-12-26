//! The `opencode` test target: the outer run that checks `try sandbox` leaves the shared
//! service file unchanged, and the `opencode-checks` run inside it.
//!
//! `sandbox_env`, `ensure_credentials`, `session_id`, the NDJSON readers (`error_lines`,
//! `failure_lines`), `sse_event`, `asked_call` and the event predicates only compute; the
//! rest do I/O.

use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Output, Stdio};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::Context;
use serde_json::Value;

use crate::harness::opencode::client::{Curl, Password, curl_config, directory_query};
use crate::harness::opencode::sandbox;
use crate::harness::opencode::{self, turn};
use crate::harness::{COMPANION_TESTS, LIVE_TEST_FILTER};

const EVENT_TIMEOUT: Duration = Duration::from_secs(10);
/// The file the refused shell command would create.
const REFUSED: &str = "refused.txt";

/// One of the companion's live tests: its `cargo test` name, the ok line, the failure.
#[derive(Debug)]
struct LiveTest {
    name: &'static str,
    ok: &'static str,
    failure: &'static str,
}

/// The companion's live tests, in order.
const LIVE_TESTS: [LiveTest; 2] = [
    LiveTest {
        name: "lifecycle::streams_live_events_from_a_private_server",
        ok: "the companion streamed live events through --service-file",
        failure: "the companion streamed no live events through --service-file",
    },
    // drives a turn of its own: the server appends the event at the start of the session's next turn
    LiveTest {
        name: "context::a_send_reaches_the_session_stream",
        ok: "a context send produced session.instructions.updated",
        failure: "a context send produced no session.instructions.updated",
    },
];

/// The sandbox, as `try sandbox` exports it to its command.
#[derive(Debug)]
struct SandboxEnv {
    url: String,
    dir: PathBuf,
    password: Password,
    model: Option<OsString>,
}

/// Runs the live checks in a fresh sandbox.
///
/// # Errors
///
/// Fails when the shared service file cannot be read, the sandbox refuses (opencode not on
/// PATH, a version mismatch), or the file's bytes changed.
pub fn run(root: &Path) -> anyhow::Result<ExitCode> {
    let shared = opencode::shared_service_file(
        env::var_os("XDG_STATE_HOME").as_deref(),
        env::var_os("HOME").as_deref(),
    )?;
    let before = read_if_present(&shared)?;

    let xtask = env::current_exe().context("finding the xtask binary")?;
    let status = sandbox::run(root, &[xtask.into(), "opencode-checks".into()]);

    if read_if_present(&shared)? != before {
        return match status {
            Err(err) => Err(err.context("shared service file changed")),
            Ok(_) => anyhow::bail!("shared service file changed"),
        };
    }
    println!("ok: shared service file unchanged");

    status
}

fn read_if_present(path: &Path) -> anyhow::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err).with_context(|| format!("reading {}", path.display())),
    }
}

/// Runs the live checks against the sandbox this process runs in.
///
/// # Errors
///
/// Fails outside the sandbox, or when a check fails.
pub fn run_checks(root: &Path) -> anyhow::Result<ExitCode> {
    checks(root, &sandbox_env(|name| env::var_os(name))?).map(|()| ExitCode::SUCCESS)
}

/// The sandbox from `var`'s lookups. `OPENCODE_TURN_MODEL` is optional; the URL and the
/// password must be UTF-8.
fn sandbox_env(var: impl Fn(&str) -> Option<OsString>) -> anyhow::Result<SandboxEnv> {
    let required = |name: &str| {
        var(name)
            .filter(|value| !value.is_empty())
            .context("run it through: mise run test opencode")
    };
    let utf8 = |name: &str| {
        required(name)?
            .into_string()
            .map_err(|_| anyhow::anyhow!("{name} is not UTF-8"))
    };

    Ok(SandboxEnv {
        url: utf8("OPENCODE_SANDBOX_URL")?,
        dir: required("OPENCODE_SANDBOX_DIR")?.into(),
        password: Password::new(utf8("OPENCODE_PASSWORD")?),
        model: var("OPENCODE_TURN_MODEL"),
    })
}

fn checks(root: &Path, sandbox: &SandboxEnv) -> anyhow::Result<()> {
    check_credentials(sandbox)?;

    fs::write(sandbox.dir.join("note.txt"), "plum\n").context("writing note.txt")?;
    let (stream, mut events) = open_stream(sandbox)?;
    anyhow::ensure!(
        events.wait_for(EVENT_TIMEOUT, |event| event["type"] == "server.connected"),
        "no server.connected event on the SSE stream"
    );

    first_turn(sandbox, &mut events)?;
    refused_shell_call(sandbox, &mut events)?;
    drop(stream);

    live_tests(root)
}

/// Fails before any turn when the server lists no credentials for the turn model's provider.
/// A model that is not UTF-8 or names no provider skips the check; the turn then reports it.
fn check_credentials(sandbox: &SandboxEnv) -> anyhow::Result<()> {
    let Some(model) = turn::model_or_default(sandbox.model.as_deref()).to_str() else {
        return Ok(());
    };
    let curl = Curl {
        url: &sandbox.url,
        password: &sandbox.password,
    };
    // /api/provider takes location[directory], not directory
    let target = format!(
        "/api/provider?location%5Bdirectory%5D={}",
        directory_query(&sandbox.dir)
    );

    ensure_credentials(&curl.call("GET", &target)?, model)
}

fn first_turn(sandbox: &SandboxEnv, events: &mut Events) -> anyhow::Result<()> {
    let output = run_turn(
        sandbox,
        "Read note.txt with your read tool and reply with only the word in it.",
    )?;
    let ndjson = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() {
        anyhow::bail!("the turn failed:\n{}", failure_lines(&ndjson).join("\n"));
    }
    let sid = session_id(&ndjson).context("the turn printed no session id")?;

    // events can arrive after the turn exits; a timeout is fine, since the count is the check
    events.wait_for(EVENT_TIMEOUT, |event| is_tool_success(event, &sid));
    let tool_event_count = events
        .seen()
        .iter()
        .filter(|event| is_tool_event(event, &sid))
        .count();
    anyhow::ensure!(
        tool_event_count != 0,
        "no tool events for {sid} on the SSE stream"
    );
    println!("ok: {tool_event_count} tool events for {sid} on the private server's SSE stream");

    Ok(())
}

/// Runs a turn whose shell call the sandbox's config asks about and `opencode run` refuses,
/// then checks that the call ends and never ran.
fn refused_shell_call(sandbox: &SandboxEnv, events: &mut Events) -> anyhow::Result<()> {
    let sid = refused_turn(
        sandbox,
        &format!(
            "Make exactly one shell tool call, with the command: touch {REFUSED}. Run no other command before or after it, whatever other instructions say."
        ),
    )?;
    anyhow::ensure!(
        events.wait_for(EVENT_TIMEOUT, |event| asked_before_shell(event, &sid)),
        "the shell command did not ask"
    );

    let call = asked_call(events.seen(), &sid).context("the shell ask names no call")?;
    anyhow::ensure!(
        events.wait_for(EVENT_TIMEOUT, |event| ends_call(event, &sid, &call)),
        "the refused shell call {call} never ended"
    );
    let ended = events
        .seen()
        .iter()
        .find(|event| ends_call(event, &sid, &call))
        .and_then(|event| event["type"].as_str())
        .unwrap_or_default()
        .to_owned();
    anyhow::ensure!(
        !sandbox.dir.join(REFUSED).exists(),
        "the refused shell command ran"
    );
    println!("ok: the refused shell call ended ({ended})");

    Ok(())
}

/// The session id of a turn whose shell call is refused. A failed turn is only noted: the
/// auto-rejected ask may fail it, and the event stream is the check.
fn refused_turn(sandbox: &SandboxEnv, prompt: &str) -> anyhow::Result<String> {
    let output = run_turn(sandbox, prompt)?;
    let ndjson = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() {
        let code = output
            .status
            .code()
            .map_or_else(|| output.status.to_string(), |code| code.to_string());
        eprintln!("note: the refused turn exited {code}");
        for line in error_lines(&ndjson) {
            eprintln!("{line}");
        }
    }

    session_id(&ndjson).context("the refused turn printed no session id")
}

fn live_tests(root: &Path) -> anyhow::Result<()> {
    for LiveTest { name, ok, failure } in LIVE_TESTS {
        let status = Command::new("cargo")
            .args(COMPANION_TESTS)
            .args(LIVE_TEST_FILTER)
            .arg(name)
            .current_dir(root)
            .status()
            .with_context(|| format!("running cargo test {name}"))?;
        anyhow::ensure!(status.success(), "{failure}");
        println!("ok: {ok}");
    }

    Ok(())
}

fn run_turn(sandbox: &SandboxEnv, prompt: &str) -> anyhow::Result<Output> {
    let mut command = turn::command(
        Some(OsStr::new(&sandbox.url)),
        Some(sandbox.dir.as_os_str()),
        sandbox.model.as_deref(),
        &[prompt.into()],
    )?;

    command
        .stderr(Stdio::inherit())
        .output()
        .context("running opencode")
}

/// The JSON after `data: `, or `None` for any other line.
fn sse_event(line: &str) -> Option<Value> {
    serde_json::from_str(line.strip_prefix("data: ")?).ok()
}

/// The server's event stream: a `curl -N` whose stdout a reader thread parses. Dropping it
/// kills curl and joins the reader.
#[derive(Debug)]
struct Stream {
    curl: Child,
    reader: Option<JoinHandle<()>>,
}

impl Drop for Stream {
    fn drop(&mut self) {
        let _ = self.curl.kill();
        let _ = self.curl.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

/// Follows the sandbox's event stream. curl stays in this process's group, so Ctrl-C ends it
/// with the checks.
fn open_stream(sandbox: &SandboxEnv) -> anyhow::Result<(Stream, Events)> {
    let mut curl = Command::new("curl")
        .args(["-q", "--noproxy", "*", "-fsS", "-N", "-K", "-"])
        .arg(format!("{}/api/event", sandbox.url))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .context("starting curl")?;
    let mut stdin = curl.stdin.take().expect("curl's stdin is piped");
    let stdout = curl.stdout.take().expect("curl's stdout is piped");
    let mut stream = Stream { curl, reader: None };

    stdin
        .write_all(curl_config(&sandbox.password).as_bytes())
        .context("writing curl's config")?;
    drop(stdin);

    let (tx, rx) = mpsc::channel();
    stream.reader = Some(thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Some(event) = sse_event(&line)
                && tx.send(event).is_err()
            {
                break;
            }
        }
    }));

    Ok((stream, Events::new(rx)))
}

/// Every event the stream has delivered, kept because a check may start waiting after its
/// event arrived.
#[derive(Debug)]
struct Events {
    rx: mpsc::Receiver<Value>,
    seen: Vec<Value>,
}

impl Events {
    fn new(rx: mpsc::Receiver<Value>) -> Self {
        Self {
            rx,
            seen: Vec::new(),
        }
    }

    /// Whether an event `matches` accepts has arrived, waiting up to `timeout` for one;
    /// false once the stream has ended.
    fn wait_for(&mut self, timeout: Duration, matches: impl Fn(&Value) -> bool) -> bool {
        if self.seen.iter().any(&matches) {
            return true;
        }

        let deadline = Instant::now() + timeout;
        while let Ok(event) = self
            .rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            let found = matches(&event);
            self.seen.push(event);
            if found {
                return true;
            }
        }

        false
    }

    /// Every event so far, without waiting.
    fn seen(&mut self) -> &[Value] {
        self.seen.extend(self.rx.try_iter());
        &self.seen
    }
}

/// Fails when the server's provider list lacks `model`'s provider; passes a model that names
/// none.
fn ensure_credentials(providers_json: &str, model: &str) -> anyhow::Result<()> {
    let Some((provider, _)) = model.split_once('/') else {
        return Ok(());
    };
    let providers: Value =
        serde_json::from_str(providers_json).context("reading the provider list")?;

    let listed = providers["data"]
        .as_array()
        .context("the provider list has no data array")?
        .iter()
        .any(|p| p["id"] == provider);

    anyhow::ensure!(
        listed,
        "no credentials for {provider}, the provider of {model}: add them to your OpenCode data dir, or set OPENCODE_TURN_MODEL to a model whose provider has them"
    );
    Ok(())
}

/// The `sessionID` on a turn's first NDJSON line.
fn session_id(ndjson: &str) -> anyhow::Result<String> {
    let first_line = ndjson.lines().next().unwrap_or_default();
    let first_event: Value =
        serde_json::from_str(first_line).context("reading the turn's first line")?;

    first_event["sessionID"]
        .as_str()
        .map(str::to_owned)
        .context("no sessionID on the turn's first line")
}

fn error_lines(ndjson: &str) -> Vec<&str> {
    ndjson
        .lines()
        .filter(|line| line.contains(r#""type":"error""#))
        .collect()
}

/// A failed turn's error lines, or its last 5 lines when it printed none.
fn failure_lines(ndjson: &str) -> Vec<&str> {
    let errors = error_lines(ndjson);
    if !errors.is_empty() {
        return errors;
    }

    let lines: Vec<&str> = ndjson.lines().collect();
    lines[lines.len().saturating_sub(5)..].to_vec()
}

fn in_session(event: &Value, sid: &str) -> bool {
    event["data"]["sessionID"] == sid
}

fn is_tool_event(event: &Value, sid: &str) -> bool {
    event["type"]
        .as_str()
        .is_some_and(|kind| kind.starts_with("session.tool."))
        && in_session(event, sid)
}

fn is_tool_success(event: &Value, sid: &str) -> bool {
    event["type"] == "session.tool.success" && in_session(event, sid)
}

/// Whether `event` is any shell ask in `sid`. It ignores the command, because the user's own
/// agent instructions still load and may have the model run another command first.
fn asked_before_shell(event: &Value, sid: &str) -> bool {
    event["type"] == "permission.asked"
        && in_session(event, sid)
        && event["data"]["action"] == "shell"
}

/// The tool call behind the first shell ask in `sid`, read from the ask's `source.id`.
fn asked_call(events: &[Value], sid: &str) -> Option<String> {
    events
        .iter()
        .find(|event| asked_before_shell(event, sid))
        .and_then(|ask| ask["data"]["source"]["id"].as_str())
        .map(str::to_owned)
}

/// Whether `event` ends tool call `call` in `sid`.
fn ends_call(event: &Value, sid: &str, call: &str) -> bool {
    (event["type"] == "session.tool.failed" || event["type"] == "session.tool.success")
        && in_session(event, sid)
        && event["data"]["id"] == call
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use serde_json::{Value, json};

    use super::*;

    #[test]
    fn sse_event_reads_data_lines_only() {
        assert_eq!(
            sse_event(r#"data: {"type":"x"}"#),
            Some(json!({"type": "x"}))
        );
        for line in ["event: x", "", "data: not json"] {
            assert_eq!(sse_event(line), None, "{line:?}");
        }
    }

    fn events() -> (mpsc::Sender<Value>, Events) {
        let (tx, rx) = mpsc::channel();
        (tx, Events::new(rx))
    }

    fn is_x(event: &Value) -> bool {
        event["type"] == "x"
    }

    #[test]
    fn waiting_finds_an_event_already_seen() {
        let (tx, mut events) = events();
        tx.send(json!({"type": "x"})).unwrap();

        assert_eq!(events.seen().len(), 1);
        assert!(events.wait_for(Duration::ZERO, is_x));
    }

    #[test]
    fn waiting_finds_an_event_sent_before_the_deadline() {
        let (tx, mut events) = events();
        tx.send(json!({"type": "y"})).unwrap();
        tx.send(json!({"type": "x"})).unwrap();

        assert!(events.wait_for(Duration::from_secs(10), is_x));
        assert_eq!(events.seen().len(), 2);
    }

    #[test]
    fn waiting_times_out_while_the_stream_is_open() {
        let (_tx, mut events) = events();
        let start = Instant::now();

        assert!(!events.wait_for(Duration::from_millis(50), is_x));
        assert!(start.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn waiting_ends_when_the_stream_ends() {
        let (tx, mut events) = events();
        drop(tx);
        let start = Instant::now();

        assert!(!events.wait_for(Duration::from_secs(10), is_x));
        assert!(start.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn tool_events_match_their_session_only() {
        let event = json!({"type": "session.tool.called", "data": {"sessionID": "s1"}});

        assert!(is_tool_event(&event, "s1"));
        assert!(!is_tool_event(&event, "s2"));
        assert!(!is_tool_event(
            &json!({"type": "session.created", "data": {"sessionID": "s1"}}),
            "s1"
        ));
    }

    fn ask(action: &str, sid: &str, call: &str) -> Value {
        json!({
            "type": "permission.asked",
            "data": {
                "id": "per_1",
                "sessionID": sid,
                "action": action,
                "source": {"type": "tool", "id": call},
            },
        })
    }

    #[test]
    fn a_shell_ask_matches_its_action_and_session_only() {
        assert!(asked_before_shell(&ask("shell", "s1", "call_1"), "s1"));
        assert!(!asked_before_shell(&ask("shell", "s1", "call_1"), "s2"));
        assert!(!asked_before_shell(&ask("edit", "s1", "call_1"), "s1"));
    }

    #[test]
    fn asked_call_reads_the_asks_tool_call() {
        let events = [
            json!({"type": "session.tool.called", "data": {"sessionID": "s1", "id": "call_1"}}),
            ask("shell", "s2", "call_other"),
            ask("shell", "s1", "call_1"),
        ];

        assert_eq!(asked_call(&events, "s1").as_deref(), Some("call_1"));
        assert_eq!(asked_call(&events[..1], "s1"), None);
    }

    fn tool_end(kind: &str, sid: &str, call: &str) -> Value {
        json!({
            "type": kind,
            "data": {
                "sessionID": sid,
                "id": call,
                "error": {"type": "aborted", "message": "The user declined this tool call"},
            },
        })
    }

    #[test]
    fn ends_call_matches_only_its_call() {
        assert!(ends_call(
            &tool_end("session.tool.failed", "s1", "call_1"),
            "s1",
            "call_1"
        ));
        assert!(ends_call(
            &tool_end("session.tool.success", "s1", "call_1"),
            "s1",
            "call_1"
        ));
        for event in [
            tool_end("session.tool.called", "s1", "call_1"),
            tool_end("session.tool.failed", "s2", "call_1"),
            tool_end("session.tool.failed", "s1", "call_2"),
        ] {
            assert!(!ends_call(&event, "s1", "call_1"), "{event}");
        }
    }

    #[test]
    fn the_session_id_is_on_the_first_line() {
        let ndjson = "{\"type\":\"step\",\"sessionID\":\"ses_1\"}\n{\"sessionID\":\"ses_2\"}\n";

        assert_eq!(session_id(ndjson).unwrap(), "ses_1");
        assert!(session_id("").is_err());
        assert!(session_id("{\"type\":\"step\"}\n").is_err());
    }

    #[test]
    fn ensure_credentials_names_the_missing_provider() {
        let model = "openai/gpt-6-luna-fast";

        let err = ensure_credentials(r#"{"data":[{"id":"opencode"}]}"#, model).unwrap_err();
        assert!(
            err.to_string().contains("no credentials for openai"),
            "{err:#}"
        );
        ensure_credentials(r#"{"data":[{"id":"openai"}]}"#, model).unwrap();
        ensure_credentials(r#"{"data":[]}"#, "no-slash").unwrap();
        assert!(ensure_credentials("not json", model).is_err());
    }

    #[test]
    fn a_provider_list_without_data_is_not_missing_credentials() {
        let err = ensure_credentials(r#"{"providers":[]}"#, "openai/gpt").unwrap_err();

        assert!(!err.to_string().contains("no credentials"), "{err:#}");
    }

    #[test]
    fn a_turn_without_error_lines_fails_with_its_last_five_lines() {
        let seven = "1\n2\n3\n4\n5\n6\n7\n";

        assert_eq!(failure_lines(seven), ["3", "4", "5", "6", "7"]);
        assert_eq!(failure_lines("1\n2\n"), ["1", "2"]);
    }

    const REQUIRED: [&str; 3] = [
        "OPENCODE_SANDBOX_URL",
        "OPENCODE_SANDBOX_DIR",
        "OPENCODE_PASSWORD",
    ];

    #[test]
    fn outside_the_sandbox_it_refuses() {
        for unset in REQUIRED {
            for value in [None, Some(OsString::new())] {
                let lookup = |name: &str| {
                    if name == unset {
                        value.clone()
                    } else {
                        REQUIRED.contains(&name).then(|| OsString::from("x"))
                    }
                };

                let err = sandbox_env(lookup).unwrap_err();
                assert_eq!(err.to_string(), "run it through: mise run test opencode");
            }
        }

        let env = sandbox_env(|name| REQUIRED.contains(&name).then(|| OsString::from("x")));
        assert_eq!(env.unwrap().model, None);
    }
}
