use agent_filetree_core::{Focus, Multiplexer, Source};
use serde_json::json;

use crate::support::{assert_round_trips, assert_spellings, cases, fixture_lines};

#[test]
fn recorded_focus_round_trips() {
    let file = "opencode/focus-state-files.jsonl";
    for (index, line) in fixture_lines(file).iter().enumerate() {
        let value = serde_json::from_str(line).expect("valid JSON");
        assert_round_trips::<Focus>(&value, &format!("{file}:{}", index + 1));
    }
}

#[test]
fn contract_examples() {
    for case in cases("contracts/focus-valid.jsonl") {
        assert_round_trips::<Focus>(&case.value, &case.case);
    }
    for case in cases("contracts/focus-invalid.jsonl") {
        assert!(
            serde_json::from_value::<Focus>(case.value).is_err(),
            "{}: parsed but should not",
            case.case
        );
    }
}

#[test]
fn unknown_fields_are_ignored() {
    let value = json!({
        "agent": "opencode",
        "pane": "%3",
        "sessionId": null,
        "rootSessionId": null,
        "directory": "/work/repo",
        "pid": 1,
        "at": 1,
        "multiplexer": "tmux",
        "future": true,
    });

    let focus: Focus = serde_json::from_value(value).expect("parses");

    assert_eq!(focus.multiplexer, Multiplexer::Tmux);
}

#[test]
fn enums_use_fixture_spellings() {
    assert_spellings(&[
        (Multiplexer::Rex, "rex"),
        (Multiplexer::Tmux, "tmux"),
        (Multiplexer::Herdr, "herdr"),
        (Multiplexer::None, "none"),
    ]);
    assert_spellings(&[
        (Source::Startup, "startup"),
        (Source::Resume, "resume"),
        (Source::Clear, "clear"),
        (Source::Compact, "compact"),
    ]);
}
