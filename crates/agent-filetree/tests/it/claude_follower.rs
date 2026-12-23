use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use agent_filetree::claude::follower::{FollowConfig, follow_session};
use agent_filetree::claude::{SessionId, append};
use agent_filetree::follow::{BACKFILL_CAP, ConnectionState, Followed, SessionIds, Target};
use agent_filetree_core::{
    Activity, Agent, Badge, Focus, GitAction, Kind, Multiplexer, Phase, Prompted, Reference,
    Replied, SessionLine, Store, TurnEnded, WriteKind,
};
use tokio::sync::mpsc;

use crate::support::{WAIT, activity_until, assert_no_activity, calls, next, next_but_connection};

const A: &str = "sess-a";
const B: &str = "sess-b";
const DIR: &str = "/w";
const POLL: Duration = Duration::from_millis(10);

fn unreadable(_: &Path, _: &str) -> anyhow::Result<Vec<PathBuf>> {
    anyhow::bail!("unreadable commit")
}

struct Following {
    sessions: tempfile::TempDir,
    focus: mpsc::Sender<Focus>,
    out: mpsc::Receiver<Followed>,
}

impl Following {
    fn append(&self, session: &str, activities: &[Activity]) {
        let id = SessionId::try_from(session.to_owned()).unwrap();
        let lines: Vec<SessionLine> = activities.iter().cloned().map(SessionLine::from).collect();
        append(self.sessions.path(), &id, &lines).unwrap();
    }

    async fn focus(&self, session: Option<&str>) {
        self.focus.send(focus(session)).await.unwrap();
    }

    /// Sends the Focus Claude Code sends when `session` ends.
    async fn end(&self, session: &str) {
        let ended = Focus {
            ended: true,
            ..focus(Some(session))
        };
        self.focus.send(ended).await.unwrap();
    }

    /// Focuses `session` and takes its `Target`.
    async fn attach(&mut self, session: &str) {
        self.focus(Some(session)).await;
        assert_eq!(
            next_but_connection(&mut self.out).await,
            Followed::Target(target(Some(session)))
        );
    }
}

fn start(
    poll: Duration,
    commit_files: fn(&Path, &str) -> anyhow::Result<Vec<PathBuf>>,
    backfill_cap: usize,
) -> Following {
    let sessions = tempfile::tempdir().unwrap();
    let (focus, focus_rx) = mpsc::channel(8);
    let (out_tx, out) = mpsc::channel(64);
    let config = FollowConfig {
        sessions_dir: sessions.path().to_owned(),
        focus: focus_rx,
        poll,
        commit_files,
        backfill_cap,
    };
    tokio::spawn(follow_session(config, out_tx));

    Following {
        sessions,
        focus,
        out,
    }
}

fn focus(session: Option<&str>) -> Focus {
    Focus {
        agent: Agent::ClaudeCode,
        pane: "block:1".to_owned(),
        session_id: session.map(str::to_owned),
        root_session_id: session.map(str::to_owned),
        directory: PathBuf::from(DIR),
        pid: std::process::id(),
        at: 1,
        multiplexer: Multiplexer::Rex,
        source: None,
        transcript_path: None,
        ended: false,
    }
}

fn target(session: Option<&str>) -> Target {
    Target {
        directory: PathBuf::from(DIR),
        session: session.map(|id| SessionIds {
            id: id.to_owned(),
            root: id.to_owned(),
        }),
        at: 1,
    }
}

fn record(session: &str, call: &str, phase: Phase, at: u64) -> Activity {
    Activity {
        agent: Agent::ClaudeCode,
        session_id: session.into(),
        root_session_id: session.into(),
        parent_session_id: None,
        agent_id: None,
        agent_type: None,
        call_id: call.into(),
        tool: "Read".into(),
        kind: Kind::Read,
        write_kind: None,
        git_action: None,
        commit: None,
        paths: vec![PathBuf::from("/w/a.rs")],
        location: PathBuf::from(DIR),
        commands: vec![],
        phase,
        reason: None,
        error: None,
        truncated: None,
        at,
    }
}

fn edit(session: &str, call: &str, phase: Phase, at: u64) -> Activity {
    Activity {
        tool: "Edit".into(),
        kind: Kind::Write,
        write_kind: Some(WriteKind::Modified),
        ..record(session, call, phase, at)
    }
}

