use std::fs;
use std::path::{Path, PathBuf};

use agent_filetree::commits::resolve as resolve_commits;
use agent_filetree::opencode::Adapter;
use agent_filetree::tool_paths::{Unresolved, resolve_on_disk};
use agent_filetree_core::{
    Activity, Agent, Badge, Gap, GitAction, Kind, Phase, RUN_CAP, Store, WriteKind,
};
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::support::{
    COMMIT_OUTPUT, EDIT_AND_COMMIT, Lights, badge_in, committed_feed_badge, expected_lights, lines,
    lit, on_empty_disk, past_the_time_limit, row_badge, running, shell_call, tools_project,
};

const S1_EVENTS: &str = include_str!("../../../../tests/fixtures/opencode/s1-events.jsonl");
const S1_ACTIVITY: &str = include_str!("../../../../tests/fixtures/opencode/s1-activity.jsonl");
/// Shell and MCP calls recorded in `/work/tools/sandbox`, whose files `tools_project` holds.
pub(crate) const TOOLS: &str =
    include_str!("../../../../tests/fixtures/opencode/tools-events.jsonl");
const S4_MOVE: &str = include_str!("../../../../tests/fixtures/opencode/control/s4-move.jsonl");
const S5_EDIT: &str = include_str!("../../../../tests/fixtures/opencode/control/s5-edit.jsonl");
const S5_WRITE_SHELL: &str =
    include_str!("../../../../tests/fixtures/opencode/control/s5-write-shell.jsonl");

const PATCH_FILES: &str = r#"{"created":1796585600000,"type":"session.created","location":{"directory":"/work/control/sandbox"},"data":{"sessionID":"ses_patch","location":{"directory":"/work/control/sandbox"}}}
{"created":1796585600001,"type":"session.tool.input.started","location":{"directory":"/work/control/sandbox"},"data":{"sessionID":"ses_patch","id":"call_patch","name":"patch"}}
{"created":1796585600002,"type":"session.tool.called","location":{"directory":"/work/control/sandbox"},"data":{"sessionID":"ses_patch","id":"call_patch","input":{"patchText":"*** Begin Patch\n*** Add File: new.txt\n+x\n*** Delete File: old.txt\n*** Update File: src/a.ts\n@@\n-1\n+2\n*** Update File: src/b.ts\n*** Move to: lib/b.ts\n@@\n-1\n+2\n*** End Patch\n"}}}
{"created":1796585600003,"type":"session.tool.success","location":{"directory":"/work/control/sandbox"},"data":{"sessionID":"ses_patch","id":"call_patch","metadata":{"files":[{"file":"new.txt","status":"added"},{"file":"old.txt","status":"deleted"},{"file":"src/a.ts","status":"modified"},{"file":"lib/b.ts","status":"modified"}]}}}
"#;

const PADDED_MOVE: &str = r#"{"created":1796585600000,"type":"session.created","location":{"directory":"/work/control/sandbox"},"data":{"sessionID":"ses_patch","location":{"directory":"/work/control/sandbox"}}}
{"created":1796585600001,"type":"session.tool.input.started","location":{"directory":"/work/control/sandbox"},"data":{"sessionID":"ses_patch","id":"call_patch","name":"patch"}}
{"created":1796585600002,"type":"session.tool.called","location":{"directory":"/work/control/sandbox"},"data":{"sessionID":"ses_patch","id":"call_patch","input":{"patchText":"*** Begin Patch\n*** Update File:  src/b.ts \n*** Move to: lib/b.ts \n@@\n-1\n+2\n*** End Patch\n"}}}
{"created":1796585600003,"type":"session.tool.success","location":{"directory":"/work/control/sandbox"},"data":{"sessionID":"ses_patch","id":"call_patch","metadata":{"files":[{"file":"lib/b.ts","status":"modified"}]}}}
"#;

const PATCH_WITHOUT_FILE_NAMES: &str = r#"{"created":1796585600000,"type":"session.created","location":{"directory":"/work/control/sandbox"},"data":{"sessionID":"ses_patch","location":{"directory":"/work/control/sandbox"}}}
{"created":1796585600001,"type":"session.tool.input.started","location":{"directory":"/work/control/sandbox"},"data":{"sessionID":"ses_patch","id":"call_patch","name":"patch"}}
{"created":1796585600002,"type":"session.tool.called","location":{"directory":"/work/control/sandbox"},"data":{"sessionID":"ses_patch","id":"call_patch","input":{"patchText":"*** Begin Patch\n*** Add File: new.txt\n+x\n*** End Patch\n"}}}
{"created":1796585600003,"type":"session.tool.success","location":{"directory":"/work/control/sandbox"},"data":{"sessionID":"ses_patch","id":"call_patch","metadata":{"files":[{"status":"added"}]}}}
"#;

const AFTER_MOVE: &str = r#"{"created":1796585800000,"type":"session.tool.input.started","data":{"sessionID":"ses_db3290abeffeJeez6mkvLQ8U2t","id":"call_after_move","name":"read"}}
{"created":1796585800001,"type":"session.tool.called","data":{"sessionID":"ses_db3290abeffeJeez6mkvLQ8U2t","id":"call_after_move","input":{"path":"notes.txt"}}}
"#;

const GRANDCHILD: &str = r#"{"created":1796585900000,"type":"session.created","location":{"directory":"/work/stream/sandbox"},"data":{"sessionID":"ses_grandchild","parentID":"ses_db32970aeffekwGySXZ5XsauGl","location":{"directory":"/work/stream/sandbox"}}}
{"created":1796585900001,"type":"session.tool.input.started","location":{"directory":"/work/stream/sandbox"},"data":{"sessionID":"ses_grandchild","id":"call_grandchild","name":"todowrite"}}
{"created":1796585900002,"type":"session.tool.called","location":{"directory":"/work/stream/sandbox"},"data":{"sessionID":"ses_grandchild","id":"call_grandchild","input":{"todos":[]}}}
"#;

