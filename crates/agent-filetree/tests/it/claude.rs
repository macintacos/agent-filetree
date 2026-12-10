use std::fs::{self, File};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use agent_filetree::claude::{Opened, SessionId, append, prune, session_file, sessions_dir};
use agent_filetree_core::{Activity, Agent, Kind, Phase, SessionLine};

const DAY: Duration = Duration::from_hours(24);

fn id(text: &str) -> SessionId {
    SessionId::try_from(text.to_owned()).unwrap()
}

fn activity(commands: Vec<String>) -> Activity {
    Activity {
        agent: Agent::ClaudeCode,
        session_id: "s".into(),
        root_session_id: "s".into(),
        parent_session_id: None,
        agent_id: None,
        agent_type: None,
        call_id: "c".into(),
        tool: "Bash".into(),
        kind: Kind::Shell,
        write_kind: None,
        git_action: None,
        commit: None,
        paths: vec![],
        location: PathBuf::from("/w"),
        commands,
        phase: Phase::Succeeded,
        reason: None,
        error: None,
        truncated: None,
        at: 1,
    }
}

fn mode(path: &std::path::Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn accepts_a_plain_session_id_and_rejects_the_rest() {
    for good in ["0f8e4c1a-7b2d-4e9f-a1c3-5d6e7f8a9b0c", "a_b-C9"] {
        assert_eq!(id(good).as_str(), good);
    }
    for bad in ["", "a/b", "..", "../x", "a.b", "a\0b"] {
        assert!(SessionId::try_from(bad.to_owned()).is_err(), "{bad:?}");
    }
}

#[test]
fn creates_the_folder_0700_and_the_file_0600() {
    let temp = tempfile::tempdir().unwrap();
    let dir = sessions_dir(temp.path());

    append(&dir, &id("s1"), &[activity(vec![]).into()]).unwrap();

    assert_eq!(mode(&dir), 0o700);
    assert_eq!(mode(&session_file(&dir, &id("s1"))), 0o600);
}

#[test]
fn reports_whether_it_created_the_file() {
    let temp = tempfile::tempdir().unwrap();
    let dir = sessions_dir(temp.path());

    assert_eq!(
        append(&dir, &id("s1"), &[activity(vec![]).into()]).unwrap(),
        Opened::Created
    );
    assert_eq!(
        append(&dir, &id("s1"), &[activity(vec![]).into()]).unwrap(),
        Opened::Existing
    );

    let text = fs::read_to_string(session_file(&dir, &id("s1"))).unwrap();
    assert_eq!(text.lines().count(), 2);
}

#[test]
fn concurrent_writers_leave_every_line_whole() {
    let temp = tempfile::tempdir().unwrap();
    let dir = sessions_dir(temp.path());
    let big = SessionLine::from(activity(vec!["x".repeat(64 * 1024)]));

    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                for _ in 0..50 {
                    append(&dir, &id("s1"), std::slice::from_ref(&big)).unwrap();
                }
            });
        }
    });

    let text = fs::read_to_string(session_file(&dir, &id("s1"))).unwrap();
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(lines.len(), 400);
    for line in lines {
        assert_eq!(serde_json::from_str::<SessionLine>(line).unwrap(), big);
    }
}

#[test]
fn prune_deletes_session_files_untouched_for_seven_days() {
    let temp = tempfile::tempdir().unwrap();
    let now = SystemTime::now();
    let aged = |name: &str, days: u32| {
        let path = temp.path().join(name);
        File::create(&path)
            .unwrap()
            .set_modified(now - DAY * days)
            .unwrap();
        path
    };
    let stale = aged("old.jsonl", 8);
    let fresh = aged("new.jsonl", 6);
    let other = aged("old.txt", 8);

    prune(temp.path(), now).unwrap();

    assert!(!stale.exists());
    assert!(fresh.exists());
    assert!(other.exists());
}
