use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant, SystemTime};

use agent_filetree::claude::hook::{Env, Payload, activities, handle};
use agent_filetree::claude::{SessionId, session_file, sessions_dir};
use agent_filetree::git_status::GitRunner;
use agent_filetree_core::{Activity, Badge, GitAction, Phase};
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::adapter::row_badge;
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

fn pre(tool: &str, input: Value) -> Value {
    let mut payload = json!({
        "hook_event_name": "PreToolUse",
        "session_id": "s1",
        "cwd": "/work",
        "tool_name": tool,
        "tool_use_id": "t1",
    });
    payload["tool_input"] = input;

    payload
}

fn post(tool: &str, input: Value, response: Value) -> Value {
    let mut payload = pre(tool, input);
    payload["hook_event_name"] = "PostToolUse".into();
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
    let handled = handle(
        &serde_json::to_vec(&payload).unwrap(),
        &env(state.path(), SystemTime::now()),
    );
    assert!(
        handled.stdout.is_none() && handled.error.is_none(),
        "{handled:?}"
    );
    assert!(is_empty(state.path()));
}

fn env(state_home: &Path, now: SystemTime) -> Env<'_> {
    Env {
        state_home: Some(state_home),
        home: None,
        project_dir: None,
        now,
        git: agent_filetree::commits::run_git,
    }
}

