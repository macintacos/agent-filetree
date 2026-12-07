use std::collections::HashMap;

use agent_filetree::opencode::{
    Adapter, BACKFILL_CAP, Backfill, BackfillGate, Client, Released, ServiceFile, fetch_backfill,
};
use agent_filetree_core::{Activity, Agent, Gap, Phase};
use serde_json::{Value, json};

use crate::support::{FakeOpenCode, assert_secret_absent, lines};

const PASSWORD: &str = "backfill-secret";
const S1_EVENTS: &str = include_str!("../../../../tests/fixtures/opencode/s1-events.jsonl");
const S1_ACTIVITY: &str = include_str!("../../../../tests/fixtures/opencode/s1-activity.jsonl");
const S1_BACKFILL: &str = include_str!("../../../../tests/fixtures/opencode/s1-backfill.jsonl");

const DIR: &str = "/work/b";
const ROOT: &str = "ses_root";
const CHILD: &str = "ses_child";

/// A live read in `ROOT`: its `input.started`, `called` and `success` envelopes.
const LIVE_READ: &str = r#"{"created":1796600000001,"type":"session.tool.input.started","location":{"directory":"/work/b"},"data":{"sessionID":"ses_root","id":"call_live","name":"read"}}
{"created":1796600000002,"type":"session.tool.called","location":{"directory":"/work/b"},"data":{"sessionID":"ses_root","id":"call_live","input":{"path":"live.txt"}}}
{"created":1796600000003,"type":"session.tool.success","location":{"directory":"/work/b"},"data":{"sessionID":"ses_root","id":"call_live","content":[],"metadata":{}}}
"#;

fn s1_routes() -> HashMap<String, String> {
    lines(S1_BACKFILL)
        .map(|route| {
            (
                route["path"].as_str().unwrap().to_owned(),
                route["body"].to_string(),
            )
        })
        .collect()
}

fn messages_path(session: &str) -> String {
    format!("/api/session/{session}/message?type=assistant&order=desc&limit=200")
}

fn info(id: &str, parent: Option<&str>) -> Value {
    let mut info = json!({ "id": id, "location": { "directory": DIR } });
    if let Some(parent) = parent {
        info["parentID"] = json!(parent);
    }
    info
}

/// A completed `read` part.
fn settled(id: &str, created: u64) -> Value {
    json!({
        "type": "tool",
        "id": id,
        "name": "read",
        "state": { "status": "completed", "input": { "path": format!("{id}.txt") }, "content": [], "metadata": {} },
        "time": { "created": created, "ran": created + 1, "completed": created + 2 },
    })
}

/// Routes for a root and its optional child, each session answering with one message holding
/// its `parts`.
fn family(root_parts: &[Value], child_parts: Option<&[Value]>) -> HashMap<String, String> {
    let page = |parts: &[Value]| {
        json!({ "data": [{ "id": "msg", "type": "assistant", "content": parts }], "cursor": {} })
            .to_string()
    };
    let children: Vec<Value> = child_parts
        .iter()
        .map(|_| info(CHILD, Some(ROOT)))
        .collect();
    let mut routes = HashMap::from([
        (
            format!("/api/session/{ROOT}"),
            json!({ "data": info(ROOT, None) }).to_string(),
        ),
        (
            format!("/api/session?parentID={ROOT}"),
            json!({ "data": children, "cursor": {} }).to_string(),
        ),
        (messages_path(ROOT), page(root_parts)),
    ]);
    if let Some(child_parts) = child_parts {
        routes.extend([
            (
                format!("/api/session/{CHILD}"),
                json!({ "data": info(CHILD, Some(ROOT)) }).to_string(),
            ),
            (
                format!("/api/session?parentID={CHILD}"),
                json!({ "data": [], "cursor": {} }).to_string(),
            ),
            (messages_path(CHILD), page(child_parts)),
        ]);
    }
    routes
}

/// Routes for a childless root whose messages span five cursor-linked pages, page `n` (from 1)
/// holding one message with `content(n)`.
fn paged_root(content: impl Fn(u64) -> Vec<Value>) -> HashMap<String, String> {
    let mut routes = family(&[], None);
    for page in 1..=5_u64 {
        let cursor = if page < 5 {
            json!({ "next": format!("p{}", page + 1) })
        } else {
            json!({})
        };
        let body = json!({
            "data": [{ "id": format!("msg_{page}"), "type": "assistant", "content": content(page) }],
            "cursor": cursor,
        })
        .to_string();
        let path = if page == 1 {
            messages_path(ROOT)
        } else {
            format!("/api/session/{ROOT}/message?type=assistant&limit=200&cursor=p{page}")
        };
        routes.insert(path, body);
    }
    routes
}

