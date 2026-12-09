use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant, SystemTime};

use agent_filetree::claude::hook::{Payload, activities, handle};
use agent_filetree::claude::{SessionId, session_file, sessions_dir};
use agent_filetree_core::{Activity, GitAction, Phase};
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::support::lines;

const HOOKS: &str = include_str!("../../../../tests/fixtures/claude/hooks.jsonl");
const ACTIVITY: &str = include_str!("../../../../tests/fixtures/claude/activity.jsonl");
/// The hook half of `activity.jsonl`; the transcript half follows it.
const HOOK_HALF: usize = 26;

fn map(payload: Value) -> Vec<Activity> {
    activities(&serde_json::from_value(payload).unwrap(), 1)
}

fn paths(activities: &[Activity]) -> Vec<PathBuf> {
    activities
        .iter()
        .flat_map(|activity| activity.paths.clone())
        .collect()
}

fn post(tool: &str, input: Value, response: Value) -> Value {
    let mut payload = json!({
        "hook_event_name": "PostToolUse",
        "session_id": "s1",
        "cwd": "/work",
        "tool_name": tool,
        "tool_use_id": "t1",
    });
    payload["tool_input"] = input;
    payload["tool_response"] = response;

    payload
}

fn pre_tool_use(session_id: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "hook_event_name": "PreToolUse",
        "session_id": session_id,
        "cwd": "/work",
        "tool_name": "Read",
        "tool_use_id": "t1",
        "tool_input": { "file_path": "a.rs" },
    }))
    .unwrap()
}

fn is_empty(dir: &Path) -> bool {
    fs::read_dir(dir).unwrap().next().is_none()
}

#[test]
fn maps_the_recorded_hooks_into_their_expected_activity() {
    let mapped: Vec<Value> = lines(HOOKS)
        .flat_map(|line| {
            let payload: Payload = serde_json::from_value(line["payload"].clone()).unwrap();
            activities(&payload, line["captured_at"].as_u64().unwrap())
        })
        .map(|activity| serde_json::to_value(activity).unwrap())
        .collect();

    let expected: Vec<Value> = lines(ACTIVITY).take(HOOK_HALF).collect();
    assert_eq!(mapped, expected);
}

#[test]
fn ignores_events_no_module_handles() {
    let payload = json!({ "hook_event_name": "SessionStart", "session_id": "s1", "cwd": "/work" });
    assert_eq!(map(payload.clone()), []);

    let state = tempfile::tempdir().unwrap();
    handle(
        &serde_json::to_vec(&payload).unwrap(),
        Some(state.path()),
        SystemTime::now(),
    )
    .unwrap();
    assert!(is_empty(state.path()));
}

#[test]
fn reads_a_notebook_path() {
    let mapped = map(json!({
        "hook_event_name": "PreToolUse",
        "session_id": "s1",
        "cwd": "/work",
        "tool_name": "NotebookEdit",
        "tool_use_id": "t1",
        "tool_input": { "notebook_path": "nb.ipynb" },
    }));

    assert_eq!(paths(&mapped), [PathBuf::from("/work/nb.ipynb")]);
}

#[test]
fn reads_search_results_relative_to_the_search_path() {
    let glob = map(post(
        "Glob",
        json!({ "pattern": "*.rs", "path": "src" }),
        json!({ "filenames": ["a.rs"] }),
    ));
    assert_eq!(paths(&glob), [PathBuf::from("/work/src/a.rs")]);

    let grep = map(post(
        "Grep",
        json!({ "pattern": "x" }),
        json!({ "filenames": ["a.rs", "b.rs"] }),
    ));
    assert_eq!(
        paths(&grep),
        [PathBuf::from("/work/a.rs"), PathBuf::from("/work/b.rs")]
    );

    let content = map(post(
        "Grep",
        json!({ "pattern": "x" }),
        json!({ "filenames": [], "content": "a.rs:3:x\na.rs:9:y\nb.rs-4-context\nsrc/c.rs:12:z" }),
    ));
    assert_eq!(
        paths(&content),
        [PathBuf::from("/work/a.rs"), PathBuf::from("/work/src/c.rs")]
    );
}

#[test]
fn maps_a_bash_commit_to_its_printed_sha() {
    let mapped = map(post(
        "Bash",
        json!({ "command": "git commit -m wip" }),
        json!({ "stdout": "[main abc1234] wip\n 1 file changed", "interrupted": false }),
    ));

    assert_eq!(mapped.len(), 1);
    assert_eq!(mapped[0].git_action, Some(GitAction::Commit));
    assert_eq!(mapped[0].commit.as_deref(), Some("abc1234"));
}

fn assert_only_the_plain_succeeded_activity(mapped: &[Activity]) {
    assert_eq!(mapped.len(), 1, "{mapped:?}");
    assert_eq!(mapped[0].phase, Phase::Succeeded);
    assert_eq!(mapped[0].git_action, None);
    assert!(mapped[0].paths.is_empty(), "{mapped:?}");
}

