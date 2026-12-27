use std::assert_matches;
use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::time::Duration;

use agent_filetree::focus::{PaneChannel, follow_pane};
use agent_filetree::follow::{ConnectionState, Followed, SessionIds, Target};
use agent_filetree::opencode::{
    BACKFILL_CAP, Follow, FollowConfig, StreamLimits, TESTED_VERSION, follow_session,
};
use agent_filetree_core::{Agent, Focus, Gap, Prompted, Reference, Replied, channel_paths};
use serde_json::json;
use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::support::{
    FakeOpenCode, FakeReporter, FamilyIds, WAIT, activity_until, assert_no_activity, calls, family,
    info, messages_path, next, next_but_connection, settled, turn_ended, turn_ends_page,
    turn_ends_path,
};

const PASSWORD: &str = "follower-secret";
const PANE: &str = "block:1";
const NOW: u64 = 5_000;
const LIMITS: StreamLimits = StreamLimits {
    backoff_min: Duration::from_millis(20),
    backoff_max: Duration::from_millis(100),
    idle: Duration::from_secs(5),
};

const A: &str = "ses_a";
const A_CHILD: &str = "ses_a_child";
const B: &str = "ses_b";
const DIR_A: &str = "/work/a";
const DIR_B: &str = "/work/b";

fn now() -> u64 {
    NOW
}

/// Every test's `commit_files`; only the commit test makes a call that reaches it.
fn unreadable(_: &Path, _: &str) -> anyhow::Result<Vec<PathBuf>> {
    anyhow::bail!("unreadable commit")
}

/// A running follower and what it needs kept alive.
struct Following {
    out: mpsc::Receiver<Followed>,
    service_file: PathBuf,
    _state: tempfile::TempDir,
}

/// Starts a follower and waits for it to subscribe, since `FakeOpenCode::push` blocks this
/// runtime's only thread until it has.
async fn start(
    server: &FakeOpenCode,
    follow: Follow,
    commit_files: fn(&Path, &str) -> anyhow::Result<Vec<PathBuf>>,
) -> Following {
    start_capped(server, follow, commit_files, BACKFILL_CAP).await
}

