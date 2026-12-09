use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::{env, fs};

use agent_filetree::claude::context::{ContextFile, write_context};
use agent_filetree::claude::{self, SessionId};
use agent_filetree::opencode::{ContextDone, ContextError, ContextJob, context_entry};
use tokio::sync::{mpsc, watch};

use crate::support::lines;

const PID: u32 = 4242;

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn put(session: &str, text: &str) -> ContextJob {
    ContextJob::Put {
        session: session.into(),
        text: text.into(),
        files: 2,
    }
}

fn attached(session: &str) -> ContextDone {
    ContextDone::Attached {
        session: session.into(),
        files: 2,
    }
}

fn cleared(session: &str) -> ContextDone {
    ContextDone::Cleared {
        session: session.into(),
    }
}

fn setup() -> (tempfile::TempDir, PathBuf, ContextFile) {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("claude");
    let file = ContextFile::new(dir.clone(), PID);
    (temp, dir, file)
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn a_put_writes_the_pid_and_text_privately() {
    let (_temp, dir, mut file) = setup();

    assert_eq!(file.apply(put("s", "one")), [attached("s")]);

    let path = dir.join("s.context");
    assert_eq!(fs::read_to_string(&path).unwrap(), format!("{PID}\none"));
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(&dir), 0o700);
}

#[test]
fn a_second_put_replaces_the_bytes_and_leaves_no_temp() {
    let (_temp, dir, mut file) = setup();

    file.apply(put("s", "one"));
    assert_eq!(file.apply(put("s", "two")), [attached("s")]);

    assert_eq!(
        fs::read_to_string(dir.join("s.context")).unwrap(),
        format!("{PID}\ntwo")
    );
    assert_eq!(names(&dir), ["s.context"]);
}

#[test]
fn a_put_for_another_session_removes_the_first_file() {
    let (_temp, dir, mut file) = setup();

    file.apply(put("s1", "one"));

    assert_eq!(
        file.apply(put("s2", "two")),
        [cleared("s1"), attached("s2")]
    );
    assert_eq!(names(&dir), ["s2.context"]);
}

#[test]
fn a_remove_deletes_the_file() {
    let (_temp, dir, mut file) = setup();
    file.apply(put("s", "one"));

    let done = file.apply(ContextJob::Remove {
        session: "s".into(),
    });

    assert_eq!(done, [cleared("s")]);
    assert_eq!(names(&dir), Vec::<String>::new());
}

#[test]
fn a_remove_without_a_file_clears() {
    let (_temp, _dir, mut file) = setup();

    let done = file.apply(ContextJob::Remove {
        session: "s".into(),
    });

    assert_eq!(done, [cleared("s")]);
}

#[test]
fn follow_moves_the_context_to_the_new_session() {
    let (_temp, dir, mut file) = setup();
    file.apply(put("s1", "one"));
    let bytes = fs::read(dir.join("s1.context")).unwrap();

    assert_eq!(file.follow("s2"), [cleared("s1"), attached("s2")]);

    assert_eq!(names(&dir), ["s2.context"]);
    assert_eq!(fs::read(dir.join("s2.context")).unwrap(), bytes);
}

#[test]
fn follow_to_the_held_session_or_with_nothing_held_does_nothing() {
    let (_temp, _dir, mut file) = setup();

    assert_eq!(file.follow("s1"), []);

    file.apply(put("s1", "one"));
    assert_eq!(file.follow("s1"), []);
}

#[test]
fn a_session_id_that_is_not_plain_fails_and_writes_nothing() {
    let (temp, _dir, mut file) = setup();

    assert_eq!(
        file.apply(put("../x", "one")),
        [ContextDone::Failed(ContextError::Write)]
    );
    assert_eq!(names(temp.path()), Vec::<String>::new());
}

#[test]
fn a_sessions_dir_under_a_regular_file_fails() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("blocker"), "").unwrap();
    let mut file = ContextFile::new(temp.path().join("blocker/claude"), PID);

    assert_eq!(
        file.apply(put("s", "one")),
        [ContextDone::Failed(ContextError::Write)]
    );
}

#[test]
fn a_failed_put_keeps_the_held_context() {
    let (_temp, dir, mut file) = setup();
    file.apply(put("s1", "one"));

    assert_eq!(
        file.apply(put("../x", "two")),
        [ContextDone::Failed(ContextError::Write)]
    );

    assert_eq!(file.follow("s2"), [cleared("s1"), attached("s2")]);
    assert_eq!(
        fs::read_to_string(dir.join("s2.context")).unwrap(),
        format!("{PID}\none")
    );
}

#[tokio::test]
async fn write_context_applies_jobs_and_follows_the_shown_session() {
    let (_temp, dir, file) = setup();
    let (jobs_tx, jobs) = watch::channel(None);
    let (shown_tx, shown) = watch::channel(None);
    let (done_tx, mut done) = mpsc::channel(8);
    let task = tokio::spawn(write_context(file, jobs, shown, done_tx));

    jobs_tx.send_replace(Some(put("s1", "one")));
    assert_eq!(done.recv().await.unwrap(), attached("s1"));

    shown_tx.send_replace(Some("s2".into()));
    assert_eq!(done.recv().await.unwrap(), cleared("s1"));
    assert_eq!(done.recv().await.unwrap(), attached("s2"));
    assert_eq!(names(&dir), ["s2.context"]);

    jobs_tx.send_replace(Some(ContextJob::Remove {
        session: "s2".into(),
    }));
    assert_eq!(done.recv().await.unwrap(), cleared("s2"));
    assert_eq!(names(&dir), Vec::<String>::new());

    drop(jobs_tx);
    task.await.unwrap();
}

