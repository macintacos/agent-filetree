use std::collections::HashMap;
use std::path::{Path, PathBuf};

use agent_filetree::follow::REFERENCE_CAP;
use agent_filetree::opencode::{
    Adapter, BACKFILL_CAP, Backfill, BackfillGate, Client, Released, ServiceFile, TurnEnd,
    fetch_backfill,
};
use agent_filetree_core::{Activity, Agent, Badge, Gap, Phase, Store};
use serde_json::{Value, json};

use crate::adapter::{TOOLS, recorded_tools};
use crate::support::{
    FakeOpenCode, FamilyIds, assert_secret_absent, family, info, lines, messages_path,
    on_empty_disk, settled, tools_project, turn_ended, turn_ends_page, turn_ends_path,
};

const PASSWORD: &str = "backfill-secret";
const S1_EVENTS: &str = include_str!("../../../../tests/fixtures/opencode/s1-events.jsonl");
const S1_ACTIVITY: &str = include_str!("../../../../tests/fixtures/opencode/s1-activity.jsonl");
const S1_BACKFILL: &str = include_str!("../../../../tests/fixtures/opencode/s1-backfill.jsonl");

const DIR: &str = "/work/b";
const ROOT: &str = "ses_root";
const CHILD: &str = "ses_child";
const IDS: FamilyIds<'_> = FamilyIds {
    root: ROOT,
    child: CHILD,
    dir: DIR,
};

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