fn commit(at: u64) -> Activity {
    Activity {
        tool: "Bash".into(),
        kind: Kind::Shell,
        git_action: Some(GitAction::Commit),
        commit: Some("abc1234".into()),
        paths: vec![],
        ..record(A, "call_commit", Phase::Succeeded, at)
    }
}

/// The next message that is an Activity batch.
async fn next_batch(out: &mut mpsc::Receiver<Followed>) -> Vec<Activity> {
    match next_but_connection(out).await {
        Followed::Activity(batch) => batch,
        other => panic!("expected Activity, got {other:?}"),
    }
}

#[tokio::test]
async fn follows_the_focused_session_file_and_tails_new_lines() {
    let mut following = start(POLL, unreadable, BACKFILL_CAP);
    following.append(A, &[record(A, "c1", Phase::Succeeded, 10)]);

    following.focus(Some(A)).await;

    assert_eq!(
        next(&mut following.out).await,
        Followed::Target(target(Some(A)))
    );
    assert_eq!(
        next(&mut following.out).await,
        Followed::Connection(ConnectionState::Tailing)
    );
    assert_eq!(calls(&next_batch(&mut following.out).await), ["c1"]);
    following.append(A, &[record(A, "c2", Phase::Succeeded, 20)]);
    assert_eq!(calls(&next_batch(&mut following.out).await), ["c2"]);
}

#[tokio::test]
async fn reports_whether_the_session_file_exists() {
    let mut following = start(POLL, unreadable, BACKFILL_CAP);

    following.focus(Some(A)).await;

    assert_eq!(
        next(&mut following.out).await,
        Followed::Target(target(Some(A)))
    );
    assert_eq!(
        next(&mut following.out).await,
        Followed::Connection(ConnectionState::NoSessionFile)
    );
    following.append(A, &[record(A, "c1", Phase::Succeeded, 10)]);
    assert_eq!(
        next(&mut following.out).await,
        Followed::Connection(ConnectionState::Tailing)
    );
    assert_eq!(calls(&next_batch(&mut following.out).await), ["c1"]);
}

#[tokio::test]
async fn switches_when_the_focus_moves_and_stops_when_it_ends() {
    let mut following = start(POLL, unreadable, BACKFILL_CAP);
    following.append(A, &[record(A, "a1", Phase::Succeeded, 10)]);
    following.append(B, &[record(B, "b1", Phase::Succeeded, 20)]);
    following.attach(A).await;
    activity_until(&mut following.out, "a1").await;

    following.focus(Some(B)).await;

    assert_eq!(
        next_but_connection(&mut following.out).await,
        Followed::Target(target(Some(B)))
    );
    assert_eq!(calls(&next_batch(&mut following.out).await), ["b1"]);
    following.append(A, &[record(A, "a2", Phase::Succeeded, 30)]);
    assert_no_activity(&mut following.out).await;

    following.end(B).await;

    assert_eq!(
        next(&mut following.out).await,
        Followed::Target(target(None))
    );
    assert_eq!(
        next(&mut following.out).await,
        Followed::Exited(Agent::ClaudeCode)
    );
    assert_eq!(
        next(&mut following.out).await,
        Followed::Connection(ConnectionState::NoSessionFile)
    );
}

#[tokio::test]
async fn resolves_a_bash_commit_off_the_loop() {
    let mut following = start(
        POLL,
        |_, _| Ok(vec![PathBuf::from("/w/committed.rs")]),
        BACKFILL_CAP,
    );
    following.append(A, &[commit(10)]);

    following.attach(A).await;

    let batch = activity_until(&mut following.out, "call_commit").await;
    assert_eq!(batch[0].paths, [PathBuf::from("/w/committed.rs")]);
}

#[tokio::test]
async fn an_unreadable_commit_asks_for_a_git_rescan() {
    let mut following = start(POLL, unreadable, BACKFILL_CAP);
    following.append(A, &[commit(10)]);

    following.attach(A).await;

    activity_until(&mut following.out, "call_commit").await;
    assert_eq!(
        next_but_connection(&mut following.out).await,
        Followed::GitRescan
    );
}