/// [`start`], keeping at most `backfill_cap` of a family's earlier calls.
async fn start_capped(
    server: &FakeOpenCode,
    follow: Follow,
    commit_files: fn(&Path, &str) -> anyhow::Result<Vec<PathBuf>>,
    backfill_cap: usize,
) -> Following {
    let state = tempfile::tempdir().unwrap();
    let service_file = state.path().join("service.json");
    server.write_service_file(&service_file);
    let (out_tx, out) = mpsc::channel(64);
    let config = FollowConfig {
        service_file: service_file.clone(),
        limits: LIMITS,
        follow,
        now,
        commit_files,
        backfill_cap,
    };
    tokio::spawn(follow_session(config, out_tx));

    timeout(WAIT, async {
        while server.subscriptions() == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the follower should subscribe");

    Following {
        out,
        service_file,
        _state: state,
    }
}

/// A reporter for `PANE`, and the `Follow` that reads it. Bind the directory first so it
/// outlives the reporter, whose shutdown connects to its socket.
fn reporter() -> (tempfile::TempDir, FakeReporter, Follow) {
    // macOS's `$TMPDIR` pushes socket paths past the 103-byte limit.
    let dir = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
    let paths = channel_paths(dir.path(), PANE).unwrap();
    let reporter = FakeReporter::bind(&paths.socket);
    let (focus_tx, focus_rx) = mpsc::channel::<Focus>(8);
    let channel = PaneChannel {
        pane: PANE.to_owned(),
        paths,
    };
    tokio::spawn(follow_pane(channel, Duration::from_millis(50), focus_tx));
    (dir, reporter, Follow::Pane(focus_rx))
}

fn focus_line(session: Option<&str>, root: Option<&str>, dir: &str) -> String {
    json!({
        "agent": "opencode", "pane": PANE, "sessionId": session, "rootSessionId": root,
        "directory": dir, "pid": std::process::id(), "at": 1, "multiplexer": "rex",
    })
    .to_string()
}

/// The Target a pane's Focus becomes.
fn target(dir: &str, session: Option<&str>, root: Option<&str>) -> Target {
    Target {
        directory: PathBuf::from(dir),
        session: session.zip(root).map(|(id, root)| SessionIds {
            id: id.to_owned(),
            root: root.to_owned(),
        }),
        at: 1,
    }
}

/// The Target of root session `id`, which a manual run chose.
fn chosen(dir: &str, id: &str) -> Target {
    Target {
        at: 0,
        ..target(dir, Some(id), Some(id))
    }
}

/// A `read` call's three live events in `session`.
fn read_call(session: &str, dir: &str, call: &str, created: u64) -> Vec<String> {
    let location = json!({ "directory": dir });
    let data = |fields: serde_json::Value| {
        let mut data = json!({ "sessionID": session, "id": call });
        data.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        data
    };
    [
        ("session.tool.input.started", json!({ "name": "read" })),
        (
            "session.tool.called",
            json!({ "input": { "path": "x.txt" } }),
        ),
        (
            "session.tool.success",
            json!({ "content": [], "metadata": {} }),
        ),
    ]
    .into_iter()
    .zip(created..)
    .map(|((kind, fields), created)| {
        json!({ "created": created, "type": kind, "location": location, "data": data(fields) })
            .to_string()
    })
    .collect()
}

fn session_created(session: &str, parent: Option<&str>, dir: &str) -> String {
    let location = json!({ "directory": dir });
    let mut data = json!({ "sessionID": session, "location": location });
    if let Some(parent) = parent {
        data["parentID"] = json!(parent);
    }
    json!({ "created": 1, "type": "session.created", "location": location, "data": data })
        .to_string()
}

fn push_all(server: &FakeOpenCode, events: &[String]) {
    for event in events {
        server.push(event);
    }
}

async fn next_target(out: &mut mpsc::Receiver<Followed>) -> Target {
    match next_but_connection(out).await {
        Followed::Target(target) => target,
        other => panic!("expected a Target, got {other:?}"),
    }
}

fn routes_for_a_and_b() -> HashMap<String, String> {
    let mut routes = family(
        &FamilyIds {
            root: A,
            child: A_CHILD,
            dir: DIR_A,
        },
        &[],
        None,
    );
    routes.extend(family(
        &FamilyIds {
            root: B,
            child: "ses_b_child",
            dir: DIR_B,
        },
        &[],
        None,
    ));
    routes
}

#[tokio::test]
async fn follows_focus_changes_including_a_subagent() {
    let server = FakeOpenCode::start_with_routes(PASSWORD, b"", routes_for_a_and_b());
    let (_socket_dir, reporter, follow) = reporter();
    let mut run = start(&server, follow, unreadable).await;

    reporter.publish(&focus_line(Some(A), Some(A), DIR_A));
    assert_eq!(
        next_target(&mut run.out).await,
        target(DIR_A, Some(A), Some(A))
    );
    push_all(&server, &read_call(A, DIR_A, "call_a1", 10));
    assert_eq!(
        calls(&activity_until(&mut run.out, "call_a1").await),
        ["call_a1"]
    );

    reporter.publish(&focus_line(Some(A_CHILD), Some(A), DIR_A));
    assert_eq!(
        next_target(&mut run.out).await,
        target(DIR_A, Some(A_CHILD), Some(A))
    );
    push_all(&server, &read_call(B, DIR_B, "call_b1", 20));
    server.push(&session_created(A_CHILD, Some(A), DIR_A));
    push_all(&server, &read_call(A_CHILD, DIR_A, "call_child", 30));
    let child = activity_until(&mut run.out, "call_child").await;
    assert_eq!(calls(&child), ["call_child"]);
    assert!(child.iter().all(|a| a.root_session_id == A));
    let root_fetches = server
        .requests()
        .iter()
        .filter(|target| *target == &format!("/api/session/{A}"))
        .count();
    assert_eq!(root_fetches, 1);

    reporter.publish(&focus_line(Some(B), Some(B), DIR_B));
    assert_eq!(
        next_target(&mut run.out).await,
        target(DIR_B, Some(B), Some(B))
    );
    push_all(&server, &read_call(A, DIR_A, "call_a2", 40));
    push_all(&server, &read_call(B, DIR_B, "call_b2", 50));
    assert_eq!(
        calls(&activity_until(&mut run.out, "call_b2").await),
        ["call_b2"]
    );
}

#[tokio::test]
async fn an_ended_focus_drops_the_session_and_says_the_agent_exited() {
    let server = FakeOpenCode::start_with_routes(PASSWORD, b"", routes_for_a_and_b());
    let (_socket_dir, reporter, follow) = reporter();
    let mut run = start(&server, follow, unreadable).await;
    reporter.publish(&focus_line(Some(A), Some(A), DIR_A));
    next_target(&mut run.out).await;

    let mut ended: serde_json::Value =
        serde_json::from_str(&focus_line(Some(A), Some(A), DIR_A)).unwrap();
    ended["ended"] = json!(true);
    reporter.publish(&ended.to_string());

    assert_eq!(next_target(&mut run.out).await, target(DIR_A, None, None));
    assert_eq!(
        next_but_connection(&mut run.out).await,
        Followed::Exited(Agent::Opencode)
    );
}

#[tokio::test]
async fn folds_the_backfill_before_live_events() {
    let routes = family(
        &FamilyIds {
            root: A,
            child: A_CHILD,
            dir: DIR_A,
        },
        &[settled("call_old", 1)],
        None,
    );
    let server = FakeOpenCode::start_with_routes(PASSWORD, b"", routes);
    let (_socket_dir, reporter, follow) = reporter();
    let mut run = start(&server, follow, unreadable).await;

    reporter.publish(&focus_line(Some(A), Some(A), DIR_A));
    next_target(&mut run.out).await;
    push_all(&server, &read_call(A, DIR_A, "call_live", 10));

    let first = match next_but_connection(&mut run.out).await {
        Followed::Activity(batch) => batch,
        other => panic!("expected Activity, got {other:?}"),
    };
    assert_eq!(calls(&first)[0], "call_old");
    let mut all = first;
    if !all.iter().any(|a| a.call_id == "call_live") {
        all.extend(activity_until(&mut run.out, "call_live").await);
    }
    assert_eq!(calls(&all), ["call_old", "call_live"]);
}

#[tokio::test]
async fn reports_reconnecting_and_recovers_with_a_gap() {
    let server = FakeOpenCode::start(PASSWORD, b"");
    let (_focus_tx, focus_rx) = mpsc::channel::<Focus>(1);
    let mut run = start(&server, Follow::Pane(focus_rx), unreadable).await;
    let connected = Followed::Connection(ConnectionState::Connected {
        version: TESTED_VERSION.to_owned(),
    });

    assert_eq!(next(&mut run.out).await, connected);
    drop(server);
    assert_eq!(
        next(&mut run.out).await,
        Followed::Connection(ConnectionState::Reconnecting)
    );

    let restarted = FakeOpenCode::start(PASSWORD, b"");
    restarted.write_service_file(&run.service_file);
    assert_eq!(
        next(&mut run.out).await,
        Followed::EventsLost(Gap {
            agent: Agent::Opencode,
            from: NOW,
            to: NOW
        })
    );
    assert_eq!(next(&mut run.out).await, connected);
}

#[tokio::test]
async fn home_screen_follows_no_family() {
    let server = FakeOpenCode::start_with_routes(PASSWORD, b"", routes_for_a_and_b());
    let (_socket_dir, reporter, follow) = reporter();
    let mut run = start(&server, follow, unreadable).await;

    reporter.publish(&focus_line(None, None, DIR_A));
    assert_eq!(next_target(&mut run.out).await, target(DIR_A, None, None));
    push_all(&server, &read_call(A, DIR_A, "call_a1", 10));

    assert_no_activity(&mut run.out).await;
}

/// A canonical manual root holding a `project` folder.
fn manual_root() -> (tempfile::TempDir, PathBuf, String) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let project = root.join("project");
    std::fs::create_dir(&project).unwrap();
    let project = project.to_str().unwrap().to_owned();
    (dir, root, project)
}

fn root_list(sessions: &[serde_json::Value]) -> (String, String) {
    (
        "/api/session?parentID=null&limit=100".to_owned(),
        json!({ "data": sessions, "cursor": {} }).to_string(),
    )
}

/// The event of the user sending `text` to `session` at `created`.
fn prompt_event(session: &str, text: &str, created: u64) -> String {
    json!({
        "created": created, "type": "session.inbox.enqueued",
        "data": {
            "inboxID": "msg_1", "sessionID": session, "delivery": "steer",
            "item": { "type": "user", "payload": { "text": text, "files": [] } },
        },
    })
    .to_string()
}

/// The message for one prompt to session `A`, sent `at`, that named `path`.
fn prompts(at: u64, path: &str) -> Followed {
    Followed::Prompts {
        root: A.to_owned(),
        prompts: vec![Prompted {
            at,
            paths: vec![PathBuf::from(path)],
        }],
    }
}

/// Routes for root sessions `A` and `B`, both in `dir`.
fn routes_in(dir: &str) -> HashMap<String, String> {
    [(A, A_CHILD), (B, "ses_b_child")]
        .into_iter()
        .flat_map(|(root, child)| family(&FamilyIds { root, child, dir }, &[], None))
        .collect()
}

#[tokio::test]
async fn a_root_sessions_prompt_names_its_files_and_a_subagents_does_not() {
    let (_dir, _, project) = manual_root();
    std::fs::write(format!("{project}/a.rs"), "").unwrap();
    std::fs::write(format!("{project}/child.rs"), "").unwrap();
    let server = FakeOpenCode::start_with_routes(PASSWORD, b"", routes_in(&project));
    let (_socket_dir, reporter, follow) = reporter();
    let mut run = start(&server, follow, unreadable).await;
    reporter.publish(&focus_line(Some(A), Some(A), &project));
    next_target(&mut run.out).await;

    server.push(&session_created(A_CHILD, Some(A), &project));
    server.push(&prompt_event(A_CHILD, "read @child.rs", 10));
    server.push(&prompt_event(A, "read @missing.rs", 20));
    server.push(&prompt_event(A, "read @a.rs", 30));

    assert_eq!(
        next_but_connection(&mut run.out).await,
        prompts(30, &format!("{project}/a.rs"))
    );
}

#[tokio::test]
async fn a_prompt_sent_before_its_session_shows_follows_the_target() {
    let (_dir, _, project) = manual_root();
    std::fs::write(format!("{project}/a.rs"), "").unwrap();
    let server = FakeOpenCode::start_with_routes(PASSWORD, b"", routes_in(&project));
    let (_socket_dir, reporter, follow) = reporter();
    let mut run = start(&server, follow, unreadable).await;
    reporter.publish(&focus_line(Some(B), Some(B), &project));
    next_target(&mut run.out).await;

    server.push(&prompt_event(A, "read @a.rs", 10));
    // The call's Activity shows the follower has read the prompt before it.
    push_all(&server, &read_call(B, &project, "call_b", 20));
    activity_until(&mut run.out, "call_b").await;
    reporter.publish(&focus_line(Some(A), Some(A), &project));

    assert_eq!(
        next_target(&mut run.out).await,
        target(&project, Some(A), Some(A))
    );
    assert_eq!(
        next_but_connection(&mut run.out).await,
        prompts(10, &format!("{project}/a.rs"))
    );
}

/// The event of the agent finishing `text` in a reply in `session` at `created`.
fn text_ended(session: &str, text: &str, created: u64) -> String {
    json!({
        "created": created, "type": "session.text.ended",
        "data": { "sessionID": session, "assistantMessageID": "msg_1", "ordinal": 0, "text": text },
    })
    .to_string()
}

/// The message for one reply in session `A`, made `at`, that named `line` of `path`.
fn replies(at: u64, path: &str, line: usize) -> Followed {
    Followed::Replies {
        root: A.to_owned(),
        replies: vec![Replied {
            at,
            references: vec![Reference {
                path: PathBuf::from(path),
                line: NonZeroUsize::new(line).unwrap(),
            }],
        }],
    }
}

#[tokio::test]
async fn a_root_sessions_reply_names_its_lines_and_a_subagents_does_not() {
    let (_dir, _, project) = manual_root();
    std::fs::write(format!("{project}/a.rs"), "").unwrap();
    std::fs::create_dir(format!("{project}/folder")).unwrap();
    let server = FakeOpenCode::start_with_routes(PASSWORD, b"", routes_in(&project));
    let (_socket_dir, reporter, follow) = reporter();
    let mut run = start(&server, follow, unreadable).await;
    reporter.publish(&focus_line(Some(A), Some(A), &project));
    next_target(&mut run.out).await;

    server.push(&session_created(A_CHILD, Some(A), &project));
    server.push(&text_ended(A_CHILD, "a.rs:1", 10));
    server.push(&text_ended(A, "folder:2 and missing.rs:2", 20));
    server.push(&text_ended(A, "Look at `a.rs:3`.", 30));

    assert_eq!(
        next_but_connection(&mut run.out).await,
        replies(30, &format!("{project}/a.rs"), 3)
    );
}

#[tokio::test]
async fn a_familys_earlier_replies_follow_its_earlier_calls() {
    let (_dir, _, project) = manual_root();
    std::fs::write(format!("{project}/a.rs"), "").unwrap();
    let mut routes = routes_in(&project);
    let message = json!({
        "type": "assistant", "time": { "created": 7 },
        "content": [{ "type": "text", "text": "see a.rs:3" }, settled("call_old", 8)],
    });
    routes.insert(
        messages_path(A),
        json!({ "data": [message], "cursor": {} }).to_string(),
    );
    let server = FakeOpenCode::start_with_routes(PASSWORD, b"", routes);
    let (_socket_dir, reporter, follow) = reporter();
    let mut run = start(&server, follow, unreadable).await;

    reporter.publish(&focus_line(Some(A), Some(A), &project));
    next_target(&mut run.out).await;

    assert_eq!(
        calls(&activity_until(&mut run.out, "call_old").await),
        ["call_old"]
    );
    assert_eq!(
        next_but_connection(&mut run.out).await,
        replies(7, &format!("{project}/a.rs"), 3)
    );
}

/// The message for turns of session `A` that ended at `ats`.
fn turn_ends(ats: &[u64]) -> Followed {
    Followed::TurnEnds {
        root: A.to_owned(),
        ats: ats.to_vec(),
    }
}

#[tokio::test]
async fn each_end_of_the_root_sessions_turn_is_sent_and_a_subagents_is_not() {
    let server = FakeOpenCode::start_with_routes(PASSWORD, b"", routes_for_a_and_b());
    let (_socket_dir, reporter, follow) = reporter();
    let mut run = start(&server, follow, unreadable).await;
    reporter.publish(&focus_line(Some(A), Some(A), DIR_A));
    next_target(&mut run.out).await;
    // The call's Activity shows the Backfill has been released.
    push_all(&server, &read_call(A, DIR_A, "call_a", 10));
    activity_until(&mut run.out, "call_a").await;

    server.push(&session_created(A_CHILD, Some(A), DIR_A));
    server.push(&turn_ended(A_CHILD, "succeeded", 20));
    server.push(&turn_ended(B, "succeeded", 30));
    for (outcome, at) in [("succeeded", 40), ("failed", 50), ("interrupted", 60)] {
        server.push(&turn_ended(A, outcome, at));

        assert_eq!(next_but_connection(&mut run.out).await, turn_ends(&[at]));
    }
}

#[tokio::test]
async fn a_familys_turn_ends_follow_its_calls() {
    let mut routes = family(
        &FamilyIds {
            root: A,
            child: A_CHILD,
            dir: DIR_A,
        },
        &[settled("call_old", 1)],
        None,
    );
    routes.insert(turn_ends_path(A), turn_ends_page(&[5]));
    let server = FakeOpenCode::start_with_routes(PASSWORD, b"", routes);
    let release = server.hold_route(&messages_path(A));
    let (_socket_dir, reporter, follow) = reporter();
    let mut run = start(&server, follow, unreadable).await;
    reporter.publish(&focus_line(Some(A), Some(A), DIR_A));
    next_target(&mut run.out).await;

    push_all(&server, &read_call(A, DIR_A, "call_live", 10));
    server.push(&turn_ended(A, "succeeded", 20));
    // A prompt goes past the gate, so its message shows the follower has read the turn end.
    server.push(&prompt_event(A, "read @/", 30));
    assert_eq!(next_but_connection(&mut run.out).await, prompts(30, "/"));
    drop(release);

    assert_eq!(
        calls(&activity_until(&mut run.out, "call_live").await),
        ["call_old", "call_live"]
    );
    assert_eq!(next_but_connection(&mut run.out).await, turn_ends(&[5, 20]));
}

#[tokio::test]
async fn manual_run_follows_the_latest_root_under_the_root() {
    let (_dir, root, project) = manual_root();
    let mut routes = family(
        &FamilyIds {
            root: "ses_old",
            child: "ses_old_child",
            dir: &project,
        },
        &[],
        None,
    );
    routes.extend([root_list(&[
        info("ses_new", None, "/elsewhere"),
        info("ses_old", None, &project),
    ])]);
    let server = FakeOpenCode::start_with_routes(PASSWORD, b"", routes);
    let mut run = start(&server, Follow::Under(root), unreadable).await;

    assert_eq!(next_target(&mut run.out).await, chosen(&project, "ses_old"));
}

#[tokio::test]
async fn manual_run_switches_to_a_newly_active_root() {
    let (_dir, root, project) = manual_root();
    let mut routes = family(
        &FamilyIds {
            root: "ses_new",
            child: "ses_new_child",
            dir: &project,
        },
        &[settled("call_new", 10)],
        None,
    );
    routes.extend([root_list(&[])]);
    let server = FakeOpenCode::start_with_routes(PASSWORD, b"", routes);
    let mut run = start(&server, Follow::Under(root), unreadable).await;

    server.push(&session_created("ses_other", None, "/elsewhere"));
    push_all(
        &server,
        &read_call("ses_other", "/elsewhere", "call_other", 5),
    );
    server.push(&session_created("ses_new", None, &project));
    push_all(
        &server,
        &read_call("ses_new", &project, "call_new", 10)[..2],
    );

    assert_eq!(next_target(&mut run.out).await, chosen(&project, "ses_new"));
    assert_eq!(
        calls(&activity_until(&mut run.out, "call_new").await),
        ["call_new"]
    );
}

#[tokio::test]
async fn a_live_shell_read_names_only_the_files_that_exist() {
    let project = tempfile::tempdir().unwrap();
    std::fs::write(project.path().join("here.rs"), "").unwrap();
    let dir = project.path().to_str().unwrap();
    let server = FakeOpenCode::start_with_routes(PASSWORD, b"", routes_in(dir));
    let (_socket_dir, reporter, follow) = reporter();
    let mut run = start(&server, follow, unreadable).await;
    let command = json!({ "input": { "command": "cat here.rs gone.rs" } });

    reporter.publish(&focus_line(Some(A), Some(A), dir));
    next_target(&mut run.out).await;
    for (created, kind, fields) in [
        (10, "session.tool.input.started", json!({ "name": "shell" })),
        (11, "session.tool.called", command),
        (12, "session.tool.success", json!({ "content": [] })),
    ] {
        let mut data = fields;
        data["sessionID"] = json!(A);
        data["id"] = json!("call_cat");
        let location = json!({ "directory": dir });
        let event = json!({ "created": created, "type": kind, "location": location, "data": data });
        server.push(&event.to_string());
    }

    let activity = activity_until(&mut run.out, "call_cat").await;
    let paths: Vec<_> = activity.iter().flat_map(|a| a.paths.clone()).collect();
    assert_eq!(paths, vec![project.path().join("here.rs"); 2]);
}

#[tokio::test]
async fn an_unreadable_commit_asks_for_a_git_rescan() {
    let server = FakeOpenCode::start_with_routes(PASSWORD, b"", routes_for_a_and_b());
    let (_socket_dir, reporter, follow) = reporter();
    let mut run = start(&server, follow, unreadable).await;
    let location = json!({ "directory": DIR_A });
    let event = |created: u64, kind: &str, data: serde_json::Value| {
        let mut data = data;
        data["sessionID"] = json!(A);
        data["id"] = json!("call_commit");
        json!({ "created": created, "type": kind, "location": location, "data": data }).to_string()
    };

    reporter.publish(&focus_line(Some(A), Some(A), DIR_A));
    next_target(&mut run.out).await;
    push_all(
        &server,
        &[
            event(10, "session.tool.input.started", json!({ "name": "shell" })),
            event(
                11,
                "session.tool.called",
                json!({ "input": { "command": "git commit -m x" } }),
            ),
            event(
                12,
                "session.tool.success",
                json!({
                    "content": [{ "type": "text", "text": "[main abc1234] x" }],
                    "metadata": { "status": "completed", "truncated": false, "exit": 0 },
                }),
            ),
        ],
    );

    let commit = activity_until(&mut run.out, "call_commit").await;
    assert!(
        commit
            .iter()
            .any(|a| a.commit.as_deref() == Some("abc1234"))
    );
    assert_eq!(next_but_connection(&mut run.out).await, Followed::GitRescan);
}

#[tokio::test]
async fn a_root_switch_drops_the_superseded_backfill() {
    let mut routes = family(
        &FamilyIds {
            root: A,
            child: A_CHILD,
            dir: DIR_A,
        },
        &[settled("call_a_old", 1)],
        None,
    );
    routes.extend(family(
        &FamilyIds {
            root: B,
            child: "ses_b_child",
            dir: DIR_B,
        },
        &[settled("call_b_old", 2)],
        None,
    ));
    let server = FakeOpenCode::start_with_routes(PASSWORD, b"", routes);
    let release_a = server.hold_route(&messages_path(A));
    let (_socket_dir, reporter, follow) = reporter();
    let mut run = start(&server, follow, unreadable).await;

    reporter.publish(&focus_line(Some(A), Some(A), DIR_A));
    next_target(&mut run.out).await;
    reporter.publish(&focus_line(Some(B), Some(B), DIR_B));
    next_target(&mut run.out).await;
    push_all(&server, &read_call(B, DIR_B, "call_b_live", 10));
    drop(release_a);

    let first = match next_but_connection(&mut run.out).await {
        Followed::Activity(batch) => batch,
        other => panic!("expected Activity, got {other:?}"),
    };
    assert_eq!(calls(&first)[0], "call_b_old");
    let mut all = first;
    if !all.iter().any(|a| a.call_id == "call_b_live") {
        all.extend(activity_until(&mut run.out, "call_b_live").await);
    }
    assert_eq!(calls(&all), ["call_b_old", "call_b_live"]);
    assert_no_activity(&mut run.out).await;
}

#[tokio::test]
async fn a_reconnect_reloads_the_followed_family() {
    let server = FakeOpenCode::start_with_routes(PASSWORD, b"", routes_for_a_and_b());
    let (_socket_dir, reporter, follow) = reporter();
    let mut run = start(&server, follow, unreadable).await;
    reporter.publish(&focus_line(Some(A), Some(A), DIR_A));
    next_target(&mut run.out).await;

    drop(server);
    let family_ids = FamilyIds {
        root: A,
        child: A_CHILD,
        dir: DIR_A,
    };
    let restarted = FakeOpenCode::start_with_routes(
        PASSWORD,
        b"",
        family(&family_ids, &[], Some(&[settled("call_gap", 3)])),
    );
    restarted.write_service_file(&run.service_file);
    while !matches!(next(&mut run.out).await, Followed::EventsLost(_)) {}
    push_all(&restarted, &read_call(A_CHILD, DIR_A, "call_child", 30));

    let activity = activity_until(&mut run.out, "call_child").await;
    assert_eq!(calls(&activity), ["call_gap", "call_child"]);
    assert!(activity.iter().all(|a| a.root_session_id == A));
}

#[tokio::test]
async fn manual_run_follows_the_root_of_a_child_seen_first() {
    let (_dir, root, project) = manual_root();
    let mut routes = family(
        &FamilyIds {
            root: "ses_r2",
            child: "ses_c2",
            dir: &project,
        },
        &[],
        Some(&[]),
    );
    routes.extend([root_list(&[])]);
    let server = FakeOpenCode::start_with_routes(PASSWORD, b"", routes);
    let mut run = start(&server, Follow::Under(root), unreadable).await;

    push_all(&server, &read_call("ses_c2", &project, "call_c2", 10));

    assert_eq!(next_target(&mut run.out).await, chosen(&project, "ses_c2"));
    assert_eq!(next_target(&mut run.out).await, chosen(&project, "ses_r2"));
    let activity = activity_until(&mut run.out, "call_c2").await;
    assert!(activity.iter().all(|a| a.root_session_id == "ses_r2"));
}

#[tokio::test]
async fn a_truncated_backfill_says_so() {
    let routes = family(
        &FamilyIds {
            root: A,
            child: A_CHILD,
            dir: DIR_A,
        },
        &[settled("call_old", 1), settled("call_newer", 2)],
        None,
    );
    let server = FakeOpenCode::start_with_routes(PASSWORD, b"", routes);
    let (_socket_dir, reporter, follow) = reporter();
    let mut run = start_capped(&server, follow, unreadable, 1).await;

    reporter.publish(&focus_line(Some(A), Some(A), DIR_A));
    next_target(&mut run.out).await;

    assert_matches!(
        next_but_connection(&mut run.out).await,
        Followed::Activity(_)
    );
    assert_eq!(
        next_but_connection(&mut run.out).await,
        Followed::Truncated(A.to_owned())
    );
}

#[tokio::test]
async fn a_truncated_backfill_names_the_root_of_a_child_seen_first() {
    let (_dir, root, project) = manual_root();
    let mut routes = family(
        &FamilyIds {
            root: "ses_r2",
            child: "ses_c2",
            dir: &project,
        },
        &[settled("call_old", 1), settled("call_newer", 2)],
        Some(&[]),
    );
    routes.extend([root_list(&[])]);
    let server = FakeOpenCode::start_with_routes(PASSWORD, b"", routes);
    let mut run = start_capped(&server, Follow::Under(root), unreadable, 1).await;

    push_all(&server, &read_call("ses_c2", &project, "call_c2", 10));

    next_target(&mut run.out).await;
    next_target(&mut run.out).await;
    assert_matches!(
        next_but_connection(&mut run.out).await,
        Followed::Activity(_)
    );
    assert_eq!(
        next_but_connection(&mut run.out).await,
        Followed::Truncated("ses_r2".to_owned())
    );
}

#[tokio::test]
async fn manual_run_reports_the_connection_before_listing_roots() {
    let (_dir, root, _project) = manual_root();
    let (list, body) = root_list(&[]);
    let server =
        FakeOpenCode::start_with_routes(PASSWORD, b"", HashMap::from([(list.clone(), body)]));
    let _release = server.hold_route(&list);
    let mut run = start(&server, Follow::Under(root), unreadable).await;

    assert!(matches!(
        next(&mut run.out).await,
        Followed::Connection(ConnectionState::Connected { .. })
    ));
}