fn message_requests(server: &FakeOpenCode) -> usize {
    server
        .requests()
        .iter()
        .filter(|target| target.contains("/message?"))
        .count()
}

fn client(server: &FakeOpenCode) -> Client {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("service.json");
    server.write_service_file(&path);
    Client::new(&ServiceFile::parse(&std::fs::read(path).unwrap()).unwrap()).unwrap()
}

async fn fetch(routes: HashMap<String, String>, cap: usize) -> (FakeOpenCode, Backfill) {
    let server = FakeOpenCode::start_with_routes(PASSWORD, b"", routes);
    let backfill = fetch_backfill(&client(&server), ROOT, cap).await.unwrap();
    (server, backfill)
}

fn release(backfill: Backfill) -> Released {
    BackfillGate::default().release(&mut Adapter::default(), backfill)
}

fn ids(activity: &[Activity]) -> Vec<(&str, Phase)> {
    activity
        .iter()
        .map(|a| (a.call_id.as_str(), a.phase))
        .collect()
}

fn live(gate: &mut BackfillGate, adapter: &mut Adapter, jsonl: &str) -> Vec<Activity> {
    lines(jsonl)
        .flat_map(|event| gate.live(adapter, event))
        .collect()
}

fn by_call_phase_at(values: &mut [Value]) {
    values.sort_by_key(|v| {
        (
            v["callId"].as_str().unwrap().to_owned(),
            v["phase"].as_str().unwrap().to_owned(),
            v["at"].as_u64().unwrap(),
        )
    });
}

#[tokio::test]
async fn backfills_each_family_as_the_live_stream_maps_it() {
    let server = FakeOpenCode::start_with_routes(PASSWORD, b"", s1_routes());
    let client = client(&server);
    let roots: Vec<String> = lines(S1_EVENTS)
        .filter(|e| e["type"] == "session.created" && e["data"]["parentID"].is_null())
        .map(|e| e["data"]["sessionID"].as_str().unwrap().to_owned())
        .collect();
    assert!(roots.len() > 1);

    for root in roots {
        let backfill = fetch_backfill(&client, &root, BACKFILL_CAP).await.unwrap();
        let released = release(backfill);

        let ats: Vec<u64> = released.backfill.iter().map(|a| a.at).collect();
        assert!(ats.is_sorted(), "{root}: {ats:?}");
        let mut actual: Vec<Value> = released
            .backfill
            .iter()
            .map(|a| serde_json::to_value(a).unwrap())
            .collect();
        let mut expected: Vec<Value> = lines(S1_ACTIVITY)
            .filter(|a| a["rootSessionId"] == root.as_str())
            .collect();
        by_call_phase_at(&mut actual);
        by_call_phase_at(&mut expected);
        assert_ne!(expected, Vec::<Value>::new());
        assert_eq!(actual, expected, "{root}");
        assert!(!released.truncated);
    }
}

#[tokio::test]
async fn caps_the_family_at_its_newest_calls() {
    let routes = || {
        family(
            &[settled("call_1", 100), settled("call_4", 400)],
            Some(&[
                settled("call_2", 200),
                settled("call_3", 300),
                settled("call_5", 500),
            ]),
        )
    };

    let (_server, capped) = fetch(routes(), 3).await;
    let capped = release(capped);
    let mut kept: Vec<&str> = capped.backfill.iter().map(|a| a.call_id.as_str()).collect();
    kept.dedup();
    assert_eq!(kept, ["call_3", "call_4", "call_5"]);
    assert!(capped.truncated);

    let (_server, all) = fetch(routes(), 5).await;
    let all = release(all);
    let mut kept: Vec<&str> = all.backfill.iter().map(|a| a.call_id.as_str()).collect();
    kept.dedup();
    assert_eq!(kept, ["call_1", "call_2", "call_3", "call_4", "call_5"]);
    assert!(!all.truncated);
}

#[tokio::test]
async fn stops_paging_once_the_cap_is_reached() {
    let routes = paged_root(|page| {
        (0..200)
            .map(|i| {
                let n = 1_000 - ((page - 1) * 200 + i);
                settled(&format!("call_{n}"), n * 10)
            })
            .collect()
    });

    let (server, backfill) = fetch(routes, 250).await;

    assert_eq!(message_requests(&server), 2);
    let released = release(backfill);
    let succeeded = released
        .backfill
        .iter()
        .filter(|a| a.phase == Phase::Succeeded)
        .count();
    assert_eq!(succeeded, 250);
    assert!(released.truncated);
}

