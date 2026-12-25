use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use agent_filetree::follow::ConnectionState;
use agent_filetree::opencode::{
    self, Client, ContextDone, ContextError, ContextJob, ServiceFile, StreamLimits, TESTED_VERSION,
    Update, context_entry, send_context,
};
use reqwest::Method;
use serde_json::Value;
use tokio::sync::{mpsc, watch};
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
    watch::Sender<Option<ContextJob>>,
    mpsc::Receiver<ContextDone>,
) {
    let (jobs, jobs_rx) = watch::channel(None);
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

    jobs.send_replace(Some(put("A", 1)));
    assert_eq!(next(&mut done).await, attached(1));
    jobs.send_replace(Some(put("B", 2)));
    assert_eq!(next(&mut done).await, attached(2));
    jobs.send_replace(Some(remove()));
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

    jobs.send_replace(Some(put("A", 1)));
    jobs.send_replace(Some(put("B", 2)));
    jobs.send_replace(Some(remove()));

    assert_eq!(next(&mut done).await, cleared());
    assert!(timeout(QUIET, done.recv()).await.is_err());
    assert_eq!(fake.calls(), [call("DELETE", "")]);
}

async fn failure(service_file: PathBuf) -> ContextDone {
    let (jobs, mut done) = start_sending(&service_file);
    jobs.send_replace(Some(put("A", 1)));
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
            r#"{{"version":"{TESTED_VERSION}","url":"{}","password":"{PASSWORD}"}}"#,
            fake.url()
        ),
    )
    .unwrap();
    let refused = dir.path().join("refused.json");
    std::fs::write(
        &refused,
        format!(
            r#"{{"version":"{TESTED_VERSION}","url":"http://127.0.0.1:1","password":"{PASSWORD}"}}"#
        ),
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

async fn create_session(service_file: &Path, directory: &Path) -> String {
    let client =
        Client::new(&ServiceFile::parse(&std::fs::read(service_file).unwrap()).unwrap()).unwrap();
    let body = serde_json::json!({ "location": { "directory": directory } });
    let created = client
        .request(Method::POST, "/api/session")
        .header("content-type", "application/json")
        .body(body.to_string())
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .bytes()
        .await
        .unwrap();
    let created: Value = serde_json::from_slice(&created).unwrap();

    created["data"]["id"].as_str().unwrap().to_owned()
}

fn instructions_updated(update: &Update, session: &str) -> bool {
    matches!(update, Update::Event(event)
        if event["type"] == "session.instructions.updated"
            && event["data"]["sessionID"] == session
            && event["data"]["delta"].get("api/agent-filetree").is_some())
}

#[tokio::test]
#[ignore = "live: needs the private OpenCode server that mise run test opencode starts"]
async fn a_send_reaches_the_session_stream() {
    let service_file = PathBuf::from(
        std::env::var("OPENCODE_SANDBOX_SERVICE_FILE")
            .expect("run it through mise run test opencode"),
    );
    let dir = PathBuf::from(
        std::env::var("OPENCODE_SANDBOX_DIR").expect("run it through mise run test opencode"),
    );
    let (updates_tx, mut updates) = mpsc::channel(64);
    tokio::spawn(opencode::follow(
        service_file.clone(),
        StreamLimits::DEFAULT,
        updates_tx,
    ));
    loop {
        let Some(update) = timeout(WAIT, updates.recv())
            .await
            .expect("never connected")
        else {
            panic!("follow stopped");
        };
        if matches!(update, Update::State(ConnectionState::Connected { .. })) {
            break;
        }
    }

    let session = create_session(&service_file, &dir).await;
    std::fs::write(dir.join("note.txt"), "plum\n").unwrap();
    let (jobs, mut done) = start_sending(&service_file);
    jobs.send_replace(Some(ContextJob::Put {
        session: session.clone(),
        text: context_entry(&[dir.join("note.txt")], &dir),
        files: 1,
    }));
    assert_eq!(
        next(&mut done).await,
        ContextDone::Attached {
            session: session.clone(),
            files: 1
        }
    );

    let turn_session = session.clone();
    let turn = tokio::task::spawn_blocking(move || {
        Command::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../.mise/tasks/try"
        ))
        .args([
            "turn",
            "--session",
            &turn_session,
            "Reply with only the word ok.",
        ])
        .stdout(Stdio::null())
        .status()
    });
    timeout(Duration::from_secs(30), async {
        while let Some(update) = updates.recv().await {
            if instructions_updated(&update, &session) {
                return;
            }
        }
        panic!("follow stopped");
    })
    .await
    .expect("no session.instructions.updated for the session in time");
    assert!(turn.await.unwrap().unwrap().success(), "the turn failed");

    jobs.send_replace(Some(ContextJob::Remove {
        session: session.clone(),
    }));
    assert_eq!(next(&mut done).await, ContextDone::Cleared { session });
}