const UNKNOWN: &str = r#"42
{"created":1796586000000}
{"type":"future.event","created":1796586000001,"data":{"sessionID":"ses_x"}}
{"type":"session.tool.success","created":1796586000002,"data":{"sessionID":"ses_x","id":"call_never_started"}}
{"type":"session.tool.input.started","created":1796586000003,"data":{"sessionID":"ses_nowhere","id":"call_nowhere","name":"read"}}
{"type":"session.tool.called","created":1796586000004,"data":{"sessionID":"ses_nowhere","id":"call_nowhere","input":{"path":"a.txt"}}}
{"type":"session.tool.input.started","created":1796586000005,"location":{"directory":"/work/x"},"data":{"sessionID":"ses_x","id":"call_frob","name":"frobnicate"}}
{"type":"session.tool.called","created":1796586000006,"location":{"directory":"/work/x"},"data":{"sessionID":"ses_x","id":"call_frob","input":{"path":"a.txt"}}}
{"type":"session.tool.success","created":1796586000007,"location":{"directory":"/work/x"},"data":{"sessionID":"ses_x","id":"call_frob"}}
"#;

const ROOT: &str = "ses_db3297924ffeWC96RoA7FhAJf5";
const CHILD: &str = "ses_db32970aeffekwGySXZ5XsauGl";
const SANDBOX: &str = "/work/control/sandbox";

fn records(adapter: &mut Adapter, jsonl: &str) -> Vec<Unresolved> {
    lines(jsonl)
        .flat_map(|event| adapter.event(&event))
        .collect()
}

/// The Activity `jsonl` maps to on a disk that holds nothing.
fn replay(adapter: &mut Adapter, jsonl: &str) -> Vec<Activity> {
    on_empty_disk(records(adapter, jsonl))
}

fn sandbox(path: &str) -> PathBuf {
    Path::new(SANDBOX).join(path)
}

fn rejected(activity: &[Activity]) -> Vec<&Activity> {
    activity
        .iter()
        .filter(|a| matches!(a.phase, Phase::Failed | Phase::Denied))
        .collect()
}