#[tokio::test]
async fn a_missing_session_fails_the_fetch() {
    let server = FakeOpenCode::start_with_routes(PASSWORD, b"", HashMap::new());
    let client = client(&server);

    let error = fetch_backfill(&client, ROOT, BACKFILL_CAP)
        .await
        .unwrap_err();

    assert_secret_absent(&format!("{error:#} {error:?}"), PASSWORD);
    assert_secret_absent(
        &format!("{:?}", client.get("/api/session", &[("parentID", "x")])),
        PASSWORD,
    );
}

#[tokio::test]
async fn folds_the_backfill_before_live_events() {
    let (_server, backfill) = fetch(family(&[settled("call_old", 100)], None), BACKFILL_CAP).await;
    let mut gate = BackfillGate::default();
    let mut adapter = Adapter::default();

    gate.hold();
    assert_eq!(live(&mut gate, &mut adapter, LIVE_READ), []);
    let released = gate.release(&mut adapter, backfill);

    assert_eq!(
        ids(&released.backfill),
        [("call_old", Phase::Started), ("call_old", Phase::Succeeded)]
    );
    assert_eq!(
        ids(&released.live),
        [
            ("call_live", Phase::Started),
            ("call_live", Phase::Succeeded)
        ]
    );
}

#[tokio::test]
async fn a_call_in_both_counts_once() {
    let (_server, backfill) = fetch(family(&[settled("call_live", 100)], None), BACKFILL_CAP).await;
    let mut gate = BackfillGate::default();
    let mut adapter = Adapter::default();

    gate.hold();
    live(&mut gate, &mut adapter, LIVE_READ);
    let released = gate.release(&mut adapter, backfill);
    let replayed = live(&mut gate, &mut adapter, LIVE_READ);

    assert_eq!(released.backfill.len(), 2);
    assert_eq!(released.live, []);
    assert_eq!(replayed, []);
}

#[tokio::test]
async fn in_flight_calls_finish_live() {
    let running = json!({
        "type": "tool", "id": "call_running", "name": "read",
        "state": { "status": "running", "input": { "path": "r.txt" }, "metadata": {} },
        "time": { "created": 100, "ran": 101 },
    });
    let streaming = json!({
        "type": "tool", "id": "call_streaming", "name": "read",
        "state": { "status": "streaming", "input": "{\"pa" },
        "time": { "created": 200 },
    });
    let (_server, backfill) = fetch(family(&[running, streaming], None), BACKFILL_CAP).await;
    let mut gate = BackfillGate::default();
    let mut adapter = Adapter::default();

    let released = gate.release(&mut adapter, backfill);
    assert_eq!(ids(&released.backfill), [("call_running", Phase::Started)]);

    let ending = |id: &str| {
        format!(
            r#"{{"created":300,"type":"session.tool.called","location":{{"directory":"/work/b"}},"data":{{"sessionID":"ses_root","id":"{id}","input":{{"path":"x.txt"}}}}}}
{{"created":301,"type":"session.tool.success","location":{{"directory":"/work/b"}},"data":{{"sessionID":"ses_root","id":"{id}","content":[],"metadata":{{}}}}}}
"#
        )
    };
    assert_eq!(
        ids(&live(&mut gate, &mut adapter, &ending("call_running"))),
        [("call_running", Phase::Succeeded)]
    );
    assert_eq!(
        ids(&live(&mut gate, &mut adapter, &ending("call_streaming"))),
        [
            ("call_streaming", Phase::Started),
            ("call_streaming", Phase::Succeeded)
        ]
    );
}