/// Routes for a childless root whose messages span five cursor-linked pages, page `n` (from 1)
/// holding one message with `content(n)`.
fn paged_root(content: impl Fn(u64) -> Vec<Value>) -> HashMap<String, String> {
    let mut routes = family(&IDS, &[], None);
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
        .filter(|target| target.contains("/message?type=assistant"))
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
    let records = lines(jsonl).flat_map(|event| gate.live(adapter, event));
    on_empty_disk(records.collect())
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

/// Each recorded call of `TOOLS` as the message part its session's history lists, run in `project`.
fn recorded_parts(project: &Path) -> Vec<Value> {
    let moved = TOOLS.replace("/work/tools/sandbox", project.to_str().unwrap());
    let events: Vec<Value> = lines(&moved).collect();
    let of_type = |kind: &str| -> Vec<&Value> {
        let events = events.iter().filter(|event| event["type"] == kind);
        events.collect()
    };
    let starts = of_type("session.tool.input.started");
    let calls = of_type("session.tool.called");
    let ends = of_type("session.tool.success");
    assert_eq!((starts.len(), calls.len()), (ends.len(), ends.len()));

    starts
        .into_iter()
        .map(|start| {
            let id = &start["data"]["id"];
            let of_call = |events: &[&Value]| -> Value {
                let event = events.iter().find(|event| event["data"]["id"] == *id);
                (*event.unwrap()).clone()
            };
            let (call, end) = (of_call(&calls), of_call(&ends));
            json!({
                "type": "tool", "id": id, "name": start["data"]["name"],
                "state": {
                    "status": "completed", "input": call["data"]["input"],
                    "content": end["data"]["content"], "metadata": end["data"]["metadata"],
                },
                "time": {
                    "created": start["created"], "ran": call["created"],
                    "completed": end["created"],
                },
            })
        })
        .collect()
}

#[tokio::test]
async fn a_backfill_leaves_the_badges_its_live_events_leave() {
    let temp = tools_project();
    let project = std::fs::canonicalize(temp.path()).unwrap();
    let ids = FamilyIds {
        root: "ses_tools",
        child: CHILD,
        dir: project.to_str().unwrap(),
    };
    let badges = |activity: &[Activity]| -> Vec<(PathBuf, Badge)> {
        let mut store = Store::default();
        for activity in activity {
            store.apply(activity);
        }
        let badges = &store.family(ids.root).unwrap().badges;
        let badges = badges.iter().map(|(path, file)| (path.clone(), file.badge));
        badges.collect()
    };
    let server = FakeOpenCode::start_with_routes(
        PASSWORD,
        b"",
        family(&ids, &recorded_parts(&project), None),
    );

    let backfill = fetch_backfill(&client(&server), ids.root, BACKFILL_CAP)
        .await
        .unwrap();

    let backfilled = badges(&release(backfill).backfill);
    assert_eq!(
        backfilled,
        [
            (project.join("crates/a.rs"), Badge::Read),
            (project.join("notes.md"), Badge::Read),
            (project.join("src/app.rs"), Badge::Read),
            (project.join("src/feed.rs"), Badge::Edited),
        ]
    );
    assert_eq!(backfilled, badges(&recorded_tools(&project)));
}

#[tokio::test]
async fn caps_the_family_at_its_newest_calls() {
    let routes = || {
        family(
            &IDS,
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
async fn a_child_loads_its_root_family() {
    let server = FakeOpenCode::start_with_routes(
        PASSWORD,
        b"",
        family(&IDS, &[settled("call_root", 1)], Some(&[])),
    );

    let backfill = fetch_backfill(&client(&server), CHILD, BACKFILL_CAP)
        .await
        .unwrap();

    assert_eq!(backfill.root(), ROOT);
    let released = release(backfill);
    assert!(released.backfill.iter().any(|a| a.call_id == "call_root"));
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
    let (_server, backfill) = fetch(
        family(&IDS, &[settled("call_old", 100)], None),
        BACKFILL_CAP,
    )
    .await;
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
        ids(&on_empty_disk(released.live)),
        [
            ("call_live", Phase::Started),
            ("call_live", Phase::Succeeded)
        ]
    );
}

fn root_turn_end(at: u64) -> TurnEnd {
    TurnEnd {
        session: ROOT.to_owned(),
        at,
    }
}

#[tokio::test]
async fn the_root_sessions_turn_ends_come_with_the_calls() {
    let mut routes = family(&IDS, &[settled("call_old", 100)], Some(&[]));
    routes.insert(turn_ends_path(ROOT), turn_ends_page(&[300, 200]));
    routes.insert(turn_ends_path(CHILD), turn_ends_page(&[250]));

    let (_server, backfill) = fetch(routes, BACKFILL_CAP).await;

    let released = release(backfill);
    assert_eq!(released.turn_ends, [root_turn_end(300), root_turn_end(200)]);
}

#[tokio::test]
async fn only_idle_messages_end_a_turn() {
    let mut routes = family(&IDS, &[], None);
    let page = json!({
        "data": [
            { "type": "user", "text": "hi", "time": { "created": 300 } },
            { "type": "idle", "outcome": "failed", "time": { "created": 200 } },
        ],
        "cursor": {},
    });
    routes.insert(turn_ends_path(ROOT), page.to_string());

    let (_server, backfill) = fetch(routes, BACKFILL_CAP).await;

    assert_eq!(release(backfill).turn_ends, [root_turn_end(200)]);
}

#[tokio::test]
async fn unreadable_turn_ends_keep_the_calls() {
    let mut routes = family(&IDS, &[settled("call_old", 100)], None);
    routes.insert(turn_ends_path(ROOT), json!({ "data": "?" }).to_string());

    let (_server, backfill) = fetch(routes, BACKFILL_CAP).await;

    let released = release(backfill);
    assert_eq!(released.backfill.len(), 2);
    assert_eq!(released.turn_ends, []);
}

#[test]
fn a_turn_end_held_while_the_backfill_loads_is_released() {
    let mut gate = BackfillGate::default();
    let mut adapter = Adapter::default();

    gate.hold();
    live(&mut gate, &mut adapter, &turn_ended(ROOT, "succeeded", 7));
    let released = gate.release(&mut adapter, Backfill::default());

    assert_eq!(released.turn_ends, [root_turn_end(7)]);
}

#[tokio::test]
async fn a_call_in_both_counts_once() {
    let (_server, backfill) = fetch(
        family(&IDS, &[settled("call_live", 100)], None),
        BACKFILL_CAP,
    )
    .await;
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
    let (_server, backfill) = fetch(family(&IDS, &[running, streaming], None), BACKFILL_CAP).await;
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
    let (_server, backfill) = fetch(family(&IDS, &[], Some(&[])), BACKFILL_CAP).await;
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
        ids(&on_empty_disk(released.live)),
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
    let mut routes = family(&IDS, &[settled("call_1", 100)], None);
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
    let (_server, backfill) = fetch(family(&IDS, &[pending], None), BACKFILL_CAP).await;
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
        &IDS,
        &[settled("call_root", 100)],
        Some(&[settled("call_child", 200)]),
    );
    routes.extend([
        (
            format!("/api/session?parentID={ROOT}"),
            json!({ "data": [info(CHILD, Some(ROOT), DIR)], "cursor": { "next": "c2" } })
                .to_string(),
        ),
        (
            "/api/session?cursor=c2".to_owned(),
            json!({ "data": [info(SECOND, Some(ROOT), DIR)], "cursor": {} }).to_string(),
        ),
        (
            format!("/api/session?parentID={SECOND}"),
            json!({ "data": [info(GRANDCHILD, Some(SECOND), DIR)], "cursor": {} }).to_string(),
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

/// A `text` part.
fn text(text: &str) -> Value {
    json!({ "type": "text", "text": text })
}

/// The file names and lines `backfill`'s replies named, each with its reply's `at`.
fn named(backfill: &mut Backfill) -> Vec<(u64, String, usize)> {
    backfill
        .take_replies()
        .into_iter()
        .flat_map(|replied| {
            replied.references.into_iter().map(move |reference| {
                let name = reference.path.file_name().unwrap().to_str().unwrap();
                (replied.at, name.to_owned(), reference.line.get())
            })
        })
        .collect()
}

#[tokio::test]
async fn the_root_sessions_replies_name_lines_newest_first() {
    let dir = tempfile::tempdir().unwrap();
    for file in ["a.rs", "b.rs", "c.rs", "child.rs"] {
        std::fs::write(dir.path().join(file), "").unwrap();
    }
    let ids = FamilyIds {
        dir: dir.path().to_str().unwrap(),
        ..IDS
    };
    let mut routes = family(&ids, &[], Some(&[text("child.rs:9")]));
    // Newest first, as the route lists them.
    let messages = json!([
        { "type": "assistant", "time": { "created": 200 },
          "content": [text("first a.rs:1"), settled("call_1", 201), text("then b.rs:2")] },
        { "type": "assistant", "time": { "created": 100 },
          "content": [text("c.rs:3 and gone.rs:4"), { "type": "reasoning", "text": "a.rs:7" }] },
    ]);
    routes.insert(
        messages_path(ROOT),
        json!({ "data": messages, "cursor": {} }).to_string(),
    );

    let (_server, mut backfill) = fetch(routes, BACKFILL_CAP).await;

    assert_eq!(
        named(&mut backfill),
        [
            (200, "b.rs".to_owned(), 2),
            (200, "a.rs".to_owned(), 1),
            (100, "c.rs".to_owned(), 3),
        ]
    );
    assert_eq!(release(backfill).backfill[0].call_id, "call_1");
}

#[tokio::test]
async fn a_reply_of_the_wrong_shape_keeps_the_calls() {
    let mut routes = family(&IDS, &[], None);
    let messages = json!([{
        "type": "assistant",
        "time": "yesterday",
        "content": [{ "type": "text", "text": 5 }, { "type": "text" }, settled("call_1", 1)],
    }]);
    routes.insert(
        messages_path(ROOT),
        json!({ "data": messages, "cursor": {} }).to_string(),
    );

    let (_server, mut backfill) = fetch(routes, BACKFILL_CAP).await;

    assert_eq!(named(&mut backfill), []);
    assert_eq!(release(backfill).backfill[0].call_id, "call_1");
}

#[tokio::test]
async fn stops_looking_replies_up_at_the_reference_cap() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.rs"), "").unwrap();
    let ids = FamilyIds {
        dir: dir.path().to_str().unwrap(),
        ..IDS
    };
    let mut routes = family(&ids, &[], None);
    let messages: Vec<Value> = (1..=REFERENCE_CAP + 1)
        .rev()
        .map(|n| json!({ "time": { "created": n }, "content": [text(&format!("a.rs:{n}"))] }))
        .collect();
    routes.insert(
        messages_path(ROOT),
        json!({ "data": messages, "cursor": {} }).to_string(),
    );

    let (_server, mut backfill) = fetch(routes, BACKFILL_CAP).await;

    let named = named(&mut backfill);
    assert_eq!(named.len(), 200);
    assert_eq!(named[199], (2, "a.rs".to_owned(), 2));
}

#[tokio::test]
async fn releasing_a_backfill_leaves_the_gap_clock_alone() {
    let running = json!({
        "type": "tool", "id": "call_running", "name": "read",
        "state": { "status": "running", "input": { "path": "r.txt" } },
        "time": { "created": 100, "ran": 101 },
    });
    let (_server, backfill) = fetch(family(&IDS, &[running], None), BACKFILL_CAP).await;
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