#[test]
fn a_backgrounded_bash_call_proves_no_effect() {
    let mapped = map(post(
        "Bash",
        json!({ "command": "mkdir out && git commit -m x", "run_in_background": true }),
        json!({ "stdout": "", "backgroundTaskId": "b1", "interrupted": false }),
    ));

    assert_only_the_plain_succeeded_activity(&mapped);
}

#[test]
fn a_bash_exit_claude_code_reinterprets_proves_no_effect() {
    let mapped = map(post(
        "Bash",
        json!({ "command": "mkdir out && grep -q x f" }),
        json!({ "stdout": "", "interrupted": false, "returnCodeInterpretation": "No matches found" }),
    ));

    assert_only_the_plain_succeeded_activity(&mapped);
}

#[test]
fn handle_writes_nothing_for_a_session_id_that_is_not_plain() {
    let state = tempfile::tempdir().unwrap();

    assert!(
        handle(
            &pre_tool_use("../escape"),
            Some(state.path()),
            SystemTime::now()
        )
        .is_err()
    );
    assert!(is_empty(state.path()));
}

#[test]
fn handle_appends_the_activity_and_prunes_on_create() {
    let state = tempfile::tempdir().unwrap();
    let dir = sessions_dir(state.path());
    fs::create_dir_all(&dir).unwrap();
    let now = SystemTime::now();
    let old_file = dir.join("old.jsonl");
    File::create(&old_file)
        .unwrap()
        .set_modified(now - Duration::from_hours(8 * 24))
        .unwrap();

    handle(&pre_tool_use("s1"), Some(state.path()), now).unwrap();

    let id = SessionId::try_from("s1".to_owned()).unwrap();
    let written = fs::read_to_string(session_file(&dir, &id)).unwrap();
    assert_eq!(written.lines().count(), 1);
    assert!(!old_file.exists());
}

/// The `HOME`, `XDG_STATE_HOME` and `XDG_CONFIG_HOME` a spawned hook sees.
struct Homes {
    home: TempDir,
    state: TempDir,
    config: TempDir,
}

impl Homes {
    fn new() -> Self {
        Self {
            home: tempfile::tempdir().unwrap(),
            state: tempfile::tempdir().unwrap(),
            config: tempfile::tempdir().unwrap(),
        }
    }

    fn run_hook(&self, args: &[&str], stdin: &[u8]) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_agent-filetree"))
            .arg("hook")
            .args(args)
            .env("HOME", self.home.path())
            .env("XDG_STATE_HOME", self.state.path())
            .env("XDG_CONFIG_HOME", self.config.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(stdin).unwrap();

        child.wait_with_output().unwrap()
    }
}

/// The fixture's first `PreToolUse` payload.
fn first_pre_tool_use() -> Value {
    lines(HOOKS)
        .map(|line| line["payload"].clone())
        .find(|payload| payload["hook_event_name"] == "PreToolUse")
        .unwrap()
}

#[test]
fn the_hook_skips_startup_work_and_prints_nothing() {
    let homes = Homes::new();
    let config = agent_filetree::config::path(Some(homes.config.path().into()), None).unwrap();
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(&config, "not = [valid toml").unwrap();
    let payload = first_pre_tool_use();

    let output = homes.run_hook(&[], &serde_json::to_vec(&payload).unwrap());

    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"");
    assert_eq!(output.stderr, b"");
    assert_one_started_activity(&homes, &payload);
}

fn assert_one_started_activity(homes: &Homes, payload: &Value) {
    let id = SessionId::try_from(payload["session_id"].as_str().unwrap().to_owned()).unwrap();
    let written = fs::read_to_string(session_file(&sessions_dir(homes.state.path()), &id)).unwrap();
    let written: Vec<Activity> = written
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(written.len(), 1);
    assert_eq!(written[0].phase, Phase::Started);
}

#[test]
fn the_hook_exits_0_on_an_unexpected_argument() {
    let homes = Homes::new();
    let payload = first_pre_tool_use();

    let output = homes.run_hook(&["--event", "pre"], &serde_json::to_vec(&payload).unwrap());

    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"");
    assert_one_started_activity(&homes, &payload);
}

#[test]
fn the_hook_exits_0_on_a_bad_payload() {
    let output = Homes::new().run_hook(&[], b"not json");

    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"");
    assert_ne!(output.stderr, b"");
}

#[test]
fn handling_a_pre_tool_use_payload_takes_under_100_ms() {
    let homes = Homes::new();
    let payload = serde_json::to_vec(&first_pre_tool_use()).unwrap();

    // Best of three, so a cold first exec doesn't flake it.
    let fastest = (0..3)
        .map(|_| {
            let start = Instant::now();
            assert!(homes.run_hook(&[], &payload).status.success());
            start.elapsed()
        })
        .min()
        .unwrap();

    assert!(fastest < Duration::from_millis(100), "{fastest:?}");
}
