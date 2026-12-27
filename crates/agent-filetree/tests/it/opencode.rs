use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use agent_filetree::follow::ConnectionState;
use agent_filetree::opencode::{
    self, Adapter, Client, ServiceFile, StreamLimits, TESTED_VERSION, Update,
};
use agent_filetree_core::Phase;
use reqwest::Method;
use serde_json::Value;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::timeout;

use crate::support::{FakeOpenCode, assert_secret_absent, on_empty_disk};

const WAIT: Duration = Duration::from_secs(10);
/// One cheap-model tool turn recorded from a private `OpenCode` 2.4.5 server.
const RECORDED: &[u8] = include_bytes!("../../../../tests/fixtures/opencode/tool-turn.sse");

fn start_following(
    service_file: &Path,
    limits: StreamLimits,
) -> (mpsc::Receiver<Update>, JoinHandle<()>) {
    let (updates_tx, updates) = mpsc::channel(64);
    let following = tokio::spawn(opencode::follow(
        service_file.to_path_buf(),
        limits,
        updates_tx,
    ));
    (updates, following)
}

async fn next(updates: &mut mpsc::Receiver<Update>) -> Update {
    timeout(WAIT, updates.recv())
        .await
        .expect("no update in time")
        .expect("follow stopped")
}

async fn next_event_id(updates: &mut mpsc::Receiver<Update>) -> String {
    match next(updates).await {
        Update::Event(event) => event["id"].as_str().unwrap().to_owned(),
        Update::State(state) => panic!("expected an event, got {state:?}"),
    }
}

fn connected() -> Update {
    Update::State(ConnectionState::Connected {
        version: TESTED_VERSION.to_owned(),
    })
}

fn recorded_ids() -> Vec<String> {
    RECORDED
        .split(|&byte| byte == b'\n')
        .filter_map(|line| line.strip_prefix(b"data: "))
        .map(|data| {
            let event: Value = serde_json::from_slice(data).unwrap();
            event["id"].as_str().unwrap().to_owned()
        })
        .collect()
}

#[tokio::test]
async fn replays_every_recorded_event_in_order() {
    let server = FakeOpenCode::start("replay-password", RECORDED);
    let dir = tempfile::tempdir().unwrap();
    let service_file = dir.path().join("service.json");
    server.write_service_file(&service_file);
    let (mut updates, _following) = start_following(&service_file, StreamLimits::DEFAULT);

    assert_eq!(next(&mut updates).await, connected());
    let expected = recorded_ids();
    let mut ids = Vec::new();
    for _ in 0..expected.len() {
        ids.push(next_event_id(&mut updates).await);
    }

    assert_eq!(expected.len(), 27);
    assert_eq!(ids, expected);
}

#[tokio::test]
async fn maps_the_followed_stream_into_activity() {
    let server = FakeOpenCode::start("adapter-password", RECORDED);
    let dir = tempfile::tempdir().unwrap();
    let service_file = dir.path().join("service.json");
    server.write_service_file(&service_file);
    let (mut updates, _following) = start_following(&service_file, StreamLimits::DEFAULT);
    let mut adapter = Adapter::default();

    assert_eq!(next(&mut updates).await, connected());
    assert_eq!(adapter.connected(0), None);
    let mut records = Vec::new();
    for _ in 0..recorded_ids().len() {
        match next(&mut updates).await {
            Update::Event(event) => records.extend(adapter.event(&event)),
            Update::State(state) => panic!("expected an event, got {state:?}"),
        }
    }

    let summary: Vec<_> = on_empty_disk(records)
        .iter()
        .map(|a| (a.phase, a.paths.clone(), a.at))
        .collect();
    let note = vec![PathBuf::from("/tmp/sandbox/project/note.txt")];
    assert_eq!(
        summary,
        [
            (Phase::Started, note.clone(), 1_796_602_470_402),
            (Phase::Succeeded, note, 1_796_602_470_405),
        ]
    );
}

#[tokio::test]
async fn reconnects_to_a_restarted_service_within_five_seconds() {
    let first = FakeOpenCode::start("first-password", b"data: {\"id\":\"first\"}\n\n");
    let dir = tempfile::tempdir().unwrap();
    let service_file = dir.path().join("service.json");
    first.write_service_file(&service_file);
    let (mut updates, _following) = start_following(&service_file, StreamLimits::DEFAULT);
    assert_eq!(next(&mut updates).await, connected());
    assert_eq!(next_event_id(&mut updates).await, "first");

    let second = FakeOpenCode::start("second-password", b"data: {\"id\":\"second\"}\n\n");
    second.write_service_file(&service_file);
    let restarted = Instant::now();
    drop(first);

    assert_eq!(
        next(&mut updates).await,
        Update::State(ConnectionState::Reconnecting)
    );
    assert_eq!(next(&mut updates).await, connected());
    assert_eq!(next_event_id(&mut updates).await, "second");
    assert!(
        restarted.elapsed() < Duration::from_secs(6),
        "{:?}",
        restarted.elapsed()
    );
}