#[tokio::test]
async fn attaching_folds_the_newest_calls_and_marks_the_family_truncated() {
    let mut following = start(POLL, unreadable, 3);
    for (call, at) in [("c1", 10), ("c2", 20), ("c3", 30), ("c4", 40), ("c5", 50)] {
        following.append(
            A,
            &[
                record(A, call, Phase::Started, at),
                record(A, call, Phase::Succeeded, at + 1),
            ],
        );
    }

    following.attach(A).await;

    let first = next_batch(&mut following.out).await;
    assert_eq!(calls(&first), ["c3", "c4", "c5"]);
    assert_eq!(first.len(), 6);
    assert_eq!(
        next_but_connection(&mut following.out).await,
        Followed::Truncated(A.to_owned())
    );
    following.append(
        A,
        &[
            record(A, "c6", Phase::Started, 60),
            record(A, "c6", Phase::Succeeded, 61),
        ],
    );
    assert_eq!(next_batch(&mut following.out).await.len(), 2);
}

#[tokio::test]
async fn rereads_a_session_file_rewritten_shorter() {
    let mut following = start(POLL, unreadable, BACKFILL_CAP);
    for at in 1..=5 {
        following.append(A, &[record(A, "old", Phase::Succeeded, at)]);
    }
    following.attach(A).await;
    activity_until(&mut following.out, "old").await;

    let mut short = serde_json::to_vec(&record(A, "short", Phase::Succeeded, 15)).unwrap();
    short.push(b'\n');
    std::fs::write(following.sessions.path().join(format!("{A}.jsonl")), short).unwrap();
    following.append(A, &[record(A, "new", Phase::Succeeded, 20)]);

    let reread = activity_until(&mut following.out, "new").await;
    assert_eq!(calls(&reread).last(), Some(&"new"));
}

#[tokio::test]
async fn interleaved_calls_fold_to_the_in_order_feed_and_badges() {
    let mut following = start(POLL, unreadable, BACKFILL_CAP);
    let first = [
        edit(A, "A", Phase::Started, 10),
        record(A, "B", Phase::Started, 20),
        record(A, "B", Phase::Succeeded, 40),
    ];
    let second = [
        edit(A, "A", Phase::Succeeded, 30),
        edit(A, "A", Phase::Succeeded, 30),
    ];
    following.append(A, &first);
    following.attach(A).await;
    let mut received = activity_until(&mut following.out, "B").await;
    following.append(A, &second);
    received.extend(activity_until(&mut following.out, "A").await);

    let mut arrived = Store::default();
    for activity in &received {
        arrived.apply(activity);
    }
    let mut in_order = Store::default();
    let mut sorted: Vec<Activity> = first.into_iter().chain(second).collect();
    sorted.sort_by_key(|activity| activity.at);
    for activity in &sorted {
        in_order.apply(activity);
    }

    let arrived = arrived.family(A).unwrap();
    let in_order = in_order.family(A).unwrap();
    let feed = |family: &agent_filetree_core::Family| {
        family
            .feed
            .iter()
            .map(|line| (line.call_id.clone(), line.outcome.clone(), line.at))
            .collect::<Vec<_>>()
    };
    assert_eq!(feed(arrived), feed(in_order));
    assert_eq!(arrived.badges, in_order.badges);
    assert_eq!(arrived.badges[Path::new("/w/a.rs")].badge, Badge::Edited);
}

#[tokio::test]
#[ignore = "live: needs the guarded Claude Code turn that mise run test claude runs"]
async fn a_live_claude_code_denial_reaches_the_companion() {
    let var = |name| std::env::var(name).expect("run it through mise run test claude");
    let (state, session) = (
        var("AGENT_FILETREE_CLAUDE_STATE_HOME"),
        var("AGENT_FILETREE_CLAUDE_SESSION"),
    );
    let (focus_tx, focus_rx) = mpsc::channel(8);
    let (out_tx, mut out) = mpsc::channel(64);
    tokio::spawn(follow_session(
        FollowConfig {
            sessions_dir: agent_filetree::claude::sessions_dir(Path::new(&state)),
            focus: focus_rx,
            poll: POLL,
            commit_files: unreadable,
            backfill_cap: BACKFILL_CAP,
        },
        out_tx,
    ));

    focus_tx.send(focus(Some(&session))).await.unwrap();

    let denial = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if let Some(Followed::Activity(batch)) = out.recv().await
                && let Some(denial) = batch.into_iter().find(|a| a.phase == Phase::Denied)
            {
                break denial;
            }
        }
    })
    .await
    .expect("no denied Activity within 30 s");
    let reason = denial.reason.unwrap_or_default();
    assert!(
        reason.starts_with("agent-filetree: ") && reason.contains("is guarded"),
        "{reason}"
    );
}

