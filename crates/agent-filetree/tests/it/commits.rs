use std::cell::Cell;
use std::io;
use std::path::{Path, PathBuf};

use agent_filetree::commits::{git_commit_files, resolve};
use agent_filetree::opencode::Adapter;
use agent_filetree_core::{Activity, Agent, Gap, Kind, Phase, WriteKind};
use serde_json::json;

use crate::support::{fixture_repo, git};

const AT: u64 = 7;

type Lookup = fn() -> io::Result<Vec<PathBuf>>;

fn activity(phase: Phase, kind: Kind, git_action: Option<&str>, commit: Option<&str>) -> Activity {
    Activity {
        agent: Agent::Opencode,
        session_id: "ses".into(),
        root_session_id: "ses".into(),
        parent_session_id: None,
        agent_id: None,
        agent_type: None,
        call_id: "call".into(),
        tool: "shell".into(),
        kind,
        write_kind: None,
        git_action: git_action.map(Into::into),
        commit: commit.map(Into::into),
        paths: Vec::new(),
        location: PathBuf::from("/repo/sub"),
        commands: vec!["git commit".into()],
        phase,
        reason: None,
        error: None,
        truncated: None,
        at: AT,
    }
}

fn commit(sha: Option<&str>) -> Activity {
    activity(Phase::Succeeded, Kind::Git, Some("commit"), sha)
}

#[test]
fn fills_a_commit_or_signals_a_gap() {
    let gap = Some(Gap {
        agent: Agent::Opencode,
        from: AT,
        to: AT,
    });
    let files = || Ok(vec![PathBuf::from("/repo/a.txt")]);
    let error = || Err(io::Error::other("git failed"));
    let mut write = activity(Phase::Succeeded, Kind::Write, None, None);
    write.paths = vec![PathBuf::from("/repo/w.txt")];
    write.write_kind = Some(WriteKind::Created);
    let untouched = [
        activity(Phase::Succeeded, Kind::Git, Some("push"), None),
        write,
        activity(Phase::Started, Kind::Shell, None, None),
    ];

    let table: [(Activity, Lookup, Vec<PathBuf>, Option<Gap>); 4] = [
        (
            commit(Some("abc1234")),
            files,
            vec![PathBuf::from("/repo/a.txt")],
            None,
        ),
        (commit(None), files, Vec::new(), gap),
        (commit(Some("abc1234")), error, Vec::new(), gap),
        (commit(Some("abc1234")), || Ok(Vec::new()), Vec::new(), gap),
    ];
    for (input, lookup, paths, expected_gap) in table {
        let (out, got_gap) = resolve(vec![input.clone()], |dir: &Path, sha: &str| {
            assert_eq!((dir, sha), (Path::new("/repo/sub"), "abc1234"));
            lookup()
        });
        assert_eq!(out, vec![Activity { paths, ..input }]);
        assert_eq!(got_gap, expected_gap);
    }

    let called = Cell::new(false);
    let (out, got_gap) = resolve(untouched.to_vec(), |_: &Path, _: &str| {
        called.set(true);
        files()
    });
    assert_eq!(out, untouched.to_vec());
    assert_eq!(got_gap, None);
    assert!(!called.get());
}

/// Replays one `shell` call run in `dir` that prints `output` and exits 0.
fn shell_call(command: &str, dir: &str, output: &str) -> Vec<Activity> {
    let location = json!({ "directory": dir });
    let events = [
        json!({"created": 1, "type": "session.created", "location": location,
               "data": {"sessionID": "ses_c", "location": location}}),
        json!({"created": 2, "type": "session.tool.input.started", "location": location,
               "data": {"sessionID": "ses_c", "id": "call_c", "name": "shell"}}),
        json!({"created": 3, "type": "session.tool.called", "location": location,
               "data": {"sessionID": "ses_c", "id": "call_c",
                        "input": {"command": command, "workdir": dir}}}),
        json!({"created": 4, "type": "session.tool.success", "location": location,
               "data": {"sessionID": "ses_c", "id": "call_c",
                        "content": [{"type": "text", "text": output}],
                        "metadata": {"status": "completed", "truncated": false, "exit": 0}}}),
    ];

    let mut adapter = Adapter::default();
    events
        .iter()
        .flat_map(|event| adapter.event(event))
        .collect()
}

#[test]
fn a_successful_commit_lists_its_files() {
    let repo = fixture_repo();
    let dir = repo.path();
    let sha = String::from_utf8(git(dir, &["rev-parse", "--short", "HEAD~1"]).stdout).unwrap();
    let output = format!("[main (root-commit) {}] base", sha.trim());

    let activity = shell_call(
        "cd src && git commit -m base",
        dir.to_str().unwrap(),
        &output,
    );
    let (activity, gap) = resolve(activity, git_commit_files);

    let commit = activity
        .iter()
        .find(|a| a.git_action.as_deref() == Some("commit") && a.phase == Phase::Succeeded)
        .unwrap();
    let mut paths = commit.paths.clone();
    paths.sort();
    let mut expected: Vec<PathBuf> = [
        ".gitignore",
        "README.md",
        "binary.bin",
        "conflict.txt",
        "image.png",
        "large.txt",
        "link-broken",
        "link-good",
        "old-name.txt",
        "src/main.rs",
    ]
    .iter()
    .map(|f| dir.join(f))
    .collect();
    expected.sort();
    assert_eq!(paths, expected);
    assert_eq!(gap, None);
}

#[test]
fn an_unknown_sha_is_an_error() {
    let repo = fixture_repo();

    assert!(git_commit_files(repo.path(), "deadbeef").is_err());
}