/// The error message `call`'s `session.tool.failed` event holds in the recording.
fn recorded_error(jsonl: &str, call: &str) -> String {
    let failed = lines(jsonl)
        .find(|event| event["type"] == "session.tool.failed" && event["data"]["id"] == call)
        .unwrap();

    failed["data"]["error"]["message"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn phase_paths(activity: &[Activity], phase: Phase) -> Vec<(Vec<PathBuf>, Option<WriteKind>)> {
    activity
        .iter()
        .filter(|a| a.phase == phase)
        .map(|a| (a.paths.clone(), a.write_kind))
        .collect()
}

#[test]
fn replays_the_recording_into_its_expected_activity() {
    let actual: Vec<Value> = replay(&mut Adapter::default(), S1_EVENTS)
        .iter()
        .map(|activity| serde_json::to_value(activity).unwrap())
        .collect();

    assert_eq!(actual, lines(S1_ACTIVITY).collect::<Vec<_>>());
}

#[test]
fn splits_a_patch_into_one_write_per_file() {
    let activity = replay(&mut Adapter::default(), PATCH_FILES);

    let started: Vec<_> = activity
        .iter()
        .filter(|a| a.phase == Phase::Started)
        .collect();
    assert_eq!(started.len(), 1);
    assert_eq!(
        started[0].paths,
        ["new.txt", "old.txt", "src/a.ts", "src/b.ts", "lib/b.ts"].map(sandbox)
    );

    let succeeded: Vec<_> = activity
        .iter()
        .filter(|a| a.phase == Phase::Succeeded)
        .map(|a| (a.paths.clone(), a.write_kind))
        .collect();
    assert_eq!(
        succeeded,
        [
            (vec![sandbox("new.txt")], Some(WriteKind::Created)),
            (vec![sandbox("old.txt")], Some(WriteKind::Deleted)),
            (vec![sandbox("src/a.ts")], Some(WriteKind::Modified)),
            (
                vec![sandbox("src/b.ts"), sandbox("lib/b.ts")],
                Some(WriteKind::Moved)
            ),
        ]
    );
}

#[test]
fn patch_headers_are_read_with_surrounding_whitespace_trimmed() {
    let activity = replay(&mut Adapter::default(), PADDED_MOVE);

    assert_eq!(
        phase_paths(&activity, Phase::Started),
        [(vec![sandbox("src/b.ts"), sandbox("lib/b.ts")], None)]
    );
    assert_eq!(
        phase_paths(&activity, Phase::Succeeded),
        [(
            vec![sandbox("src/b.ts"), sandbox("lib/b.ts")],
            Some(WriteKind::Moved)
        )]
    );
}

#[test]
fn a_patch_whose_files_name_no_path_still_succeeds_with_its_started_paths() {
    let activity = replay(&mut Adapter::default(), PATCH_WITHOUT_FILE_NAMES);

    assert_eq!(
        phase_paths(&activity, Phase::Succeeded),
        [(vec![sandbox("new.txt")], None)]
    );
}

#[test]
fn a_rejected_permission_is_denied_with_its_message_and_a_declined_shell_call_fails() {
    let edit = replay(&mut Adapter::default(), S5_EDIT);
    let edit = rejected(&edit);
    assert_eq!(edit.len(), 1);
    assert_eq!(edit[0].tool, "patch");
    assert_eq!(edit[0].call_id, "call_ddf1994f65744775802f40fcabbeb3a7");
    assert_eq!(edit[0].phase, Phase::Denied);
    assert_eq!(
        edit[0].reason.as_deref(),
        Some(recorded_error(S5_EDIT, "call_ddf1994f65744775802f40fcabbeb3a7").as_str())
    );
    assert_eq!(edit[0].error, None);

    let write_shell = replay(&mut Adapter::default(), S5_WRITE_SHELL);
    let write_shell: Vec<_> = rejected(&write_shell)
        .into_iter()
        .map(|a| {
            (
                a.tool.as_str(),
                a.phase,
                a.reason.as_deref(),
                a.error.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        write_shell,
        [
            (
                "patch",
                Phase::Denied,
                Some(
                    recorded_error(S5_WRITE_SHELL, "call_217a41ce94e3467c8dc1d92846cd332f")
                        .as_str()
                ),
                None
            ),
            (
                "shell",
                Phase::Failed,
                None,
                Some("The user declined this tool call")
            ),
        ]
    );
}

#[test]
fn relative_paths_follow_a_moved_session() {
    let mut adapter = Adapter::default();

    let before = replay(&mut adapter, S5_EDIT);
    replay(&mut adapter, S4_MOVE);
    let after = replay(&mut adapter, AFTER_MOVE);

    assert_ne!(before.len(), 0);
    assert_eq!(
        before
            .iter()
            .map(|a| a.location.as_path())
            .collect::<Vec<_>>(),
        vec![Path::new(SANDBOX); before.len()]
    );
    let last = after.last().unwrap();
    assert_eq!((last.tool.as_str(), last.phase), ("read", Phase::Started));
    assert_eq!(
        last.paths,
        [PathBuf::from("/work/control/sandbox2/notes.txt")]
    );
    assert_eq!(last.location, PathBuf::from("/work/control/sandbox2"));
}

#[test]
fn subagent_calls_carry_their_root_session() {
    let mut adapter = Adapter::default();

    let s1 = replay(&mut adapter, S1_EVENTS);
    let grandchild = replay(&mut adapter, GRANDCHILD);

    let child: Vec<_> = s1.iter().filter(|a| a.session_id == CHILD).collect();
    assert_eq!(
        child
            .iter()
            .map(|a| (a.root_session_id.as_str(), a.parent_session_id.as_deref()))
            .collect::<Vec<_>>(),
        vec![(ROOT, Some(ROOT)); 8]
    );
    assert_eq!(grandchild.len(), 1);
    assert_eq!(grandchild[0].root_session_id, ROOT);
    assert_eq!(grandchild[0].parent_session_id.as_deref(), Some(CHILD));
}

#[test]
fn unknown_events_and_tools_replay_without_error() {
    let mut adapter = Adapter::default();

    let unknown = replay(&mut adapter, UNKNOWN);
    replay(&mut adapter, S5_WRITE_SHELL);

    let summary: Vec<_> = unknown
        .iter()
        .map(|a| {
            (
                a.call_id.as_str(),
                a.phase,
                a.tool.as_str(),
                a.kind,
                a.paths.len(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            ("call_frob", Phase::Started, "frobnicate", Kind::Other, 0),
            ("call_frob", Phase::Succeeded, "frobnicate", Kind::Other, 0),
        ]
    );
    assert_eq!(
        unknown
            .iter()
            .map(|a| a.location.as_path())
            .collect::<Vec<_>>(),
        [Path::new("/work/x"); 2]
    );
}

#[test]
fn a_reconnect_signals_a_gap_since_the_last_event() {
    let mut adapter = Adapter::default();

    let _ = adapter.event(&json!({"type": "session.archived", "created": 500, "data": {}}));
    assert_eq!(adapter.connected(1_000), None);
    let _ = adapter.event(&json!({"type": "session.archived", "created": 1_500, "data": {}}));
    assert_eq!(
        adapter.connected(2_000),
        Some(Gap {
            agent: Agent::Opencode,
            from: 1_500,
            to: 2_000
        })
    );
    assert_eq!(
        adapter.connected(3_000),
        Some(Gap {
            agent: Agent::Opencode,
            from: 2_000,
            to: 3_000
        })
    );
}

/// What one succeeded Activity says: kind, git action, commit, paths, write kind, location.
type Outcome<'a> = (
    Kind,
    Option<GitAction>,
    Option<&'a str>,
    Vec<PathBuf>,
    Option<WriteKind>,
    PathBuf,
);

fn succeeded_outcomes(activity: &[Activity]) -> Vec<Outcome<'_>> {
    activity
        .iter()
        .filter(|a| a.phase == Phase::Succeeded)
        .map(|a| {
            (
                a.kind,
                a.git_action,
                a.commit.as_deref(),
                a.paths.clone(),
                a.write_kind,
                a.location.clone(),
            )
        })
        .collect()
}

fn git_outcome<'a>(action: Option<GitAction>, commit: Option<&'a str>, dir: &str) -> Outcome<'a> {
    (Kind::Git, action, commit, Vec::new(), None, sandbox(dir))
}

fn write_outcome(paths: &[&str], kind: Option<WriteKind>) -> Outcome<'static> {
    (
        Kind::Write,
        None,
        None,
        paths.iter().map(|p| sandbox(p)).collect(),
        kind,
        sandbox(""),
    )
}

fn plain_shell() -> Outcome<'static> {
    (Kind::Shell, None, None, Vec::new(), None, sandbox(""))
}

#[test]
fn classifies_shell_sub_commands() {
    let table: [(&str, &str, Option<i64>, Vec<Outcome>); 9] = [
        (
            r#"cd sub && git commit -m "a && b""#,
            "[main abc1234] a && b\n 1 file changed",
            Some(0),
            vec![
                git_outcome(None, None, ""),
                git_outcome(Some(GitAction::Commit), Some("abc1234"), "sub"),
            ],
        ),
        (
            "cargo fmt && git -C docs commit -am x",
            "[main abc1234] x",
            Some(0),
            vec![
                git_outcome(None, None, ""),
                git_outcome(Some(GitAction::Commit), Some("abc1234"), "docs"),
            ],
        ),
        (
            "git add -A; git commit -qm wip",
            "(no output, exit code 0)",
            Some(0),
            vec![git_outcome(Some(GitAction::Commit), None, "")],
        ),
        (
            "git push",
            "",
            Some(0),
            vec![git_outcome(Some(GitAction::Push), None, "")],
        ),
        (
            "gh pr create --fill",
            "",
            Some(0),
            vec![git_outcome(Some(GitAction::PrCreate), None, "")],
        ),
        (
            "rm old.txt && echo x > out.txt",
            "",
            Some(0),
            vec![
                write_outcome(&["old.txt"], Some(WriteKind::Deleted)),
                write_outcome(&["out.txt"], None),
            ],
        ),
        ("rm $X", "", Some(0), vec![plain_shell()]),
        (
            "git commit -m a && git commit -m b",
            "[main abc1234] a\n[main def5678] b",
            Some(0),
            vec![
                git_outcome(Some(GitAction::Commit), Some("abc1234"), ""),
                git_outcome(Some(GitAction::Commit), Some("def5678"), ""),
            ],
        ),
        (
            "git commit -m a && git commit -m b",
            "[main abc1234] a",
            Some(0),
            vec![
                git_outcome(Some(GitAction::Commit), None, ""),
                git_outcome(Some(GitAction::Commit), None, ""),
            ],
        ),
    ];

    for (command, output, exit, expected) in table {
        let activity = shell_call(command, SANDBOX, output, exit);
        assert_eq!(succeeded_outcomes(&activity), expected, "{command}");
    }
}

