use std::path::Path;

use agent_filetree_core::{Activity, Agent, GitAction, Kind, Phase, WriteKind};
use serde_json::json;

use crate::support::{assert_round_trips, assert_spellings, fixture_lines};

#[test]
fn recorded_activity_round_trips() {
    for file in ["opencode/adapter-activity.jsonl", "claude/activity.jsonl"] {
        for (index, line) in fixture_lines(file).iter().enumerate() {
            let value = serde_json::from_str(line).expect("valid JSON");
            assert_round_trips::<Activity>(&value, &format!("{file}:{}", index + 1));
        }
    }
}

#[test]
fn every_field_round_trips() {
    let value = json!({
        "agent": "opencode",
        "sessionId": "ses_child",
        "rootSessionId": "ses_root",
        "parentSessionId": "ses_root",
        "agentId": "agent_1",
        "agentType": "explore",
        "callId": "call_1",
        "tool": "bash",
        "kind": "git",
        "writeKind": "moved",
        "gitAction": "commit",
        "commit": "abc1234",
        "paths": ["/work/repo/a.txt", "/work/repo/b.txt"],
        "location": "/work/repo",
        "commands": ["git commit -m wip"],
        "phase": "denied",
        "reason": "Permission denied: bash",
        "error": "exit code 1",
        "truncated": true,
        "at": 1_796_585_746_746_u64,
    });

    assert_round_trips::<Activity>(&value, "every field");
}

#[test]
fn a_shell_call_rescans_its_location_once_it_ran() {
    let ran = Some(Path::new("/work/repo/sub"));
    let cases = [
        (vec!["touch a"], Phase::Succeeded, ran),
        (vec!["touch a"], Phase::Failed, ran),
        (vec!["touch a"], Phase::Started, None),
        (vec!["touch a"], Phase::Denied, None),
        (vec![], Phase::Succeeded, None),
        (vec![], Phase::Failed, None),
        (vec![], Phase::Started, None),
        (vec![], Phase::Denied, None),
    ];

    for (commands, phase, expected) in cases {
        let activity: Activity = serde_json::from_value(json!({
            "agent": "opencode",
            "sessionId": "s1",
            "rootSessionId": "s1",
            "callId": "c1",
            "tool": "bash",
            "kind": "shell",
            "paths": [],
            "location": "/work/repo/sub",
            "commands": commands,
            "phase": phase,
            "at": 1,
        }))
        .expect("parses");

        assert_eq!(activity.rescan_dir(), expected, "{commands:?} {phase:?}");
    }
}

#[test]
fn unknown_fields_are_ignored() {
    let value = json!({
        "agent": "claude-code",
        "sessionId": "s1",
        "rootSessionId": "s1",
        "callId": "c1",
        "tool": "Read",
        "kind": "read",
        "paths": [],
        "location": "/work/repo",
        "phase": "started",
        "at": 1,
        "cwd": "/work/repo",
        "future": 1,
    });

    let activity: Activity = serde_json::from_value(value).expect("parses");

    assert_eq!(activity.agent, Agent::ClaudeCode);
}

#[test]
fn enums_use_fixture_spellings() {
    assert_spellings(&[
        (Agent::Opencode, "opencode"),
        (Agent::ClaudeCode, "claude-code"),
    ]);
    assert_spellings(&[
        (Kind::Read, "read"),
        (Kind::Write, "write"),
        (Kind::Search, "search"),
        (Kind::Shell, "shell"),
        (Kind::Git, "git"),
        (Kind::Other, "other"),
    ]);
    assert_spellings(&[
        (WriteKind::Created, "created"),
        (WriteKind::Modified, "modified"),
        (WriteKind::Deleted, "deleted"),
        (WriteKind::Moved, "moved"),
    ]);
    assert_spellings(&[
        (GitAction::Commit, "commit"),
        (GitAction::Push, "push"),
        (GitAction::Switch, "switch"),
        (GitAction::Checkout, "checkout"),
        (GitAction::PrCreate, "pr create"),
        (GitAction::PrMerge, "pr merge"),
    ]);
    assert_spellings(&[
        (Phase::Started, "started"),
        (Phase::Succeeded, "succeeded"),
        (Phase::Failed, "failed"),
        (Phase::Denied, "denied"),
    ]);
}