#[tokio::test]
async fn a_child_first_seen_live_joins_its_root() {
    let (_server, backfill) = fetch(family(&[], Some(&[])), BACKFILL_CAP).await;
    let mut gate = BackfillGate::default();
    let mut adapter = Adapter::default();
    gate.release(&mut adapter, backfill);

    let activity = live(
        &mut gate,
        &mut adapter,
        &LIVE_READ.replace(r#""sessionID":"ses_root""#, r#""sessionID":"ses_child""#),
    );

    assert_ne!(activity, []);
    for a in activity {
        assert_eq!(a.root_session_id, ROOT);
        assert_eq!(a.parent_session_id.as_deref(), Some(ROOT));
    }
}

#[test]
fn a_failed_backfill_releases_held_events() {
    let mut gate = BackfillGate::default();
    let mut adapter = Adapter::default();
    let created = json!({
        "type": "session.created", "location": { "directory": DIR },
        "data": { "sessionID": ROOT, "location": { "directory": DIR } },
    });
    assert_eq!(gate.live(&mut adapter, created), []);

    gate.hold();
    live(&mut gate, &mut adapter, LIVE_READ);
    let released = gate.release(&mut adapter, Backfill::default());

    assert_eq!(
        ids(&released.live),
        [
            ("call_live", Phase::Started),
            ("call_live", Phase::Succeeded)
        ]
    );
    assert_eq!(released.backfill, []);
    assert!(!released.truncated);
}

#[tokio::test]
async fn a_response_of_the_wrong_shape_fails_the_fetch() {
    let mut routes = family(&[settled("call_1", 100)], None);
    routes.insert(
        format!("/api/session?parentID={ROOT}"),
        json!({ "sessions": [] }).to_string(),
    );
    let server = FakeOpenCode::start_with_routes(PASSWORD, b"", routes);

    let error = fetch_backfill(&client(&server), ROOT, BACKFILL_CAP)
        .await
        .unwrap_err();

    assert!(format!("{error:#}").contains("/api/session"), "{error:#}");
}

#[tokio::test]
async fn a_call_in_an_unknown_status_finishes_live() {
    let pending = json!({
        "type": "tool", "id": "call_pending", "name": "read",
        "state": { "status": "pending" },
        "time": { "created": 100 },
    });
    let (_server, backfill) = fetch(family(&[pending], None), BACKFILL_CAP).await;
    let mut gate = BackfillGate::default();
    let mut adapter = Adapter::default();

    let released = gate.release(&mut adapter, backfill);
    let ending = LIVE_READ
        .lines()
        .skip(1)
        .collect::<Vec<_>>()
        .join("\n")
        .replace("call_live", "call_pending");

    assert_eq!(released.backfill, []);
    assert_eq!(
        ids(&live(&mut gate, &mut adapter, &ending)),
        [
            ("call_pending", Phase::Started),
            ("call_pending", Phase::Succeeded)
        ]
    );
}

#[tokio::test]
async fn backfills_children_across_session_pages() {
    const SECOND: &str = "ses_second";
    const GRANDCHILD: &str = "ses_grandchild";
    let page = |id: &str, created: u64| {
        json!({ "data": [{ "id": "msg", "type": "assistant", "content": [settled(id, created)] }], "cursor": {} })
            .to_string()
    };
    let mut routes = family(
        &[settled("call_root", 100)],
        Some(&[settled("call_child", 200)]),
    );
    routes.extend([
        (
            format!("/api/session?parentID={ROOT}"),
            json!({ "data": [info(CHILD, Some(ROOT))], "cursor": { "next": "c2" } }).to_string(),
        ),
        (
            "/api/session?cursor=c2".to_owned(),
            json!({ "data": [info(SECOND, Some(ROOT))], "cursor": {} }).to_string(),
        ),
        (
            format!("/api/session?parentID={SECOND}"),
            json!({ "data": [info(GRANDCHILD, Some(SECOND))], "cursor": {} }).to_string(),
        ),
        (
            format!("/api/session?parentID={GRANDCHILD}"),
            json!({ "data": [], "cursor": {} }).to_string(),
        ),
        (messages_path(SECOND), page("call_second", 300)),
        (messages_path(GRANDCHILD), page("call_grandchild", 400)),
    ]);

    let (_server, backfill) = fetch(routes, BACKFILL_CAP).await;
    let released = release(backfill);

    let mut kept: Vec<&str> = released
        .backfill
        .iter()
        .map(|a| a.call_id.as_str())
        .collect();
    kept.dedup();
    assert_eq!(
        kept,
        ["call_root", "call_child", "call_second", "call_grandchild"]
    );
    assert!(released.backfill.iter().all(|a| a.root_session_id == ROOT));
}

#[tokio::test]
async fn stops_paging_a_session_at_its_page_ceiling() {
    let routes = paged_root(|_| vec![json!({ "type": "text" })]);

    let (server, backfill) = fetch(routes, 250).await;

    assert_eq!(message_requests(&server), 3);
    assert!(release(backfill).truncated);
}

#[tokio::test]
async fn releasing_a_backfill_leaves_the_gap_clock_alone() {
    let running = json!({
        "type": "tool", "id": "call_running", "name": "read",
        "state": { "status": "running", "input": { "path": "r.txt" } },
        "time": { "created": 100, "ran": 101 },
    });
    let (_server, backfill) = fetch(family(&[running], None), BACKFILL_CAP).await;
    let mut gate = BackfillGate::default();
    let mut adapter = Adapter::default();
    adapter.connected(1_000);
    gate.live(
        &mut adapter,
        json!({ "created": 1_500, "type": "future.event", "data": {} }),
    );

    gate.release(&mut adapter, backfill);

    assert_eq!(
        adapter.connected(2_000),
        Some(Gap {
            agent: Agent::Opencode,
            from: 1_500,
            to: 2_000
        })
    );
}