#[test]
fn a_zero_exit_proves_only_the_trailing_and_chain() {
    let table: [(&str, Vec<Outcome>); 5] = [
        ("git push || echo x", vec![git_outcome(None, None, "")]),
        ("git push 2>&1 | tail -3", vec![git_outcome(None, None, "")]),
        ("git commit -m x || true", vec![git_outcome(None, None, "")]),
        // The disk, which holds no `a`, proves the delete that the exit status doesn't.
        (
            "rm a; ls",
            vec![plain_shell(), write_outcome(&[], Some(WriteKind::Deleted))],
        ),
        (
            "rm a; rm b",
            vec![
                plain_shell(),
                write_outcome(&[], Some(WriteKind::Deleted)),
                write_outcome(&["b"], Some(WriteKind::Deleted)),
            ],
        ),
    ];

    for (command, expected) in table {
        let activity = shell_call(command, SANDBOX, "", Some(0));
        assert_eq!(succeeded_outcomes(&activity), expected, "{command}");
    }
}

#[test]
fn a_shell_call_that_repeats_a_step_badges_its_file_by_the_last_one() {
    let activity = shell_call("rm a && touch a && rm a", SANDBOX, "", Some(0));

    let mut store = Store::default();
    for activity in &activity {
        store.apply(activity);
    }

    let family = store.family("ses_shell").unwrap();
    assert_eq!(family.badges[&sandbox("a")].badge, Badge::Deleted);
}

#[test]
fn a_delete_whose_exit_status_is_lost_badges_the_file_once_it_is_gone() {
    for (is_gone, badge) in [(true, Some(Badge::Deleted)), (false, None)] {
        let (_temp, project) = project();
        let records = tool_records(
            &project,
            "shell",
            &json!({ "command": "rm src/app.rs; ls" }),
            Some(("session.tool.success", printed("", &json!({ "exit": 0 })))),
        );
        let (started, ended): (Vec<_>, Vec<_>) = records
            .into_iter()
            .partition(|record| record.activity.phase == Phase::Started);

        let mut activity = resolve_on_disk(started);
        if is_gone {
            fs::remove_file(project.join("src/app.rs")).unwrap();
        }
        activity.extend(resolve_on_disk(ended));

        let mut store = Store::default();
        for activity in &activity {
            store.apply(activity);
        }
        let badges = &store.family("ses_tool").unwrap().badges;
        let app_file = badges.get(&project.join("src/app.rs"));
        assert_eq!(app_file.map(|file| file.badge), badge, "gone: {is_gone}");
    }
}

#[test]
fn a_failed_exit_keeps_only_proven_commits() {
    let table: [(&str, &str, Option<i64>, Vec<Outcome>); 5] = [
        (
            "cd $D && git commit -m x && false",
            "[main abc1234] x",
            Some(1),
            vec![git_outcome(Some(GitAction::Commit), None, "")],
        ),
        (
            "git commit -m x && git push",
            "[main abc1234] x",
            Some(1),
            vec![git_outcome(Some(GitAction::Commit), Some("abc1234"), "")],
        ),
        ("git push", "", Some(1), vec![git_outcome(None, None, "")]),
        ("git push", "", None, vec![git_outcome(None, None, "")]),
        ("rm a", "", Some(1), vec![plain_shell()]),
    ];

    for (command, output, exit, expected) in table {
        let activity = shell_call(command, SANDBOX, output, exit);
        assert_eq!(
            succeeded_outcomes(&activity),
            expected,
            "{command} {exit:?}"
        );
    }
}

#[test]
fn shell_activity_resolves_against_workdir() {
    let activity = shell_call("pwd", "/work/control/sandbox/sub", "", Some(0));

    let seen: Vec<_> = activity
        .iter()
        .map(|a| (a.phase, a.location.clone(), a.commands.clone()))
        .collect();
    assert_eq!(
        seen,
        [Phase::Started, Phase::Succeeded].map(|phase| (
            phase,
            sandbox("sub"),
            vec!["pwd".to_owned()]
        ))
    );
}

/// The Activity of [`tool_records`] in a session at [`SANDBOX`], on a disk that holds nothing.
fn tool_call(tool: &str, input: &Value, end: Option<(&str, Value)>) -> Vec<Activity> {
    on_empty_disk(tool_records(Path::new(SANDBOX), tool, input, end))
}

/// The Activity of [`tool_records`] in a session at `dir`, on the real disk.
fn tool_call_in(
    dir: &Path,
    tool: &str,
    input: &Value,
    end: Option<(&str, Value)>,
) -> Vec<Activity> {
    resolve_on_disk(tool_records(dir, tool, input, end))
}

/// Replays one `tool` call with `input` in a session at `dir`, ending with `end`'s type and data
/// when given.
fn tool_records(
    dir: &Path,
    tool: &str,
    input: &Value,
    end: Option<(&str, Value)>,
) -> Vec<Unresolved> {
    let location = json!({ "directory": dir });
    let mut events = vec![
        json!({"created": 1, "type": "session.created", "location": location,
               "data": {"sessionID": "ses_tool", "location": location}}),
        json!({"created": 2, "type": "session.tool.input.started", "location": location,
               "data": {"sessionID": "ses_tool", "id": "call_tool", "name": tool}}),
        json!({"created": 3, "type": "session.tool.called", "location": location,
               "data": {"sessionID": "ses_tool", "id": "call_tool", "input": input}}),
    ];
    if let Some((end_type, mut data)) = end {
        data["sessionID"] = json!("ses_tool");
        data["id"] = json!("call_tool");
        events.push(json!({"created": 4, "type": end_type, "location": location, "data": data}));
    }

    let mut adapter = Adapter::default();
    events
        .iter()
        .flat_map(|event| adapter.event(event))
        .collect()
}

