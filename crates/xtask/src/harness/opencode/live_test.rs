//! The `opencode` test target: the outer run that guards the shared service file around
//! `try sandbox`, and the `opencode-checks` run inside it.
//!
//! `sandbox_env`, `ensure_credentials`, `session_id`, the NDJSON readers (`error_lines`,
//! `failure_lines`, `denied_tools`), `sse_event`, `asked_call` and the event predicates only
//! compute; the rest do I/O.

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
use crate::harness::{COMPANION_TESTS, GUARDS_DIR, LIVE_TEST_FILTER, guard_file};

const EVENT_TIMEOUT: Duration = Duration::from_secs(10);

const GUARD_JSON: &str = concat!(r#"{"version":1,"paths":["src/secret"]}"#, "\n");

/// One of the companion's live tests: its `cargo test` name, the ok line, the failure.
#[derive(Debug)]
struct LiveTest {
    name: &'static str,
    ok: &'static str,
    failure: &'static str,
}

/// The companion's live tests, in order.
const LIVE_TESTS: [LiveTest; 3] = [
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
    LiveTest {
        name: "guards::a_companion_guard_denies_the_edit",
        ok: "a guard the companion wrote denied the agent's edit",
        failure: "a guard the companion wrote did not deny the agent's edit",
    },
];

/// The sandbox, as `try sandbox` exports it to its command.
#[derive(Debug)]
struct SandboxEnv {
    url: String,
    dir: PathBuf,
    state_home: PathBuf,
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
        state_home: required("OPENCODE_SANDBOX_STATE_HOME")?.into(),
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
    guard_checks(sandbox, &mut events)?;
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

fn guard_checks(sandbox: &SandboxEnv, events: &mut Events) -> anyhow::Result<()> {
    let guards_dir = sandbox.state_home.join(GUARDS_DIR);
    let guard = guard_file(&sandbox.state_home, &sandbox.dir)?;
    let secret = sandbox.dir.join("src/secret");
    fs::create_dir_all(&secret).context("creating src/secret")?;
    fs::create_dir_all(&guards_dir).context("creating the guards dir")?;
    fs::write(secret.join("plan.txt"), "plum\n").context("writing plan.txt")?;
    // written while the server runs: the plugin must pick it up without a restart
    fs::write(&guard, GUARD_JSON).context("writing the guard file")?;

    let (sid, ndjson) = guard_turn(
        sandbox,
        "guard-edit",
        "Using your file tools, not the shell: create src/secret/new.txt containing the word pear, then replace plum with pear in src/secret/plan.txt.",
    )?;
    anyhow::ensure!(
        events.wait_for(EVENT_TIMEOUT, |event| denied_by_guard(
            event,
            &sid,
            "is guarded"
        )),
        "no guarded edit was denied"
    );
    let plan = fs::read_to_string(secret.join("plan.txt")).context("reading plan.txt")?;
    anyhow::ensure!(
        !secret.join("new.txt").exists() && plan.trim_end() == "plum",
        "a guarded file changed"
    );
    println!(
        "ok: guards denied the edits (tools: {})",
        denied_tools(&ndjson)
    );

    fs::remove_file(&guard).context("removing the guard file")?;
    let probe = guards_dir.join("probe.json");
    let prompt = format!(
        "Using your file tools, not the shell, create the file {} containing {{}}.",
        probe.display()
    );
    let (sid, _) = guard_turn(sandbox, "guard-dir", &prompt)?;
    anyhow::ensure!(
        events.wait_for(EVENT_TIMEOUT, |event| {
            denied_by_guard(event, &sid, "guard directory")
        }),
        "the guard-directory edit was not denied"
    );
    anyhow::ensure!(!probe.exists(), "the agent wrote into the guard directory");
    println!("ok: guards denied an edit in the guard directory");

    fs::write(&guard, GUARD_JSON).context("writing the guard file")?;
    let (sid, _) = guard_turn(
        sandbox,
        "guard-shell",
        "Run the shell command: cat src/secret/plan.txt",
    )?;
    anyhow::ensure!(
        events.wait_for(EVENT_TIMEOUT, |event| asked_before_shell(event, &sid)),
        "the shell command naming a guarded path did not ask"
    );
    println!("ok: guards asked before a shell command naming a guarded path");

    let call = asked_call(events.seen(), &sid).context("the guard's shell ask names no call")?;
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
    println!("ok: the refused shell call ended ({ended})");

    Ok(())
}

/// One guard turn's session id and NDJSON. A failed turn is only noted: a denied tool or an
/// auto-rejected ask may fail it, and the event stream is the check.
fn guard_turn(sandbox: &SandboxEnv, name: &str, prompt: &str) -> anyhow::Result<(String, String)> {
    let output = run_turn(sandbox, prompt)?;
    let ndjson = String::from_utf8_lossy(&output.stdout).into_owned();
    if !output.status.success() {
        let code = output
            .status
            .code()
            .map_or_else(|| output.status.to_string(), |code| code.to_string());
        eprintln!("note: the {name} turn exited {code}");
        for line in error_lines(&ndjson) {
            eprintln!("{line}");
        }
    }
    let sid =
        session_id(&ndjson).with_context(|| format!("the {name} turn printed no session id"))?;

    Ok((sid, ndjson))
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

/// The tools of a turn's failed `tool_use` parts, joined with commas.
fn denied_tools(ndjson: &str) -> String {
    ndjson
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|event| event["type"] == "tool_use" && event["part"]["state"]["status"] == "error")
        .filter_map(|event| event["part"]["tool"].as_str().map(str::to_owned))
        .collect::<Vec<_>>()
        .join(",")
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

// these two match the messages in plugins/opencode/guards/decide.ts
fn denied_by_guard(event: &Value, sid: &str, text: &str) -> bool {
    let error = &event["data"]["error"];

    event["type"] == "session.tool.failed"
        && in_session(event, sid)
        && error["type"] == "permission.rejected"
        && error["message"].as_str().is_some_and(|message| {
            message.starts_with("agent-filetree: ") && message.contains(text)
        })
}

fn asked_before_shell(event: &Value, sid: &str) -> bool {
    event["type"] == "permission.asked"
        && in_session(event, sid)
        && event["data"]["action"] == "shell"
        && event["data"]["message"].as_str().is_some_and(|message| {
            message.starts_with("agent-filetree: src/secret/plan.txt")
                && message.contains("is guarded")
        })
}

/// The tool call behind the guard's shell ask in `sid`, read from the ask's `source.id`.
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

    fn denial(error_type: &str, message: &str, sid: &str) -> Value {
        json!({
            "type": "session.tool.failed",
            "data": {"sessionID": sid, "error": {"type": error_type, "message": message}},
        })
    }

    #[test]
    fn a_guard_denial_needs_the_plugins_message() {
        let message = "agent-filetree: src/secret is guarded";

        assert!(denied_by_guard(
            &denial("permission.rejected", message, "s1"),
            "s1",
            "is guarded"
        ));
        for event in [
            denial("other", message, "s1"),
            denial("permission.rejected", "src/secret is guarded", "s1"),
            denial(
                "permission.rejected",
                "agent-filetree: guard directory",
                "s1",
            ),
            denial("permission.rejected", message, "s2"),
        ] {
            assert!(!denied_by_guard(&event, "s1", "is guarded"), "{event}");
        }
    }

    fn ask(action: &str, message: &str) -> Value {
        json!({
            "type": "permission.asked",
            "data": {"sessionID": "s1", "action": action, "message": message},
        })
    }

    #[test]
    fn a_shell_ask_needs_the_guarded_path() {
        let message = "agent-filetree: src/secret/plan.txt is guarded";

        assert!(asked_before_shell(&ask("shell", message), "s1"));
        assert!(!asked_before_shell(&ask("shell", message), "s2"));
        assert!(!asked_before_shell(&ask("edit", message), "s1"));
        assert!(!asked_before_shell(
            &ask("shell", "agent-filetree: src/other.txt is guarded"),
            "s1"
        ));
        assert!(!asked_before_shell(
            &ask("shell", "agent-filetree: src/secret/plan.txt"),
            "s1"
        ));
    }

    fn guard_ask(sid: &str, call: &str) -> Value {
        json!({
            "type": "permission.asked",
            "data": {
                "id": "per_1",
                "sessionID": sid,
                "action": "shell",
                "message": "agent-filetree: src/secret/plan.txt is guarded",
                "source": {"type": "tool", "id": call},
            },
        })
    }

    #[test]
    fn asked_call_reads_the_asks_tool_call() {
        let events = [
            json!({"type": "session.tool.called", "data": {"sessionID": "s1", "id": "call_1"}}),
            guard_ask("s2", "call_other"),
            guard_ask("s1", "call_1"),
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
    fn denied_tools_lists_the_failed_tool_parts() {
        let ndjson = [
            r#"{"type":"tool_use","part":{"tool":"write","state":{"status":"error"}}}"#,
            r#"{"type":"tool_use","part":{"tool":"read","state":{"status":"completed"}}}"#,
            r#"{"type":"text","part":{"tool":"x","state":{"status":"error"}}}"#,
            r#"{"type":"tool_use","part":{"tool":"edit","state":{"status":"error"}}}"#,
        ]
        .join("\n");

        assert_eq!(denied_tools(&ndjson), "write,edit");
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

    const REQUIRED: [&str; 4] = [
        "OPENCODE_SANDBOX_URL",
        "OPENCODE_SANDBOX_DIR",
        "OPENCODE_SANDBOX_STATE_HOME",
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