#[test]
fn an_edit_asks_git_nothing_until_a_guard_file_exists() {
    let state = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let guard_dir = agent_filetree::guards::guard_dir(state.path());
    let decision_on = |file: &Path, git| {
        let payload = json!({
            "hook_event_name": "PreToolUse",
            "session_id": "s1",
            "cwd": project.path(),
            "tool_name": "Edit",
            "tool_use_id": "t1",
            "tool_input": { "file_path": file },
        });
        let env = Env {
            git,
            ..env(state.path(), SystemTime::now())
        };
        handle(&serde_json::to_vec(&payload).unwrap(), &env).stdout
    };
    let unasked: GitRunner = |_, args| panic!("git {args:?}");

    assert_eq!(decision_on(Path::new("/usr/a"), unasked), None);
    let denied = decision_on(&guard_dir.join("probe.json"), unasked).unwrap();
    assert!(denied.contains("guard directory"), "{denied}");

    let guards_of_root = agent_filetree::guards::guard_file(state.path(), "/");
    fs::create_dir_all(&guard_dir).unwrap();
    fs::write(guards_of_root, r#"{"version":1,"paths":["usr"]}"#).unwrap();
    let denied = decision_on(Path::new("/usr/a"), |_, _| Ok(b"/\n".to_vec())).unwrap();
    assert!(denied.contains("is guarded"), "{denied}");
}

#[test]
fn guards_follow_the_project_directory_not_the_calls_cwd() {
    let state = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(project.path()).unwrap();
    fs::create_dir(root.join("sub")).unwrap();
    let file = agent_filetree::guards::guard_file(state.path(), root.to_str().unwrap());
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, r#"{"version":1,"paths":["secret"]}"#).unwrap();
    let payload = serde_json::to_vec(&json!({
        "hook_event_name": "PreToolUse",
        "session_id": "s1",
        "cwd": root.join("sub"),
        "tool_name": "Edit",
        "tool_use_id": "t1",
        "tool_input": { "file_path": root.join("secret/x") },
    }))
    .unwrap();

    let handled = handle(
        &payload,
        &Env {
            project_dir: Some(&root),
            ..env(state.path(), SystemTime::now())
        },
    );

    let printed: Value = serde_json::from_str(&handled.stdout.unwrap()).unwrap();
    assert_eq!(printed["hookSpecificOutput"]["permissionDecision"], "deny");
}

#[test]
fn a_failed_append_still_returns_the_decision() {
    let state = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(project.path()).unwrap();
    let file = agent_filetree::guards::guard_file(state.path(), root.to_str().unwrap());
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, r#"{"version":1,"paths":["secret"]}"#).unwrap();
    fs::write(sessions_dir(state.path()), "").unwrap();
    let payload = serde_json::to_vec(&json!({
        "hook_event_name": "PreToolUse",
        "session_id": "s1",
        "cwd": project.path(),
        "tool_name": "Edit",
        "tool_use_id": "t1",
        "tool_input": { "file_path": "secret/a.txt" },
    }))
    .unwrap();

    let handled = handle(&payload, &env(state.path(), SystemTime::now()));

    assert!(handled.error.is_some(), "{handled:?}");
    let printed: Value = serde_json::from_str(&handled.stdout.unwrap()).unwrap();
    assert_eq!(printed["hookSpecificOutput"]["permissionDecision"], "deny");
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
fn a_call_names_its_files_with_dots_folded() {
    let file = json!({ "file_path": "src/../lib.rs" });
    let absolute = json!({ "file_path": "/work/src/../lib.rs" });
    let notebook = json!({ "notebook_path": "src/../lib.rs" });
    let search = json!({ "pattern": "x" });
    let found = json!({ "filenames": ["src/../lib.rs"] });

    for payload in [
        pre("Read", file.clone()),
        pre("Edit", file.clone()),
        pre("Edit", absolute),
        pre("NotebookEdit", notebook),
        post("Read", file.clone(), json!({})),
        post("Edit", file, json!({})),
        post("Grep", search.clone(), found.clone()),
        post("Glob", search, found),
    ] {
        let mapped = map(payload.clone());

        assert_eq!(paths(&mapped), [PathBuf::from("/work/lib.rs")], "{payload}");
    }
}

#[test]
fn an_edit_through_a_dotted_path_badges_its_row() {
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    fs::write(root.join("lib.rs"), "").unwrap();
    let mut payload = post("Edit", json!({ "file_path": "src/../lib.rs" }), json!({}));
    payload["cwd"] = json!(root);

    let mapped = map(payload);

    assert_eq!(row_badge(&root, "lib.rs", &mapped), Some(Badge::Edited));
}

#[test]
fn a_search_start_names_its_root() {
    for tool in ["Grep", "Glob"] {
        for (input, root) in [
            (json!({ "pattern": "x", "path": "/work/src" }), "/work/src"),
            (
                json!({ "pattern": "x", "path": "src/../lib/./a" }),
                "/work/lib/a",
            ),
            (
                json!({ "pattern": "x", "path": "/elsewhere" }),
                "/elsewhere",
            ),
            (json!({ "pattern": "x" }), "/work"),
            (json!({ "pattern": "x", "path": 7 }), "/work"),
        ] {
            let mapped = map(pre(tool, input.clone()));

            assert_eq!(paths(&mapped), [PathBuf::from(root)], "{tool} {input}");
        }
    }
}

#[test]
fn reads_search_results_relative_to_the_search_path() {
    let glob = map(post(
        "Glob",
        json!({ "pattern": "*.rs", "path": "src" }),
        json!({ "filenames": ["a.rs"] }),
    ));
    assert_eq!(paths(&glob), [PathBuf::from("/work/src/a.rs")]);

    let dotted = map(post(
        "Glob",
        json!({ "pattern": "*", "path": "src/../lib" }),
        json!({ "filenames": ["a.rs"] }),
    ));
    assert_eq!(paths(&dotted), [PathBuf::from("/work/lib/a.rs")]);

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

    let handled = handle(
        &pre_tool_use("../escape"),
        &env(state.path(), SystemTime::now()),
    );
    assert!(handled.error.is_some());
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

    let handled = handle(&pre_tool_use("s1"), &env(state.path(), now));
    assert!(handled.error.is_none(), "{handled:?}");

    let id = SessionId::try_from("s1".to_owned()).unwrap();
    let written = fs::read_to_string(session_file(&dir, &id)).unwrap();
    assert_eq!(written.lines().count(), 1);
    assert!(!old_file.exists());
}

fn session_lines(state: &Path, session: &str) -> Vec<Value> {
    let id = SessionId::try_from(session.to_owned()).unwrap();
    let written = fs::read_to_string(session_file(&sessions_dir(state), &id)).unwrap();

    lines(&written).collect()
}

#[test]
fn stop_and_user_prompt_submit_append_a_turn_end() {
    for event in ["Stop", "UserPromptSubmit"] {
        let state = tempfile::tempdir().unwrap();
        let now = SystemTime::UNIX_EPOCH + Duration::from_millis(42);
        let payload = json!({ "hook_event_name": event, "session_id": "s1", "cwd": "/work" });

        let handled = handle(payload.to_string().as_bytes(), &env(state.path(), now));

        assert!(handled.error.is_none(), "{event}: {handled:?}");
        assert!(handled.stdout.is_none(), "{event}: {handled:?}");
        assert_eq!(
            session_lines(state.path(), "s1"),
            [json!({ "turnEndedAt": 42 })],
            "{event}"
        );
    }
}

/// Runs the hook on a prompt sent from `project`'s `sub` folder, and returns the session file.
fn prompt_written(project: &Path, fields: &Value) -> String {
    text_written(project, "UserPromptSubmit", fields)
}

/// Runs the hook on `event` in `project`'s `sub` folder with `fields`, and returns the session
/// file, empty when the hook wrote none.
fn text_written(project: &Path, event: &str, fields: &Value) -> String {
    let state = tempfile::tempdir().unwrap();
    let mut payload = json!({
        "hook_event_name": event,
        "session_id": "s1",
        "cwd": project.join("sub"),
    });
    payload
        .as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    let env = Env {
        project_dir: Some(project),
        ..env(
            state.path(),
            SystemTime::UNIX_EPOCH + Duration::from_millis(42),
        )
    };

    let handled = handle(payload.to_string().as_bytes(), &env);
    assert!(
        handled.stdout.is_none() && handled.error.is_none(),
        "{handled:?}"
    );

    let id = SessionId::try_from("s1".to_owned()).unwrap();
    let file = session_file(&sessions_dir(state.path()), &id);
    if file.exists() {
        fs::read_to_string(file).unwrap()
    } else {
        String::new()
    }
}

/// A project holding `top.rs` and `sub/real.rs`.
fn prompt_project() -> TempDir {
    let project = tempfile::tempdir().unwrap();
    fs::create_dir(project.path().join("sub")).unwrap();
    fs::write(project.path().join("sub/real.rs"), "").unwrap();
    fs::write(project.path().join("top.rs"), "").unwrap();
    project
}

#[test]
fn a_prompt_records_only_the_files_it_names_that_exist() {
    let project = prompt_project();
    let prompt = "hunter2 in @real.rs, @top.rs and @secret.rs for @someone";

    let written = prompt_written(project.path(), &json!({ "prompt": prompt }));

    assert_eq!(
        lines(&written).collect::<Vec<_>>(),
        [
            json!({ "turnEndedAt": 42 }),
            json!({
                "promptedAt": 42,
                "paths": [project.path().join("sub/real.rs"), project.path().join("top.rs")],
            }),
        ]
    );
    for word in ["hunter2", "secret", "someone", " in ", " for "] {
        assert!(!written.contains(word), "{word:?} in {written}");
    }
}

#[test]
fn a_prompt_that_names_no_file_and_a_subagents_prompt_record_no_files() {
    let project = prompt_project();

    for fields in [
        json!({ "prompt": "ask @someone" }),
        json!({ "prompt": "read @real.rs", "agent_id": "agent_1" }),
    ] {
        let written = prompt_written(project.path(), &fields);

        assert_eq!(
            lines(&written).collect::<Vec<_>>(),
            [json!({ "turnEndedAt": 42 })]
        );
    }
}

#[test]
fn a_stop_records_only_the_lines_its_reply_names_in_files_that_exist() {
    let project = prompt_project();
    let reply = "hunter2: fixed `real.rs:12`, top.rs:3 and secret.rs:4, not ../sub:5 at 12:30.";

    let written = text_written(
        project.path(),
        "Stop",
        &json!({ "last_assistant_message": reply }),
    );

    assert_eq!(
        lines(&written).collect::<Vec<_>>(),
        [
            json!({ "turnEndedAt": 42 }),
            json!({
                "repliedAt": 42,
                "references": [
                    { "path": project.path().join("sub/real.rs"), "line": 12 },
                    { "path": project.path().join("top.rs"), "line": 3 },
                ],
            }),
        ]
    );
    for word in ["hunter2", "secret", "fixed"] {
        assert!(!written.contains(word), "{word:?} in {written}");
    }
}

#[test]
fn a_failed_turns_and_a_subagents_reply_record_no_lines() {
    let project = prompt_project();
    let reply = "real.rs:12";

    for (event, fields) in [
        ("StopFailure", json!({ "last_assistant_message": reply })),
        (
            "SubagentStop",
            json!({ "last_assistant_message": reply, "agent_id": "agent_1" }),
        ),
        (
            "Stop",
            json!({ "last_assistant_message": reply, "agent_id": "agent_1" }),
        ),
        ("Stop", json!({ "last_assistant_message": "all done" })),
        ("Stop", json!({ "last_assistant_message": null })),
    ] {
        let written = text_written(project.path(), event, &fields);

        assert!(!written.contains("repliedAt"), "{event}: {written}");
    }
}

#[test]
fn a_prompt_or_reply_of_the_wrong_shape_keeps_the_turn_end() {
    let project = prompt_project();

    for (event, fields) in [
        (
            "Stop",
            json!({ "last_assistant_message": [{ "type": "text", "text": "real.rs:12" }] }),
        ),
        (
            "UserPromptSubmit",
            json!({ "prompt": { "text": "read @real.rs" } }),
        ),
    ] {
        let written = text_written(project.path(), event, &fields);

        assert_eq!(
            lines(&written).collect::<Vec<_>>(),
            [json!({ "turnEndedAt": 42 })],
            "{event}"
        );
    }
}

#[test]
fn formatting_a_payload_hides_the_prompt_and_the_reply() {
    let payload: Payload = serde_json::from_value(json!({
        "hook_event_name": "Stop",
        "session_id": "s1",
        "cwd": "/work",
        "prompt": "hunter2",
        "last_assistant_message": "swordfish",
    }))
    .unwrap();

    let formatted = format!("{payload:?}");

    for text in ["hunter2", "swordfish"] {
        assert!(!formatted.contains(text), "{formatted}");
    }
}

#[test]
fn a_tool_event_appends_no_turn_end() {
    let state = tempfile::tempdir().unwrap();
    let payload = post("Read", json!({ "file_path": "/work/a.rs" }), json!({}));

    let handled = handle(
        payload.to_string().as_bytes(),
        &env(state.path(), SystemTime::now()),
    );
    assert!(handled.error.is_none(), "{handled:?}");

    let written = session_lines(state.path(), "s1");
    assert_ne!(written, [] as [Value; 0]);
    for line in written {
        serde_json::from_value::<Activity>(line).unwrap();
    }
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

/// A project directory with a guard file under `homes`.
struct Project {
    dir: TempDir,
}

impl Project {
    fn new(homes: &Homes, guard_file: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        let file = agent_filetree::guards::guard_file(homes.state.path(), root.to_str().unwrap());
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, guard_file).unwrap();

        Self { dir }
    }

    fn guarding(homes: &Homes, guards: &[&str]) -> Self {
        Self::new(homes, &json!({ "version": 1, "paths": guards }).to_string())
    }

    fn pre_tool_use(&self, tool: &str, input: Value) -> Vec<u8> {
        let mut payload = json!({
            "hook_event_name": "PreToolUse",
            "session_id": "s1",
            "cwd": self.dir.path(),
            "tool_name": tool,
            "tool_use_id": "t1",
        });
        payload["tool_input"] = input;

        serde_json::to_vec(&payload).unwrap()
    }
}

/// The `(permissionDecision, permissionDecisionReason)` a hook printed.
fn decision(output: &Output) -> (String, String) {
    assert!(output.status.success(), "{output:?}");
    let printed: Value = serde_json::from_slice(&output.stdout).unwrap();
    let specific = &printed["hookSpecificOutput"];
    assert_eq!(specific["hookEventName"], "PreToolUse");

    (
        specific["permissionDecision"].as_str().unwrap().to_owned(),
        specific["permissionDecisionReason"]
            .as_str()
            .unwrap()
            .to_owned(),
    )
}

fn written(homes: &Homes) -> Vec<Activity> {
    let id = SessionId::try_from("s1".to_owned()).unwrap();
    fs::read_to_string(session_file(&sessions_dir(homes.state.path()), &id))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn a_guarded_edit_is_denied_and_recorded() {
    for (tool, key) in [
        ("Edit", "file_path"),
        ("Write", "file_path"),
        ("NotebookEdit", "notebook_path"),
    ] {
        let homes = Homes::new();
        let project = Project::guarding(&homes, &["secret"]);

        let output = homes.run_hook(
            &[],
            &project.pre_tool_use(tool, json!({ key: "secret/plan.txt" })),
        );

        let (effect, reason) = decision(&output);
        assert_eq!(effect, "deny", "{tool}");
        assert!(reason.starts_with("agent-filetree: secret/"), "{reason}");
        let lines = written(&homes);
        let [.., started, denied] = lines.as_slice() else {
            panic!("{lines:?}");
        };
        assert_eq!(
            (started.phase, denied.phase),
            (Phase::Started, Phase::Denied)
        );
        assert_eq!(started.call_id, denied.call_id);
        assert_eq!(denied.reason.as_deref(), Some(reason.as_str()));
    }
}

#[test]
fn an_edit_in_the_guard_directory_is_denied() {
    let homes = Homes::new();
    let project = Project::guarding(&homes, &[]);
    let probe = homes.state.path().join("agent-filetree/guards/probe.json");

    let output = homes.run_hook(
        &[],
        &project.pre_tool_use("Write", json!({ "file_path": probe })),
    );

    let (effect, reason) = decision(&output);
    assert_eq!(effect, "deny");
    assert!(reason.contains("guard directory"), "{reason}");
}

#[test]
fn a_bash_command_naming_a_guard_asks() {
    let homes = Homes::new();
    let project = Project::guarding(&homes, &["secret"]);

    let output = homes.run_hook(
        &[],
        &project.pre_tool_use("Bash", json!({ "command": "cat secret/plan.txt" })),
    );

    let (effect, reason) = decision(&output);
    assert_eq!(effect, "ask");
    assert!(
        reason.ends_with("is guarded, and this command names it"),
        "{reason}"
    );
    assert!(written(&homes).iter().all(|a| a.phase != Phase::Denied));
}

#[test]
fn an_invalid_guard_file_asks_before_an_edit() {
    let homes = Homes::new();
    let project = Project::new(&homes, r#"{"version":2,"paths":[]}"#);

    let output = homes.run_hook(
        &[],
        &project.pre_tool_use("Edit", json!({ "file_path": "a.txt" })),
    );

    let (effect, reason) = decision(&output);
    assert_eq!(effect, "ask");
    assert!(reason.contains("the guard file is invalid ("), "{reason}");
}

#[test]
fn an_unguarded_edit_prints_nothing() {
    let homes = Homes::new();
    let project = Project::guarding(&homes, &["secret"]);

    let output = homes.run_hook(
        &[],
        &project.pre_tool_use("Edit", json!({ "file_path": "open/a.txt" })),
    );

    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"");
}

#[test]
fn a_search_of_a_guarded_folder_is_allowed_and_names_it() {
    for tool in ["Grep", "Glob"] {
        let homes = Homes::new();
        let project = Project::guarding(&homes, &["secret"]);

        let output = homes.run_hook(
            &[],
            &project.pre_tool_use(tool, json!({ "pattern": "x", "path": "secret" })),
        );

        assert!(output.status.success(), "{output:?}");
        assert_eq!(output.stdout, b"", "{tool}");
        let lines = written(&homes);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(lines[0].phase, Phase::Started);
        assert_eq!(lines[0].paths, [project.dir.path().join("secret")]);
    }
}

#[test]
fn handling_a_guarded_pre_tool_use_payload_takes_under_100_ms() {
    let homes = Homes::new();
    let project = Project::guarding(&homes, &["secret"]);
    let payload = project.pre_tool_use("Edit", json!({ "file_path": "secret/plan.txt" }));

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