/// Each record's phase and paths, the paths as strings so an unfolded `.` or trailing `/` shows.
fn phases_and_path_strings(activity: &[Activity]) -> Vec<(Phase, Vec<&str>)> {
    activity
        .iter()
        .map(|a| {
            (
                a.phase,
                a.paths.iter().map(|p| p.to_str().unwrap()).collect(),
            )
        })
        .collect()
}

#[test]
fn a_search_start_names_its_root() {
    let cases = [
        (
            json!({"pattern": "x", "path": "/work/control/sandbox/src"}),
            "/work/control/sandbox/src",
        ),
        (
            json!({"pattern": "x", "path": "src"}),
            "/work/control/sandbox/src",
        ),
        (
            json!({"pattern": "x", "path": "./src/"}),
            "/work/control/sandbox/src",
        ),
        (
            json!({"pattern": "x", "path": "../elsewhere"}),
            "/work/control/elsewhere",
        ),
        (json!({"pattern": "x", "path": "/elsewhere"}), "/elsewhere"),
        (json!({"pattern": "x", "path": ""}), "/work/control/sandbox"),
        (json!({"pattern": "x", "path": 42}), "/work/control/sandbox"),
        (json!({"pattern": "x"}), "/work/control/sandbox"),
    ];

    for tool in ["grep", "glob"] {
        for (input, root) in &cases {
            let activity = tool_call(tool, input, None);

            assert_eq!(
                phases_and_path_strings(&activity),
                [(Phase::Started, vec![*root])],
                "{tool} {input}"
            );
        }
    }
}

#[test]
fn a_search_success_still_names_the_found_files() {
    let grep_found = json!({"content": [{"type": "text",
        "text": "Found 1 matches\n/work/control/sandbox/src/a.rs:\n  Line 1: x"}]});
    let glob_found =
        json!({"content": [{"type": "text", "text": "/work/control/sandbox/src/a.rs"}]});

    for (tool, data) in [("grep", grep_found), ("glob", glob_found)] {
        let activity = tool_call(
            tool,
            &json!({"pattern": "x", "path": "src"}),
            Some(("session.tool.success", data)),
        );

        assert_eq!(
            phases_and_path_strings(&activity),
            [
                (Phase::Started, vec!["/work/control/sandbox/src"]),
                (Phase::Succeeded, vec!["/work/control/sandbox/src/a.rs"]),
            ],
            "{tool}"
        );
    }
}

#[test]
fn a_search_failure_names_its_root() {
    for (error_type, message, phase) in [
        ("unknown", "boom", Phase::Failed),
        ("permission.rejected", "no", Phase::Denied),
    ] {
        let activity = tool_call(
            "grep",
            &json!({"pattern": "x", "path": "src"}),
            Some((
                "session.tool.failed",
                json!({"error": {"type": error_type, "message": message}}),
            )),
        );

        assert_eq!(
            phases_and_path_strings(&activity).last(),
            Some(&(phase, vec!["/work/control/sandbox/src"])),
            "{error_type}"
        );
    }
}

#[test]
fn a_call_names_its_files_with_dots_folded() {
    let file = "/work/control/sandbox/lib.rs";
    let moved_from = "/work/control/sandbox/old.rs";
    let patch = |body: &str| json!({"patchText": format!("*** Begin Patch\n{body}\n@@\n-1\n+2\n*** End Patch\n")});
    let files = |file: &str| json!({"metadata": {"files": [{"file": file, "status": "modified"}]}});
    let found = |text: &str| json!({"content": [{"type": "text", "text": text}]});
    let move_text = "*** Update File: src/../old.rs\n*** Move to: src/../lib.rs";

    let cases = [
        (
            "read",
            json!({"path": "src/../lib.rs"}),
            json!({}),
            vec![file],
        ),
        (
            "edit",
            json!({"path": "/work/control/sandbox/src/../lib.rs"}),
            json!({}),
            vec![file],
        ),
        (
            "write",
            json!({"path": "src/../lib.rs"}),
            json!({}),
            vec![file],
        ),
        (
            "patch",
            patch("*** Update File: src/../lib.rs"),
            files("src/../lib.rs"),
            vec![file],
        ),
        (
            "patch",
            patch(move_text),
            files("lib.rs"),
            vec![moved_from, file],
        ),
        (
            "patch",
            patch("*** Update File: old.rs\n*** Move to: lib.rs"),
            files("src/../lib.rs"),
            vec![moved_from, file],
        ),
    ];
    for (tool, input, end, paths) in cases {
        let activity = tool_call(tool, &input, Some(("session.tool.success", end)));

        assert_eq!(
            phases_and_path_strings(&activity),
            [(Phase::Started, paths.clone()), (Phase::Succeeded, paths)],
            "{tool} {input}"
        );
    }

    for (tool, text) in [
        ("grep", "/work/control/sandbox/src/../lib.rs:\n  Line 1: x"),
        ("glob", "/work/control/sandbox/src/../lib.rs"),
    ] {
        let activity = tool_call(
            tool,
            &json!({"pattern": "x"}),
            Some(("session.tool.success", found(text))),
        );

        assert_eq!(
            phases_and_path_strings(&activity).last(),
            Some(&(Phase::Succeeded, vec![file])),
            "{tool}"
        );
    }
}

#[test]
fn an_edit_through_a_dotted_path_badges_its_row() {
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    fs::write(root.join("lib.rs"), "").unwrap();

    let activity = tool_call_in(
        &root,
        "edit",
        &json!({"path": "src/../lib.rs"}),
        Some(("session.tool.success", json!({}))),
    );

    assert_eq!(row_badge(&root, "lib.rs", &activity), Some(Badge::Edited));
}

/// A `tools_project` and its canonical path.
fn project() -> (TempDir, PathBuf) {
    let temp = tools_project();
    let project = fs::canonicalize(temp.path()).unwrap();
    (temp, project)
}

