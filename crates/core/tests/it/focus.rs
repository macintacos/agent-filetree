use std::path::{Path, PathBuf};

use agent_filetree_core::{Focus, Multiplexer, Source, channel_paths};
use serde::Deserialize;
use serde_json::json;

use crate::support::{assert_round_trips, assert_spellings, cases, fixture_lines};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChannelVector {
    dir: String,
    pane: String,
    socket: Option<PathBuf>,
    state_file: Option<PathBuf>,
}

#[test]
fn pane_channel_vectors() {
    for line in fixture_lines("contracts/pane-channels.jsonl") {
        let vector: ChannelVector = serde_json::from_str(&line).expect("parses");

        let paths = channel_paths(Path::new(&vector.dir), &vector.pane);

        let got = paths.map(|paths| (paths.socket, paths.state_file));
        let want = vector.socket.zip(vector.state_file);
        assert_eq!(got, want, "dir {} pane {}", vector.dir, vector.pane);
    }
}

#[test]
fn check_accepts_every_valid_example() {
    for case in cases("contracts/focus-valid.jsonl") {
        let focus: Focus = serde_json::from_value(case.value).expect("parses");
        assert_eq!(focus.check(), Ok(()), "{}", case.case);
    }
    for line in fixture_lines("opencode/focus-state-files.jsonl") {
        let focus: Focus = serde_json::from_str(&line).expect("parses");
        assert_eq!(focus.check(), Ok(()), "{line}");
    }
}

type Break = (&'static str, fn(&mut Focus));

#[test]
fn check_rejects_contract_breaks() {
    let valid: Focus = serde_json::from_value(json!({
        "agent": "opencode",
        "pane": "%3",
        "sessionId": "ses_child",
        "rootSessionId": "ses_root",
        "directory": "/work/repo",
        "pid": 1,
        "at": 1,
        "multiplexer": "tmux",
    }))
    .expect("parses");
    let breaks: [Break; 5] = [
        ("root without a session", |f| f.session_id = None),
        ("session without a root", |f| f.root_session_id = None),
        ("relative directory", |f| f.directory = "work/repo".into()),
        ("pid 0", |f| f.pid = 0),
        ("pid past i32::MAX", |f| f.pid = 2_147_483_648),
    ];

    for (name, change) in breaks {
        let mut focus = valid.clone();
        change(&mut focus);
        assert!(focus.check().is_err(), "{name}: accepted");
    }
}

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