#[tokio::test]
async fn reports_no_service_and_keeps_retrying() {
    let dir = tempfile::tempdir().unwrap();
    let service_file = dir.path().join("service.json");
    let (mut updates, _following) = start_following(&service_file, StreamLimits::DEFAULT);
    assert_eq!(
        next(&mut updates).await,
        Update::State(ConnectionState::NoService)
    );

    let server = FakeOpenCode::start("late-password", b"data: {\"id\":\"late\"}\n\n");
    server.write_service_file(&service_file);

    assert_eq!(next(&mut updates).await, connected());
    assert_eq!(next_event_id(&mut updates).await, "late");
}

#[tokio::test]
async fn stops_once_the_receiver_is_dropped_while_waiting_for_a_service() {
    let dir = tempfile::tempdir().unwrap();
    let service_file = dir.path().join("service.json");
    let (mut updates, following) = start_following(&service_file, StreamLimits::DEFAULT);
    assert_eq!(
        next(&mut updates).await,
        Update::State(ConnectionState::NoService)
    );

    drop(updates);

    timeout(WAIT, following).await.unwrap().unwrap();
}

#[tokio::test]
async fn stops_once_the_receiver_is_dropped_on_a_quiet_stream() {
    let server = FakeOpenCode::start("quiet-password", b"");
    let dir = tempfile::tempdir().unwrap();
    let service_file = dir.path().join("service.json");
    server.write_service_file(&service_file);
    let limits = StreamLimits {
        idle: Duration::from_secs(60),
        ..StreamLimits::DEFAULT
    };
    let (mut updates, following) = start_following(&service_file, limits);
    assert_eq!(next(&mut updates).await, connected());

    drop(updates);

    timeout(WAIT, following).await.unwrap().unwrap();
}

#[tokio::test]
async fn reconnects_when_the_stream_goes_silent() {
    let server = FakeOpenCode::start("quiet-password", b"data: {\"id\":\"only\"}\n\n");
    let dir = tempfile::tempdir().unwrap();
    let service_file = dir.path().join("service.json");
    server.write_service_file(&service_file);
    let limits = StreamLimits {
        idle: Duration::from_millis(300),
        ..StreamLimits::DEFAULT
    };
    let (mut updates, _following) = start_following(&service_file, limits);

    assert_eq!(next(&mut updates).await, connected());
    assert_eq!(next_event_id(&mut updates).await, "only");
    assert_eq!(
        next(&mut updates).await,
        Update::State(ConnectionState::Reconnecting)
    );
    assert_eq!(next(&mut updates).await, connected());
    assert_eq!(next_event_id(&mut updates).await, "only");
    assert_eq!(server.subscriptions(), 2);
}

#[tokio::test]
async fn keeps_the_password_out_of_debug_and_errors() {
    const PASSWORD: &str = "sentinel-7f3a9c";
    let server = FakeOpenCode::start(PASSWORD, b"");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("service.json");
    server.write_service_file(&path);
    let json = fs::read(&path).unwrap();
    let service = ServiceFile::parse(&json).unwrap();
    let client = Client::new(&service).unwrap();
    let wrong = ServiceFile::parse(
        format!(
            r#"{{"version":"{TESTED_VERSION}","url":"{}","password":"wrong-{PASSWORD}"}}"#,
            server.url()
        )
        .as_bytes(),
    )
    .unwrap();
    // Port 1 has no listener, so the connection is refused.
    let nowhere = ServiceFile::parse(
        format!(
            r#"{{"version":"{TESTED_VERSION}","url":"http://127.0.0.1:1","password":"{PASSWORD}"}}"#
        )
        .as_bytes(),
    )
    .unwrap();

    let truncated = ServiceFile::parse(&json[..json.len() - 2]).unwrap_err();
    let rejected = Client::new(&wrong)
        .unwrap()
        .request(Method::GET, "/api/event")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap_err();
    let refused = Client::new(&nowhere)
        .unwrap()
        .request(Method::GET, "/api/event")
        .send()
        .await
        .unwrap_err();

    let outputs = [
        format!("{service:?}"),
        format!("{client:?}"),
        format!("{:?}", client.request(Method::GET, "/api/event")),
        format!("{truncated} {truncated:?}"),
        format!("{rejected} {rejected:?}"),
        format!("{refused} {refused:?}"),
    ];
    for output in outputs {
        assert_secret_absent(&output, PASSWORD);
    }
}