/// The Activity the recording gives in `project`, on the real disk.
pub(crate) fn recorded_tools(project: &Path) -> Vec<Activity> {
    let moved = TOOLS.replace("/work/tools/sandbox", project.to_str().unwrap());
    resolve_on_disk(records(&mut Adapter::default(), &moved))
}

/// The data of a `session.tool.success` that printed `output`, with `metadata`.
fn printed(output: &str, metadata: &Value) -> Value {
    json!({ "content": [{ "type": "text", "text": output }], "metadata": metadata })
}

fn shell_in(project: &Path, command: &str, output: &str, exit: i64) -> Vec<Activity> {
    tool_call_in(
        project,
        "shell",
        &json!({ "command": command }),
        Some((
            "session.tool.success",
            printed(output, &json!({ "exit": exit })),
        )),
    )
}

fn light(kind: Kind, phase: Phase, paths: &[&str]) -> (Kind, Phase, Vec<String>) {
    let paths = paths.iter().map(ToString::to_string).collect();
    (kind, phase, paths)
}

/// Each call of `tools-events.jsonl` in order, by a part of its input, and what it lights.
const LIGHTS: [(&str, &[Lights]); 17] = [
    (
        "sed -n 1,20p src/app.rs",
        &[(Kind::Read, &["src/app.rs"], &["src/app.rs"])],
    ),
    (
        "cat notes.md",
        &[(Kind::Read, &["notes.md"], &["notes.md"])],
    ),
    (
        "grep -rn needle src/",
        &[(
            Kind::Search,
            &["src"],
            &["src", "src/feed.rs", "src/app.rs"],
        )],
    ),
    (
        "rg needle",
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
        "find src -name",
        &[(
            Kind::Search,
            &["src"],
            &["src", "src/feed.rs", "src/app.rs"],
        )],
    ),
    ("ls src", &[(Kind::Search, &["src"], &["src"])]),
    (
        "cd crates && sed -n 1,20p a.rs; rg needle",
        &[
            (Kind::Read, &["crates/a.rs"], &["crates/a.rs"]),
            (
                Kind::Search,
                &["crates"],
                &["crates", "crates/b.rs", "crates/a.rs"],
            ),
        ],
    ),
    (
        "cat crates/a.rs | grep needle",
        &[(Kind::Read, &["crates/a.rs"], &["crates/a.rs"])],
    ),
    (
        "grep nomatch src/app.rs",
        &[(Kind::Search, &["src/app.rs"], &["src/app.rs"])],
    ),
    ("cat missing.rs", &[]),
    (
        "sh check.sh",
        &[(Kind::Shell, &["check.sh"], &["check.sh"])],
    ),
    (
        "codegraph explore needle",
        &[(Kind::Shell, &[], &["crates/a.rs", "crates/b.rs"])],
    ),
    (
        "tools.probe.text_tool",
        &[(
            Kind::Other,
            &["src/app.rs"],
            &["src/app.rs", "crates/a.rs", "needle"],
        )],
    ),
    (
        "tools.codegraph.codegraph_explore",
        &[(Kind::Other, &[], &["crates/a.rs", "crates/b.rs"])],
    ),
    (
        r#"{"file":"src/app.rs"}"#,
        &[(
            Kind::Other,
            &["src/app.rs"],
            &["src/app.rs", "crates/a.rs", "needle"],
        )],
    ),
    (
        r#"{"query":"needle"}"#,
        &[(Kind::Other, &[], &["crates/a.rs", "crates/b.rs"])],
    ),
    (
        "sed -i.bak s/needle/thread/ src/feed.rs",
        &[(Kind::Write, &["src/feed.rs"], &["src/feed.rs"])],
    ),
];

#[test]
fn opencode_calls_light_what_they_name() {
    let (_temp, project) = project();
    let activity = recorded_tools(&project);
    let calls: Vec<Value> = lines(TOOLS)
        .filter(|event| event["type"] == "session.tool.called")
        .map(|event| event["data"].clone())
        .collect();
    assert_eq!(calls.len(), LIGHTS.len());
    let of_call = |named: &str| -> Vec<Activity> {
        let at = LIGHTS.iter().position(|(input, _)| *input == named);
        let call = &calls[at.unwrap()];
        let input = call["input"]["command"]
            .as_str()
            .or(call["input"]["code"].as_str())
            .map_or_else(|| call["input"].to_string(), str::to_owned);
        assert!(input.contains(named), "{input}");
        let records = activity
            .iter()
            .filter(|record| record.call_id == call["id"]);
        records.cloned().collect()
    };

    for (call, lights) in LIGHTS {
        let expected = expected_lights(lights);
        assert_eq!(lit(&project, &of_call(call)), expected, "{call}");
    }

    let missing = of_call("cat missing.rs");
    let phases: Vec<_> = missing
        .iter()
        .map(|record| (record.phase, record.error.as_deref()))
        .collect();
    assert_eq!(
        phases,
        [(Phase::Started, None), (Phase::Failed, Some("Exit code 1"))]
    );

    let found = project.join("src/app.rs");
    let found = printed(&format!("{}:\n  Line 2: x", found.display()), &json!({}));
    let modified =
        json!({ "metadata": { "files": [{ "file": "src/feed.rs", "status": "modified" }] } });
    for (call, file, tool, input, end, badge) in [
        (
            "sed -n 1,20p src/app.rs",
            "src/app.rs",
            "read",
            json!({ "path": "src/app.rs" }),
            json!({}),
            Some(Badge::Read),
        ),
        (
            "grep -rn needle src/",
            "src/app.rs",
            "grep",
            json!({ "pattern": "needle", "path": "src" }),
            found,
            None,
        ),
        (
            "sed -i.bak s/needle/thread/ src/feed.rs",
            "src/feed.rs",
            "edit",
            json!({ "path": "src/feed.rs" }),
            modified,
            Some(Badge::Edited),
        ),
    ] {
        let native = tool_call_in(&project, tool, &input, Some(("session.tool.success", end)));

        assert_eq!(badge_in(&project, file, &of_call(call)), badge, "{call}");
        assert_eq!(badge_in(&project, file, &native), badge, "{tool}");
    }
}