#[test]
fn a_remove_for_another_session_clears_the_held_context_too() {
    let (_temp, dir, mut file) = setup();
    file.apply(put("s1", "one"));

    let done = file.apply(ContextJob::Remove {
        session: "s2".into(),
    });

    assert_eq!(done, [cleared("s2"), cleared("s1")]);
    assert_eq!(file.follow("s2"), []);
    assert_eq!(names(&dir), Vec::<String>::new());
}

#[tokio::test]
async fn write_context_puts_a_raced_job_in_the_shown_session() {
    let (_temp, dir, file) = setup();
    let (jobs_tx, jobs) = watch::channel(None);
    let (shown_tx, shown) = watch::channel(None);
    shown_tx.send_replace(Some("s2".to_owned()));
    jobs_tx.send_replace(Some(put("s1", "one")));
    let (done_tx, mut done) = mpsc::channel(8);
    let _task = tokio::spawn(write_context(file, jobs, shown, done_tx));

    while done.recv().await.unwrap() != attached("s2") {}

    assert_eq!(names(&dir), ["s2.context"]);
}

async fn put_through_the_writer() -> (
    tempfile::TempDir,
    PathBuf,
    watch::Sender<Option<ContextJob>>,
    watch::Sender<Option<String>>,
    tokio::task::JoinHandle<()>,
) {
    let (temp, dir, file) = setup();
    let (jobs_tx, jobs) = watch::channel(None);
    let (shown_tx, shown) = watch::channel(None);
    let (done_tx, mut done) = mpsc::channel(8);
    let task = tokio::spawn(write_context(file, jobs, shown, done_tx));

    jobs_tx.send_replace(Some(put("s1", "one")));
    assert_eq!(done.recv().await.unwrap(), attached("s1"));
    assert_eq!(names(&dir), ["s1.context"]);

    (temp, dir, jobs_tx, shown_tx, task)
}

#[tokio::test]
async fn the_writer_removes_its_file_when_its_jobs_close() {
    let (_temp, dir, jobs_tx, _shown_tx, task) = put_through_the_writer().await;

    drop(jobs_tx);
    task.await.unwrap();

    assert_eq!(names(&dir), Vec::<String>::new());
}

#[tokio::test]
async fn the_writer_removes_its_file_when_aborted() {
    let (_temp, dir, _jobs_tx, _shown_tx, task) = put_through_the_writer().await;

    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());

    assert_eq!(names(&dir), Vec::<String>::new());
}

#[test]
fn writes_every_context_file_contract_case() {
    for case in lines(include_str!(
        "../../../../tests/fixtures/contracts/context-files.jsonl"
    )) {
        let temp = tempfile::tempdir().unwrap();
        let state = temp.path().to_str().unwrap();
        let in_temp = |path: &str| PathBuf::from(path.replacen("/s", state, 1));
        let dir = claude::sessions_dir(&in_temp(case["stateHome"].as_str().unwrap()));
        let session = case["session"].as_str().unwrap().to_owned();

        let Some(path) = case["path"].as_str() else {
            assert!(SessionId::try_from(session).is_err(), "{}", case["case"]);
            continue;
        };
        let id = SessionId::try_from(session.clone()).unwrap();
        assert_eq!(
            claude::context_file(&dir, &id),
            in_temp(path),
            "{}",
            case["case"]
        );

        let pid = u32::try_from(case["pid"].as_u64().unwrap()).unwrap();
        ContextFile::new(dir, pid).apply(ContextJob::Put {
            session,
            text: case["text"].as_str().unwrap().into(),
            files: 1,
        });
        assert_eq!(
            fs::read_to_string(in_temp(path)).unwrap(),
            case["bytes"].as_str().unwrap(),
            "{}",
            case["case"]
        );
    }
}

#[test]
#[ignore = "live: mise run test claude runs it before its context turn"]
fn writes_the_context_for_a_live_turn() {
    let var = |name| env::var(name).expect("run it through mise run test claude");
    let state = PathBuf::from(var("AGENT_FILETREE_CLAUDE_STATE_HOME"));
    let session = var("AGENT_FILETREE_CLAUDE_SESSION");
    let project = PathBuf::from(var("AGENT_FILETREE_CLAUDE_PROJECT"));
    let selected = PathBuf::from(var("AGENT_FILETREE_CLAUDE_SELECTED"));
    let owner_pid = var("AGENT_FILETREE_CLAUDE_OWNER_PID").parse().unwrap();

    let mut file = ContextFile::new(claude::sessions_dir(&state), owner_pid);
    let done = file.apply(ContextJob::Put {
        session: session.clone(),
        text: context_entry(&[selected], &project),
        files: 1,
    });

    assert_eq!(done, [ContextDone::Attached { session, files: 1 }]);
}
