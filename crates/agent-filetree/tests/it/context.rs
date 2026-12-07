use std::path::{Path, PathBuf};
use std::time::Duration;

use agent_filetree::opencode::{ContextDone, ContextError, ContextJob, send_context};
use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::support::{Call, FakeOpenCode, assert_secret_absent};

const WAIT: Duration = Duration::from_secs(10);
const DEBOUNCE: Duration = Duration::from_millis(50);
const QUIET: Duration = Duration::from_millis(500);
const PASSWORD: &str = "context-secret";
const SESSION: &str = "ses_context";
const ENTRY: &str = "/api/experimental/session/ses_context/instructions/entries/agent-filetree";

fn start_sending(
    service_file: &Path,
) -> (
    mpsc::UnboundedSender<ContextJob>,
    mpsc::Receiver<ContextDone>,
) {
    let (jobs, jobs_rx) = mpsc::unbounded_channel();
    let (done_tx, done) = mpsc::channel(8);
    tokio::spawn(send_context(
        service_file.to_path_buf(),
        DEBOUNCE,
        jobs_rx,
        done_tx,
    ));
    (jobs, done)
}

async fn next(done: &mut mpsc::Receiver<ContextDone>) -> ContextDone {
    timeout(WAIT, done.recv())
        .await
        .expect("no outcome in time")
        .expect("sender stopped")
}

fn put(text: &str, files: usize) -> ContextJob {
    ContextJob::Put {
        session: SESSION.to_owned(),
        text: text.to_owned(),
        files,
    }
}

fn remove() -> ContextJob {
    ContextJob::Remove {
        session: SESSION.to_owned(),
    }
}

fn call(method: &str, body: &str) -> Call {
    Call {
        method: method.to_owned(),
        target: ENTRY.to_owned(),
        body: body.to_owned(),
    }
}

fn value_body(text: &str) -> String {
    serde_json::json!({ "value": text }).to_string()
}

fn attached(files: usize) -> ContextDone {
    ContextDone::Attached {
        session: SESSION.to_owned(),
        files,
    }
}

fn cleared() -> ContextDone {
    ContextDone::Cleared {
        session: SESSION.to_owned(),
    }
}

#[tokio::test]
async fn sends_resends_and_clears() {
    let fake = FakeOpenCode::start(PASSWORD, b"");
    let dir = tempfile::tempdir().unwrap();
    let service_file = dir.path().join("service.json");
    fake.write_service_file(&service_file);
    let (jobs, mut done) = start_sending(&service_file);

    jobs.send(put("A", 1)).unwrap();
    assert_eq!(next(&mut done).await, attached(1));
    jobs.send(put("B", 2)).unwrap();
    assert_eq!(next(&mut done).await, attached(2));
    jobs.send(remove()).unwrap();
    assert_eq!(next(&mut done).await, cleared());

    assert_eq!(
        fake.calls(),
        [
            call("PUT", &value_body("A")),
            call("PUT", &value_body("B")),
            call("DELETE", ""),
        ]
    );
}

#[tokio::test]
async fn a_burst_inside_the_debounce_sends_only_the_last() {
    let fake = FakeOpenCode::start(PASSWORD, b"");
    let dir = tempfile::tempdir().unwrap();
    let service_file = dir.path().join("service.json");
    fake.write_service_file(&service_file);
    let (jobs, mut done) = start_sending(&service_file);

    jobs.send(put("A", 1)).unwrap();
    jobs.send(put("B", 2)).unwrap();
    jobs.send(remove()).unwrap();

    assert_eq!(next(&mut done).await, cleared());
    assert!(timeout(QUIET, done.recv()).await.is_err());
    assert_eq!(fake.calls(), [call("DELETE", "")]);
}

async fn failure(service_file: PathBuf) -> ContextDone {
    let (jobs, mut done) = start_sending(&service_file);
    jobs.send(put("A", 1)).unwrap();
    next(&mut done).await
}

#[tokio::test]
async fn keeps_the_password_out_of_failures() {
    let dir = tempfile::tempdir().unwrap();
    let fake = FakeOpenCode::start("other-password", b"");
    let wrong = dir.path().join("wrong.json");
    std::fs::write(
        &wrong,
        format!(
            r#"{{"version":"2.4.5","url":"{}","password":"{PASSWORD}"}}"#,
            fake.url()
        ),
    )
    .unwrap();
    let refused = dir.path().join("refused.json");
    std::fs::write(
        &refused,
        format!(r#"{{"version":"2.4.5","url":"http://127.0.0.1:1","password":"{PASSWORD}"}}"#),
    )
    .unwrap();

    for (service_file, expected) in [
        (wrong, ContextError::Status(401)),
        (refused, ContextError::Unreachable),
        (dir.path().join("missing.json"), ContextError::NoService),
    ] {
        let done = failure(service_file).await;

        assert_eq!(done, ContextDone::Failed(expected));
        assert_secret_absent(&format!("{done:?}"), PASSWORD);
    }
}
