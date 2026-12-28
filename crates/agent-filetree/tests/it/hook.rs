use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, SystemTime};

use agent_filetree::claude::hook::{Env, Payload, Place, activities, handle};
use agent_filetree::claude::{SessionId, session_file, sessions_dir};
use agent_filetree::tool_paths::{Unresolved, resolve_on_disk};
use agent_filetree::tree::{RealFs, SortOrder, Tree};
use agent_filetree_core::{Activity, Badge, GitAction, Kind, Phase, RUN_CAP, Store, WriteKind};
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::support::{
    COMMIT_OUTPUT, EDIT_AND_COMMIT, Lights, badge_in, committed_feed_badge, expected_lights, lines,
    lit, on_empty_disk, past_the_time_limit, row_badge, running, tools_project,
};

const HOOKS: &str = include_str!("../../../../tests/fixtures/claude/hooks.jsonl");
/// Bash and MCP calls recorded in `/work/tools/sandbox`, whose files `tools_project` holds.
const TOOLS: &str = include_str!("../../../../tests/fixtures/claude/tools-hooks.jsonl");
const ACTIVITY: &str = include_str!("../../../../tests/fixtures/claude/activity.jsonl");
/// The hook half of `activity.jsonl`; the transcript half follows it.
const HOOK_HALF: usize = 26;

fn map(payload: Value) -> Vec<Activity> {
    map_at(payload, 1)
}

/// The Activity `payload` maps to on a disk that holds nothing.
fn map_at(payload: Value, at: u64) -> Vec<Activity> {
    on_empty_disk(records(payload, at))
}

/// The records `payload` maps to in a session that works in its `cwd`.
fn records(payload: Value, at: u64) -> Vec<Unresolved> {
    let payload: Payload = serde_json::from_value(payload).unwrap();
    let place = Place {
        home: &payload.cwd,
        started_in: &payload.cwd,
    };

    activities(&payload, &place, at)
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
            let at = line["captured_at"].as_u64().unwrap();
            map_at(line["payload"].clone(), at)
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
        &env(state.path(), SystemTime::now()),
    )
    .unwrap();
    assert!(is_empty(state.path()));
}