#[test]
fn opencode_rows_stop_shimmering() {
    let (_temp, project) = project();
    let activity = recorded_tools(&project);
    let last = activity.last().unwrap().at;

    let ends_first: Vec<&Activity> = activity
        .chunk_by(|a, b| a.call_id == b.call_id)
        .flat_map(|call| {
            let (starts, ends): (Vec<_>, Vec<_>) =
                call.iter().partition(|a| a.phase == Phase::Started);
            ends.into_iter().chain(starts)
        })
        .collect();
    let running = |activity: Vec<&Activity>, now| running("ses_tools", activity, now);
    assert_eq!(running(ends_first, last), [] as [PathBuf; 0]);

    let starts: Vec<&Activity> = activity
        .iter()
        .filter(|a| a.phase == Phase::Started)
        .collect();
    let cap = u64::try_from(RUN_CAP.as_millis()).unwrap();
    assert_ne!(running(starts.clone(), last), [] as [PathBuf; 0]);
    assert_eq!(running(starts, last + cap), [] as [PathBuf; 0]);
}

#[test]
fn a_shell_call_fails_when_it_reads_a_file_and_exits_with_an_error() {
    let (_temp, project) = project();
    let read = |phase| light(Kind::Read, phase, &["crates/a.rs"]);
    let cases = [
        (
            "cat crates/a.rs && false",
            1,
            "Exit code 1",
            vec![read(Phase::Started), read(Phase::Failed)],
        ),
        (
            "grep nomatch crates/a.rs",
            2,
            "Exit code 2",
            vec![
                light(Kind::Search, Phase::Started, &["crates/a.rs"]),
                light(Kind::Search, Phase::Failed, &["crates/a.rs"]),
            ],
        ),
    ];

    for (command, exit, error, lights) in cases {
        let activity = shell_in(&project, command, "src/app.rs", exit);

        assert_ended(&activity, Phase::Failed, Some(error), command);
        assert_eq!(lit(&project, &activity), lights, "{command}");
    }
}

/// Asserts that every end record of `activity`, `command`'s, ends as `phase` with `error`.
#[track_caller]
fn assert_ended(activity: &[Activity], phase: Phase, error: Option<&str>, command: &str) {
    let ends: Vec<_> = activity
        .iter()
        .filter(|a| a.phase != Phase::Started)
        .map(|a| (a.phase, a.error.as_deref()))
        .collect();

    assert!(!ends.is_empty(), "{command}");
    assert_eq!(ends, vec![(phase, error); ends.len()], "{command}");
}

#[test]
fn a_shell_call_that_names_no_file_succeeds_whatever_its_exit_status() {
    let (_temp, project) = project();

    for (command, exit) in [
        ("cargo test", 101),
        ("set -o pipefail; cargo test | tail -40", 101),
        ("set -o pipefail; cargo test | tail -n 40", 101),
        ("set -o pipefail; cargo test | sed -n 1,20p", 101),
        ("set -o pipefail; cargo test | cat -", 101),
        ("curl -s localhost | jq .foo", 5),
    ] {
        let activity = shell_in(&project, command, "src/app.rs", exit);

        assert_ended(&activity, Phase::Succeeded, None, command);
        assert_eq!(lit(&project, &activity), [], "{command}");
    }
}

#[test]
fn a_file_edited_and_committed_by_one_shell_call_keeps_the_badge_of_the_last_step() {
    let (_temp, project) = project();

    for (command, badge) in EDIT_AND_COMMIT {
        let activity = shell_in(&project, command, COMMIT_OUTPUT, 0);

        let left = committed_feed_badge(&project, activity);

        assert_eq!(left, Some(badge), "{command}");
    }
}

#[test]
fn a_failed_call_that_committed_elsewhere_ends_where_it_ran() {
    let (_temp, project) = project();

    let activity = shell_in(
        &project,
        "cd crates && git commit -m wip; cat missing.rs",
        "[main abc1234] wip",
        1,
    );

    let ends: Vec<_> = activity
        .iter()
        .filter(|a| a.phase != Phase::Started)
        .collect();
    assert_eq!(ends[0].location, project);
    assert_eq!(ends.last().unwrap().phase, Phase::Failed);
    let commit = ends.iter().find(|a| a.git_action.is_some()).unwrap();
    assert_eq!(commit.location, project.join("crates"));
}

#[test]
fn past_the_time_limit_an_opencode_call_lights_only_what_its_command_names() {
    let (_temp, project) = project();

    for (tool, input, output, in_time, late) in [
        (
            "shell",
            json!({ "command": "rg needle src" }),
            "src/app.rs:needle",
            light(Kind::Search, Phase::Succeeded, &["src", "src/app.rs"]),
            Some(light(Kind::Search, Phase::Succeeded, &["src"])),
        ),
        (
            "probe_text_tool",
            json!({ "file": "src/app.rs" }),
            "see crates/a.rs",
            light(
                Kind::Other,
                Phase::Succeeded,
                &["src/app.rs", "crates/a.rs"],
            ),
            None,
        ),
    ] {
        let end = printed(output, &json!({ "exit": 0 }));
        let mut records = tool_records(&project, tool, &input, Some(("session.tool.success", end)));
        records.retain(|record| record.activity.phase == Phase::Succeeded);

        let on_time = resolve_on_disk(records.clone());
        assert_eq!(lit(&project, &on_time), [in_time], "{tool}");
        let past = past_the_time_limit(records);
        assert_eq!(lit(&project, &past), Vec::from_iter(late), "{tool}");
    }
}

#[test]
fn a_shell_call_without_an_exit_status_succeeds() {
    let (_temp, project) = project();

    let activity = tool_call_in(
        &project,
        "shell",
        &json!({ "command": "cat crates/a.rs" }),
        Some(("session.tool.success", printed("", &json!({})))),
    );

    assert_eq!(
        badge_in(&project, "crates/a.rs", &activity),
        Some(Badge::Read)
    );
}