#[tokio::test]
async fn a_hook_appending_meanwhile_is_never_stalled() {
    let mut following = start(Duration::from_millis(1), unreadable, BACKFILL_CAP);
    following.append(A, &[record(A, "c0", Phase::Started, 0)]);
    following.attach(A).await;
    let dir = following.sessions.path().to_owned();

    let hook = tokio::task::spawn_blocking(move || {
        let id = SessionId::try_from(A.to_owned()).unwrap();
        let begun = Instant::now();
        for at in 1..=500 {
            let call = format!("c{at}");
            append(&dir, &id, &[record(A, &call, Phase::Succeeded, at).into()]).unwrap();
        }
        begun.elapsed()
    });

    let mut lines = 0;
    while lines < 501 {
        lines += next_batch(&mut following.out).await.len();
    }
    assert!(hook.await.unwrap() < WAIT);
    assert_eq!(lines, 501);
}

#[tokio::test]
async fn an_attach_sends_every_prompts_files_then_every_replys_lines_after_the_turn_ends() {
    let mut following = start(POLL, unreadable, 1);
    let prompted = |at, path: &str| Prompted {
        at,
        paths: vec![PathBuf::from(path)],
    };
    let replied = |at, path: &str| Replied {
        at,
        references: vec![Reference {
            path: PathBuf::from(path),
            line: NonZeroUsize::MIN,
        }],
    };
    let id = SessionId::try_from(A.to_owned()).unwrap();
    let lines = [
        TurnEnded { at: 10 }.into(),
        prompted(10, "/w/a.rs").into(),
        record(A, "c1", Phase::Succeeded, 11).into(),
        replied(11, "/w/c.rs").into(),
        record(A, "c2", Phase::Succeeded, 12).into(),
        prompted(20, "/w/b.rs").into(),
        replied(21, "/w/d.rs").into(),
    ];
    append(following.sessions.path(), &id, &lines).unwrap();

    following.attach(A).await;

    assert_eq!(calls(&next_batch(&mut following.out).await), ["c2"]);
    assert_eq!(
        next_but_connection(&mut following.out).await,
        Followed::TurnEnds {
            root: A.to_owned(),
            ats: vec![10]
        }
    );
    assert_eq!(
        next_but_connection(&mut following.out).await,
        Followed::Prompts {
            root: A.to_owned(),
            prompts: vec![prompted(10, "/w/a.rs"), prompted(20, "/w/b.rs")],
        }
    );
    assert_eq!(
        next_but_connection(&mut following.out).await,
        Followed::Replies {
            root: A.to_owned(),
            replies: vec![replied(11, "/w/c.rs"), replied(21, "/w/d.rs")],
        }
    );
}

#[tokio::test]
async fn a_turn_end_follows_its_batchs_activity() {
    let mut following = start(POLL, unreadable, BACKFILL_CAP);
    let started = record(A, "c1", Phase::Started, 10);
    following.append(A, std::slice::from_ref(&started));
    let id = SessionId::try_from(A.to_owned()).unwrap();
    let ends = [TurnEnded { at: 20 }.into(), TurnEnded { at: 30 }.into()];
    append(following.sessions.path(), &id, &ends).unwrap();

    following.attach(A).await;

    assert_eq!(next_batch(&mut following.out).await, [started]);
    assert_eq!(
        next_but_connection(&mut following.out).await,
        Followed::TurnEnds {
            root: A.to_owned(),
            ats: vec![20, 30]
        }
    );
}

#[tokio::test]
async fn a_line_shows_when_it_is_written_not_at_the_next_poll() {
    let mut following = start(Duration::from_hours(1), unreadable, BACKFILL_CAP);
    following.attach(A).await;
    following.append(A, &[edit(A, "first", Phase::Succeeded, 1)]);
    activity_until(&mut following.out, "first").await;

    following.append(A, &[edit(A, "second", Phase::Succeeded, 2)]);

    activity_until(&mut following.out, "second").await;
}
