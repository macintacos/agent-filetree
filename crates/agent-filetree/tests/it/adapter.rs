use std::fs;
use std::path::{Path, PathBuf};

use agent_filetree::opencode::Adapter;
use agent_filetree::tree::{RealFs, SortOrder, Tree};
use agent_filetree_core::{Activity, Agent, Badge, Gap, GitAction, Kind, Phase, Store, WriteKind};
use serde_json::{Value, json};

use crate::support::{lines, shell_call};

const S1_EVENTS: &str = include_str!("../../../../tests/fixtures/opencode/s1-events.jsonl");
const S1_ACTIVITY: &str = include_str!("../../../../tests/fixtures/opencode/s1-activity.jsonl");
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

fn replay(adapter: &mut Adapter, jsonl: &str) -> Vec<Activity> {
    lines(jsonl)
        .flat_map(|event| adapter.event(&event))
        .collect()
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
            "rm old.txt && mv -T a.txt docs/a.txt && echo x > out.txt",
            "",
            Some(0),
            vec![
                write_outcome(&["old.txt"], Some(WriteKind::Deleted)),
                write_outcome(&["a.txt", "docs/a.txt"], Some(WriteKind::Moved)),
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
        ("rm a; ls", vec![plain_shell()]),
        (
            "rm a; rm b",
            vec![write_outcome(&["b"], Some(WriteKind::Deleted))],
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

/// [`tool_call_in`] a session at [`SANDBOX`].
fn tool_call(tool: &str, input: &Value, end: Option<(&str, Value)>) -> Vec<Activity> {
    tool_call_in(Path::new(SANDBOX), tool, input, end)
}

/// Replays one `tool` call with `input` in a session at `dir`, ending with `end`'s type and data
/// when given.
fn tool_call_in(
    dir: &Path,
    tool: &str,
    input: &Value,
    end: Option<(&str, Value)>,
) -> Vec<Activity> {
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

/// The badge `activity` leaves on `file`'s row in a tree of `root`, looked up as the tree view
/// looks it up.
pub(crate) fn row_badge(root: &Path, file: &str, activity: &[Activity]) -> Option<Badge> {
    let mut store = Store::default();
    for activity in activity {
        store.apply(activity);
    }
    let tree = Tree::new(root, SortOrder::Name, &RealFs).unwrap();
    let row = tree.path(tree.find(Path::new(file)).unwrap());

    let family = store.family(&activity[0].root_session_id)?;
    family.badges.get(&row).map(|file| file.badge)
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