#[test]
fn a_commit_printed_before_a_failing_read_keeps_its_badge() {
    let (_temp, project) = project();
    let mut activity = shell_in(
        &project,
        "git commit -m wip && cat missing.rs",
        "[main abc1234] wip\ncat: missing.rs: No such file or directory",
        1,
    );

    let app = project.join("src/app.rs");
    let gap = resolve_commits(&mut activity, |_, sha| {
        assert_eq!(sha, "abc1234");
        Ok(vec![app.clone()])
    });

    assert_eq!(gap, None);
    let ends: Vec<_> = activity
        .iter()
        .filter(|a| a.phase != Phase::Started)
        .map(|a| (a.phase, a.git_action, a.paths.clone()))
        .collect();
    assert_eq!(
        ends,
        [
            (Phase::Succeeded, Some(GitAction::Commit), vec![app]),
            (Phase::Failed, None, vec![]),
        ]
    );
    assert_eq!(
        badge_in(&project, "src/app.rs", &activity),
        Some(Badge::Committed)
    );
}

#[test]
fn a_relative_workdir_is_read_against_the_sessions_directory() {
    let (_temp, project) = project();

    let activity = tool_call_in(
        &project,
        "shell",
        &json!({ "command": "cat a.rs", "workdir": "./crates" }),
        Some(("session.tool.success", printed("", &json!({ "exit": 0 })))),
    );

    assert_eq!(
        lit(&project, &activity),
        [Phase::Started, Phase::Succeeded].map(|phase| light(Kind::Read, phase, &["crates/a.rs"]))
    );
    for record in activity {
        assert_eq!(record.location, project.join("crates"));
    }
}

#[test]
fn a_denied_read_ends_its_light_and_leaves_no_badge() {
    let (_temp, project) = project();
    let rejected = json!({ "error": { "type": "permission.rejected", "message": "no" } });

    for (tool, input, kind) in [
        ("shell", json!({ "command": "cat crates/a.rs" }), Kind::Read),
        ("probe_text", json!({ "file": "crates/a.rs" }), Kind::Other),
    ] {
        let end = Some(("session.tool.failed", rejected.clone()));
        let activity = tool_call_in(&project, tool, &input, end);

        assert_eq!(
            lit(&project, &activity),
            [Phase::Started, Phase::Denied].map(|phase| light(kind, phase, &["crates/a.rs"])),
            "{tool}"
        );
        assert_eq!(badge_in(&project, "crates/a.rs", &activity), None, "{tool}");
        let mut store = Store::default();
        for record in &activity {
            store.apply(record);
        }
        let touches = &store.family("ses_tool").unwrap().touches;
        let mut touches = touches.values().flatten();
        assert!(touches.all(|touch| !touch.is_running(4)), "{tool}");
    }
}

#[test]
fn an_execute_call_lights_what_the_calls_its_code_made_were_given() {
    let (_temp, project) = project();
    let calls = json!([{ "tool": "probe.text_tool", "input": { "file": "src/app.rs" } }]);

    let activity = tool_call_in(
        &project,
        "execute",
        &json!({ "code": "return await tools.probe.text_tool(args)" }),
        Some((
            "session.tool.success",
            printed("", &json!({ "toolCalls": calls })),
        )),
    );

    assert_eq!(
        lit(&project, &activity),
        [light(Kind::Other, Phase::Succeeded, &["src/app.rs"])]
    );
}

#[test]
fn an_unknown_tool_that_reports_an_error_fails_with_what_its_input_names() {
    let (_temp, project) = project();

    let activity = tool_call_in(
        &project,
        "probe_text",
        &json!({ "file": "src/app.rs" }),
        Some((
            "session.tool.success",
            printed("src/feed.rs:1: broke", &json!({ "error": true })),
        )),
    );

    assert_eq!(
        lit(&project, &activity),
        [Phase::Started, Phase::Failed].map(|phase| light(Kind::Other, phase, &["src/app.rs"]))
    );
}

#[test]
fn a_search_that_finds_over_200_files_lights_only_the_folder_it_searched() {
    let (_temp, project) = project();
    let many = project.join("many");
    fs::create_dir(&many).unwrap();
    let files: Vec<PathBuf> = (0..201).map(|i| many.join(format!("{i}.rs"))).collect();
    for file in &files {
        fs::write(file, "").unwrap();
    }
    let listing = |suffix: &str| {
        let lines = files
            .iter()
            .map(|file| format!("{}{suffix}", file.display()));
        lines.collect::<Vec<_>>().join("\n")
    };
    let search = json!({ "pattern": "x", "path": "many" });

    for (tool, input, output) in [
        ("shell", json!({ "command": "rg x many" }), listing(":x")),
        ("grep", search.clone(), listing(":")),
        ("glob", search, listing("")),
    ] {
        let end = printed(&output, &json!({ "exit": 0 }));
        let activity = tool_call_in(&project, tool, &input, Some(("session.tool.success", end)));

        assert_eq!(
            lit(&project, &activity),
            [Phase::Started, Phase::Succeeded].map(|phase| light(Kind::Search, phase, &["many"])),
            "{tool}"
        );
    }
}

#[test]
fn a_shell_call_run_elsewhere_finds_files_only_in_the_sessions_project() {
    let (_temp, project) = project();
    let (_other, elsewhere) = self::project();
    let output = format!(
        "{}\n{}\nsrc/feed.rs",
        project.join("src/app.rs").display(),
        elsewhere.join("crates/a.rs").display()
    );

    let activity = tool_call_in(
        &project,
        "shell",
        &json!({ "command": "codegraph explore needle", "workdir": elsewhere }),
        Some((
            "session.tool.success",
            printed(&output, &json!({ "exit": 0 })),
        )),
    );

    assert_eq!(
        lit(&project, &activity),
        [light(
            Kind::Shell,
            Phase::Succeeded,
            &["src/app.rs", "src/feed.rs"]
        )]
    );
}

#[test]
fn a_subagent_or_a_todo_list_lights_nothing() {
    let (_temp, project) = project();

    for tool in ["subagent", "todowrite"] {
        let activity = tool_call_in(
            &project,
            tool,
            &json!({ "prompt": "read src/app.rs" }),
            Some((
                "session.tool.success",
                printed("src/feed.rs is fixed", &json!({})),
            )),
        );

        assert_eq!(activity.len(), 2, "{tool}");
        assert_eq!(lit(&project, &activity), [], "{tool}");
    }
}