fn env(state_home: &Path, now: SystemTime) -> Env<'_> {
    Env {
        state_home: Some(state_home),
        project_dir: None,
        now,
    }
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
fn a_write_says_whether_it_created_its_file() {
    let input = json!({ "file_path": "new.rs", "content": "" });
    let write_kind = |response: &str| {
        let payload = post("Write", input.clone(), json!({ "type": response }));
        map(payload)[0].write_kind
    };

    assert_eq!(write_kind("create"), Some(WriteKind::Created));
    assert_eq!(write_kind("update"), None);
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

#[test]
fn a_bash_call_that_changes_files_gives_one_write_for_each() {
    let mapped = map(post(
        "Bash",
        json!({ "command": "rm old.txt && echo x > out.txt" }),
        json!({ "stdout": "", "interrupted": false }),
    ));

    let writes: Vec<_> = mapped
        .iter()
        .map(|record| (record.kind, record.write_kind, record.paths.clone()))
        .collect();
    assert_eq!(
        writes,
        [
            (
                Kind::Write,
                Some(WriteKind::Deleted),
                vec![PathBuf::from("/work/old.txt")]
            ),
            (Kind::Write, None, vec![PathBuf::from("/work/out.txt")]),
        ]
    );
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
    assert!(handled.is_err());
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

    handle(&pre_tool_use("s1"), &env(state.path(), now)).unwrap();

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

        assert!(handled.is_ok(), "{event}: {handled:?}");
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

    handle(payload.to_string().as_bytes(), &env).unwrap();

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

    handle(
        payload.to_string().as_bytes(),
        &env(state.path(), SystemTime::now()),
    )
    .unwrap();

    let written = session_lines(state.path(), "s1");
    assert_ne!(written, [] as [Value; 0]);
    for line in written {
        serde_json::from_value::<Activity>(line).unwrap();
    }
}

/// The payloads of `tools-hooks.jsonl` with when each was sent, moved to `project`.
fn recorded_tools(project: &Path) -> Vec<(u64, Value)> {
    let moved = TOOLS.replace("/work/tools/sandbox", project.to_str().unwrap());

    lines(&moved)
        .map(|line| {
            let at = line["captured_at"].as_u64().unwrap();
            (at, line["payload"].clone())
        })
        .collect()
}

/// Runs the hook on each payload in order in a session of `project`, and returns what the session
/// file holds.
fn hooked(project: &Path, payloads: &[(u64, Value)]) -> String {
    let state = tempfile::tempdir().unwrap();
    for (at, payload) in payloads {
        let env = Env {
            project_dir: Some(project),
            ..env(
                state.path(),
                SystemTime::UNIX_EPOCH + Duration::from_millis(*at),
            )
        };
        handle(payload.to_string().as_bytes(), &env).unwrap();
    }

    let session = payloads[0].1["session_id"].as_str().unwrap().to_owned();
    let id = SessionId::try_from(session).unwrap();
    fs::read_to_string(session_file(&sessions_dir(state.path()), &id)).unwrap()
}

fn activities_in(written: &str) -> Vec<Activity> {
    lines(written)
        .filter_map(|line| serde_json::from_value(line).ok())
        .collect()
}

fn run_in(cwd: &Path, mut payload: Value) -> Value {
    payload["cwd"] = json!(cwd);
    payload
}

fn failing(mut payload: Value, error: &str) -> Value {
    payload["hook_event_name"] = "PostToolUseFailure".into();
    payload["error"] = error.into();
    payload
}

/// The Activity the hook records for the payloads of one session in `project`.
fn recorded(project: &Path, payloads: impl IntoIterator<Item = Value>) -> Vec<Activity> {
    let payloads: Vec<(u64, Value)> = (1..).zip(payloads).collect();

    activities_in(&hooked(project, &payloads))
}

/// What each call of `tools-hooks.jsonl` lights, by the end of its id.
const LIGHTS: [(&str, &[Lights]); 16] = [
    ("01", &[(Kind::Read, &["src/app.rs"], &["src/app.rs"])]),
    ("02", &[(Kind::Read, &["notes.md"], &["notes.md"])]),
    (
        "03",
        &[(
            Kind::Search,
            &["src"],
            &["src", "src/app.rs", "src/feed.rs"],
        )],
    ),
    (
        "04",
        &[(
            Kind::Search,
            &[""],
            &[
                "",
                "src/app.rs",
                "src/feed.rs",
                "crates/b.rs",
                "crates/a.rs",
            ],
        )],
    ),
    (
        "05",
        &[(
            Kind::Search,
            &["src"],
            &["src", "src/feed.rs", "src/app.rs"],
        )],
    ),
    ("06", &[(Kind::Search, &["src"], &["src"])]),
    (
        "07",
        &[
            (Kind::Read, &["crates/a.rs"], &["crates/a.rs"]),
            (
                Kind::Search,
                &["crates"],
                &["crates", "crates/b.rs", "crates/a.rs"],
            ),
        ],
    ),
    ("08", &[]),
    ("09", &[(Kind::Read, &["crates/a.rs"], &["crates/a.rs"])]),
    ("10", &[(Kind::Search, &["src/app.rs"], &["src/app.rs"])]),
    ("11", &[]),
    ("12", &[(Kind::Shell, &["check.sh"], &["check.sh"])]),
    ("13", &[(Kind::Shell, &[], &["crates/a.rs", "crates/b.rs"])]),
    (
        "14",
        &[(
            Kind::Other,
            &["src/app.rs"],
            &["src/app.rs", "crates/a.rs", "needle"],
        )],
    ),
    ("15", &[(Kind::Other, &[], &["crates/a.rs", "crates/b.rs"])]),
    ("16", &[(Kind::Write, &["src/feed.rs"], &["src/feed.rs"])]),
];

#[test]
fn claude_calls_light_what_they_name() {
    let temp = tools_project();
    let project = fs::canonicalize(temp.path()).unwrap();
    let activity = activities_in(&hooked(&project, &recorded_tools(&project)));
    let of_call = |call: &str| -> Vec<Activity> {
        let id = format!("toolu_tools_{call}");
        let records = activity.iter().filter(|record| record.call_id == id);
        records.cloned().collect()
    };

    for (call, lights) in LIGHTS {
        let expected = expected_lights(lights);
        assert_eq!(lit(&project, &of_call(call)), expected, "call {call}");
    }

    let app = json!({ "file_path": "src/app.rs" });
    let feed = json!({ "file_path": "src/feed.rs" });
    let needle = json!({ "pattern": "needle", "path": "src" });
    let found = json!({ "filenames": ["app.rs", "feed.rs"] });
    for (call, file, tool, input, response, badge) in [
        (
            "01",
            "src/app.rs",
            "Read",
            app,
            json!({}),
            Some(Badge::Read),
        ),
        ("03", "src/app.rs", "Grep", needle, found, None),
        (
            "16",
            "src/feed.rs",
            "Edit",
            feed,
            json!({}),
            Some(Badge::Edited),
        ),
    ] {
        let start = run_in(&project, pre(tool, input.clone()));
        let end = run_in(&project, post(tool, input, response));
        let native = recorded(&project, [start, end]);

        assert_eq!(badge_in(&project, file, &of_call(call)), badge, "{call}");
        assert_eq!(badge_in(&project, file, &native), badge, "{tool}");
    }
}

#[test]
fn claude_rows_stop_shimmering() {
    let temp = tools_project();
    let project = fs::canonicalize(temp.path()).unwrap();
    let payloads = recorded_tools(&project);
    let last = payloads.last().unwrap().0;
    let running = |payloads: &[(u64, Value)], now: u64| {
        let activity = activities_in(&hooked(&project, payloads));
        running("tools-session", &activity, now)
    };

    let calls: Vec<_> = payloads
        .into_iter()
        .filter(|(_, payload)| payload["tool_use_id"].is_string())
        .collect();
    let ends_first: Vec<_> = calls
        .chunks(2)
        .flat_map(|call| [call[1].clone(), call[0].clone()])
        .collect();
    assert_eq!(running(&ends_first, last), [] as [PathBuf; 0]);

    let starts: Vec<_> = calls
        .into_iter()
        .filter(|(_, payload)| payload["hook_event_name"] == "PreToolUse")
        .collect();
    let cap = u64::try_from(RUN_CAP.as_millis()).unwrap();
    assert_ne!(running(&starts, last), [] as [PathBuf; 0]);
    assert_eq!(running(&starts, last + cap), [] as [PathBuf; 0]);
}

#[test]
fn a_session_file_holds_no_output_and_no_tool_input() {
    let temp = tools_project();
    let project = fs::canonicalize(temp.path()).unwrap();

    let written = hooked(&project, &recorded_tools(&project));

    assert!(written.contains("Exit code 1"), "{written}");
    for text in [
        "The feed lives in",
        "println!",
        "No such file",
        "/etc/hosts",
        "\"file\":",
        "\"query\":",
    ] {
        assert!(!written.contains(text), "{text:?} in {written}");
    }
}

#[test]
fn a_failure_records_only_the_first_line_of_its_error() {
    let temp = tools_project();
    let project = fs::canonicalize(temp.path()).unwrap();

    for (tool, input) in [
        ("Bash", json!({ "command": "cat src/app.rs gone.rs" })),
        ("mcp__probe__text_tool", json!({ "file": "src/app.rs" })),
    ] {
        let payload = failing(run_in(&project, pre(tool, input)), "it broke\nhunter2");

        let activity = recorded(&project, [payload]);

        for record in &activity {
            assert_eq!(record.error.as_deref(), Some("it broke"), "{tool}");
        }
        let paths: Vec<_> = lit(&project, &activity)
            .into_iter()
            .map(|(_, phase, paths)| (phase, paths))
            .collect();
        assert_eq!(
            paths,
            [(Phase::Failed, vec!["src/app.rs".into()])],
            "{tool}"
        );
    }
}

#[test]
fn an_ended_command_that_changes_folder_is_read_from_the_folder_it_started_in() {
    let temp = tools_project();
    let project = fs::canonicalize(temp.path()).unwrap();
    let nested = project.join("crates/nested");
    fs::create_dir(&nested).unwrap();
    let input = json!({ "command": "cd .. && cat a.rs" });
    let start = run_in(&nested, pre("Bash", input.clone()));
    let success = run_in(
        &project.join("crates"),
        post("Bash", input, json!({ "stdout": "", "interrupted": false })),
    );
    let failure = failing(success.clone(), "Exit code 1");

    let activity = recorded(&project, [start.clone(), success]);

    let badge = badge_in(&project, "crates/a.rs", &activity);
    assert_eq!(badge, Some(Badge::Read));
    let end = activity.last().unwrap();
    assert_eq!(end.location, project.join("crates"));

    let activity = recorded(&project, [start, failure]);

    let read = (Kind::Read, Phase::Failed, vec!["crates/a.rs".into()]);
    assert_eq!(lit(&project, &activity).last(), Some(&read));
}

#[test]
fn an_ended_command_reads_the_file_it_named_before_it_changed_folder() {
    let temp = tools_project();
    let project = fs::canonicalize(temp.path()).unwrap();
    fs::write(project.join("a.rs"), "").unwrap();

    for command in [
        "cat a.rs; cd crates",
        "cat a.rs; pushd crates",
        "cat a.rs; . ./enter.sh",
        "cat a.rs; $ENTER",
        "cat a.rs; (true); cd crates",
    ] {
        let input = json!({ "command": command });
        let start = run_in(&project, pre("Bash", input.clone()));
        let end = post("Bash", input, json!({ "stdout": "", "interrupted": false }));
        let end = run_in(&project.join("crates"), end);

        let activity = recorded(&project, [start, end]);

        let read = Some(Badge::Read);
        assert_eq!(badge_in(&project, "a.rs", &activity), read, "{command}");
        let other = badge_in(&project, "crates/a.rs", &activity);
        assert_eq!(other, None, "{command}");
    }
}

#[test]
fn a_file_edited_and_committed_by_one_bash_call_keeps_the_badge_of_the_last_step() {
    let temp = tools_project();
    let project = fs::canonicalize(temp.path()).unwrap();

    for (command, badge) in EDIT_AND_COMMIT {
        let input = json!({ "command": command });
        let printed = json!({ "stdout": COMMIT_OUTPUT, "interrupted": false });
        let start = run_in(&project, pre("Bash", input.clone()));
        let end = run_in(&project, post("Bash", input, printed));

        let left = committed_feed_badge(&project, recorded(&project, [start, end]));

        assert_eq!(left, Some(badge), "{command}");
    }
}

/// The rows marked deleted among those of the project and its `src`, once a Bash call ran `command`,
/// which left the project without `gone`, and ended with `response`. `src` holds `app.rs`,
/// `feed.rs` and `deep/x.rs` at the start.
fn struck_rows(command: &str, gone: &[&str], response: Value) -> Vec<String> {
    let temp = tools_project();
    let project = fs::canonicalize(temp.path()).unwrap();
    let src = project.join("src");
    fs::create_dir(src.join("deep")).unwrap();
    fs::write(src.join("deep/x.rs"), "").unwrap();
    let input = json!({ "command": command });
    let start = run_in(&project, pre("Bash", input.clone()));
    let end = run_in(&project, post("Bash", input, response));

    // One session file, with `gone` removed between the two hooks.
    let state = tempfile::tempdir().unwrap();
    for (at, payload) in [(1, start), (2, end)] {
        if at == 2 {
            for path in gone.iter().map(|path| project.join(path)) {
                if path.is_dir() {
                    fs::remove_dir_all(path).unwrap();
                } else {
                    fs::remove_file(path).unwrap();
                }
            }
        }
        let env = Env {
            project_dir: Some(&project),
            ..env(
                state.path(),
                SystemTime::UNIX_EPOCH + Duration::from_secs(at),
            )
        };
        handle(payload.to_string().as_bytes(), &env).unwrap();
    }
    let id = SessionId::try_from("s1".to_owned()).unwrap();
    let written = fs::read_to_string(session_file(&sessions_dir(state.path()), &id)).unwrap();

    let mut store = Store::default();
    for activity in activities_in(&written) {
        store.apply(&activity);
    }
    let badges = &store.family("s1").unwrap().badges;
    let deleted = badges
        .iter()
        .filter(|(_, file)| file.badge == Badge::Deleted)
        .map(|(path, _)| path.as_path());
    let root = if src.exists() { &src } else { &project };
    let mut tree = Tree::new(root, SortOrder::Name, &RealFs).unwrap();

    let mut struck: Vec<String> = tree
        .rows_with_ghosts(deleted)
        .iter()
        .filter(|row| row.is_ghost())
        .map(|row| {
            let path = tree.path(row.id);
            let path = path.strip_prefix(&project).unwrap();
            path.to_str().unwrap().to_owned()
        })
        .collect();
    struck.sort_unstable();

    struck
}

#[test]
fn a_delete_through_a_wildcard_leaves_each_files_row_marked_deleted() {
    let ended = json!({ "stdout": "", "interrupted": false });
    let interrupted = json!({ "stdout": "", "interrupted": true });
    let both = ["src/app.rs", "src/feed.rs"];

    for command in [
        "rm src/*.rs",
        "for f in src/*.rs; do rm $f; done",
        "rm src/*.rs; ls",
        "cat src/*.rs && rm src/*.rs",
        "rm src/app.rs src/f*.rs",
        "git rm -q src/*.rs",
        // It leaves `src/deep`, which `rm` takes only with `-r`.
        "for f in src/*; do rm $f; done",
    ] {
        let struck = struck_rows(command, &both, ended.clone());
        assert_eq!(struck, both, "{command}");

        let struck = struck_rows(command, &both, interrupted.clone());
        assert_eq!(struck, [""; 0], "{command}, interrupted");
    }

    // The loop's exit status is its last round's, so a file that is left disproves it.
    let one_left = struck_rows("for f in src/*.rs; do rm $f; done", &["src/app.rs"], ended);
    assert_eq!(one_left, [""; 0]);
}

#[test]
fn a_recursive_delete_through_a_wildcard_leaves_one_row_for_each_folder_it_matches() {
    let ended = json!({ "stdout": "", "interrupted": false });
    let all = ["src/app.rs", "src/deep", "src/feed.rs"];

    for (command, gone) in [
        ("rm -rf sr*", &["src"][..]),
        ("rm -r src/*", &all),
        ("for f in src/*; do rm -rf $f; done", &all),
        ("git rm -rq src/*", &all),
        ("rm -rf src/*/", &["src/deep"]),
    ] {
        assert_eq!(struck_rows(command, gone, ended.clone()), gone, "{command}");
    }

    let files = ["src/app.rs", "src/feed.rs"];
    let folder_left = struck_rows("for f in src/*; do rm -rf $f; done", &files, ended);
    assert_eq!(folder_left, [""; 0]);
}

#[test]
fn a_delete_of_plain_names_is_marked_once_its_exit_or_the_disk_proves_it() {
    let ended = json!({ "stdout": "", "interrupted": false });
    let app = &["src/app.rs"][..];
    let both = &["src/app.rs", "src/feed.rs"][..];

    for (command, gone) in [
        ("rm src/app.rs && ls", app),
        ("rm src/app.rs; ls", app),
        ("rm src/app.rs || true", app),
        ("rm src/app.rs | cat", app),
        ("f=src/app.rs; rm $f; ls", app),
        ("git rm -q src/app.rs; ls", app),
        ("for f in src/app.rs src/feed.rs; do rm $f; done", both),
        ("rm src/{app,feed}.rs; ls", both),
        ("rm src/app.rs; rm src/f*.rs; ls", both),
        ("rm -rf src; ls", &["src"]),
        // It leaves `src/deep`, which `rm` takes only with `-r`.
        ("rm src/app.rs src/deep; ls", app),
    ] {
        assert_eq!(struck_rows(command, gone, ended.clone()), gone, "{command}");
    }

    for (command, gone) in [
        // It may never have run.
        ("if test a; then rm src/app.rs; fi", app),
        ("true || rm src/app.rs", app),
        // A quoted wildcard names one file, which was never there.
        ("rm 'src/*.rs'; ls", both),
    ] {
        let struck = struck_rows(command, gone, ended.clone());
        assert_eq!(struck, [""; 0], "{command}");
    }

    let interrupted = json!({ "stdout": "", "interrupted": true });
    assert_eq!(struck_rows("rm src/app.rs; ls", app, interrupted), [""; 0]);
}

#[test]
fn past_the_time_limit_a_claude_call_lights_only_what_its_command_names() {
    let temp = tools_project();
    let project = fs::canonicalize(temp.path()).unwrap();
    let search = post(
        "Bash",
        json!({ "command": "rg needle src" }),
        json!({ "stdout": "src/app.rs:needle", "interrupted": false }),
    );
    let mcp = post(
        "mcp__probe__text_tool",
        json!({ "file": "src/app.rs" }),
        json!("see crates/a.rs"),
    );

    for (payload, in_time, late) in [
        (
            search,
            vec![(
                Kind::Search,
                Phase::Succeeded,
                vec!["src".to_owned(), "src/app.rs".to_owned()],
            )],
            vec![(Kind::Search, Phase::Succeeded, vec!["src".to_owned()])],
        ),
        (
            mcp,
            vec![(
                Kind::Other,
                Phase::Succeeded,
                vec!["src/app.rs".to_owned(), "crates/a.rs".to_owned()],
            )],
            vec![],
        ),
    ] {
        let records = records(run_in(&project, payload), 1);

        assert_eq!(lit(&project, &resolve_on_disk(records.clone())), in_time);
        assert_eq!(lit(&project, &past_the_time_limit(records)), late);
    }
}

#[test]
fn an_ended_command_that_changes_folder_lights_nothing_without_its_start() {
    let temp = tools_project();
    let project = fs::canonicalize(temp.path()).unwrap();
    let end = post(
        "Bash",
        json!({ "command": "cd crates && cat a.rs" }),
        json!({ "stdout": "", "interrupted": false }),
    );

    let activity = recorded(&project, [run_in(&project.join("crates"), end)]);

    assert_eq!(activity.len(), 1);
    assert_eq!(lit(&project, &activity), []);
}

#[test]
fn a_commit_after_a_cd_sits_in_the_folder_it_ran_in() {
    let temp = tools_project();
    let project = fs::canonicalize(temp.path()).unwrap();
    let input = json!({ "command": "cd crates && git commit -m wip" });
    let printed = json!({ "stdout": "[main abc1234] wip", "interrupted": false });
    let start = run_in(&project, pre("Bash", input.clone()));
    let end = run_in(&project.join("crates"), post("Bash", input, printed));

    let activity = recorded(&project, [start, end]);

    let commit = activity.last().unwrap();
    assert_eq!(commit.git_action, Some(GitAction::Commit));
    assert_eq!(commit.location, project.join("crates"));
}

#[test]
fn a_search_that_finds_over_200_files_lights_only_the_folder_it_searched() {
    let temp = tools_project();
    let project = fs::canonicalize(temp.path()).unwrap();
    let many = project.join("many");
    fs::create_dir(&many).unwrap();
    let names: Vec<String> = (0..201).map(|i| format!("{i}.rs")).collect();
    for name in &names {
        fs::write(many.join(name), "").unwrap();
    }
    let printed: Vec<String> = names.iter().map(|name| format!("many/{name}:x")).collect();

    for payload in [
        post(
            "Bash",
            json!({ "command": "rg x many" }),
            json!({ "stdout": printed.join("\n"), "interrupted": false }),
        ),
        post(
            "Grep",
            json!({ "pattern": "x", "path": "many" }),
            json!({ "filenames": names }),
        ),
    ] {
        let activity = recorded(&project, [run_in(&project, payload.clone())]);

        assert_eq!(
            lit(&project, &activity),
            [(Kind::Search, Phase::Succeeded, vec!["many".into()])],
            "{}",
            payload["tool_name"]
        );
    }
}

#[test]
fn tools_whose_text_names_files_they_never_touch_light_nothing() {
    let temp = tools_project();
    let project = fs::canonicalize(temp.path()).unwrap();

    for tool in [
        "Agent",
        "Task",
        "SubagentHandback",
        "TodoWrite",
        "TaskCreate",
        "TaskUpdate",
        "TaskGet",
        "TaskList",
        "SendMessage",
        "AskUserQuestion",
        "ExitPlanMode",
        "TaskOutput",
        "BashOutput",
    ] {
        let input = json!({ "prompt": "read src/app.rs" });
        let start = run_in(&project, pre(tool, input.clone()));
        let end = run_in(&project, post(tool, input, json!("src/feed.rs is fixed")));

        let activity = recorded(&project, [start, end]);

        assert_eq!(activity.len(), 2, "{tool}");
        assert_eq!(activity[0].kind, Kind::Other, "{tool}");
        assert_eq!(lit(&project, &activity), [], "{tool}");
    }
}

#[test]
fn the_hook_prints_nothing_for_an_mcp_call() {
    let temp = tools_project();
    let project = fs::canonicalize(temp.path()).unwrap();
    let mcp: Vec<Value> = recorded_tools(&project)
        .into_iter()
        .map(|(_, payload)| payload)
        .filter(|payload| {
            let tool = payload["tool_name"].as_str();
            tool.is_some_and(|tool| tool.starts_with("mcp__"))
        })
        .collect();
    assert_eq!(mcp.len(), 4);

    for payload in mcp {
        let output = Homes::new().run_hook(&[], payload.to_string().as_bytes());

        assert!(output.status.success(), "{output:?}");
        assert_eq!(output.stdout, b"");
        assert_eq!(output.stderr, b"");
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
