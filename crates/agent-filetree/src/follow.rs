//! The agent-neutral follow seam: what a follower sends the companion, the helpers both
//! followers share, and [`by_agent`], which routes a pane's Focus to the follower of its
//! agent.

use std::path::{Path, PathBuf};

use agent_filetree_core::{Activity, Agent, Focus, Gap, Prompted, Replied};
use futures_util::future::BoxFuture;
use tokio::sync::mpsc::{self, error::SendError};
use tokio::task::{JoinSet, spawn_blocking};

use crate::commits;

/// The most calls a family's history load keeps: [`crate::opencode::fetch_backfill`], or
/// the Claude Code attach.
pub const BACKFILL_CAP: usize = 2_000;

/// How many references the companion lists for a family, so an `OpenCode` Backfill stops looking
/// files up once it has found as many.
pub const REFERENCE_CAP: usize = 200;

/// `target` with its directory canonical, when it resolves: `--root` is canonical, and macOS
/// spells /private/var as /var.
pub async fn canonical(mut target: Target) -> Target {
    if let Ok(canonical) = tokio::fs::canonicalize(&target.directory).await {
        target.directory = canonical;
    }
    target
}

/// Sends `root`'s part of `batch` as `Followed::Activity`, its commits resolved off the loop
/// through `commit_files`, then `Followed::GitRescan` when a commit's files could not be read.
///
/// # Errors
///
/// When `out` is closed.
///
/// # Panics
///
/// Re-raises a panic from `commit_files`.
pub async fn forward(
    out: &mpsc::Sender<Followed>,
    root: &str,
    mut batch: Vec<Activity>,
    commit_files: fn(&Path, &str) -> anyhow::Result<Vec<PathBuf>>,
) -> Result<(), SendError<Followed>> {
    batch.retain(|activity| activity.root_session_id == root);
    if batch.is_empty() {
        return Ok(());
    }

    let resolved = spawn_blocking(move || {
        let gap = commits::resolve(&mut batch, commit_files);
        (batch, gap)
    })
    .await;
    let (batch, gap) = match resolved {
        Ok(resolved) => resolved,
        Err(error) => std::panic::resume_unwind(error.into_panic()),
    };

    out.send(Followed::Activity(batch)).await?;
    if gap.is_some() {
        out.send(Followed::GitRescan).await?;
    }

    Ok(())
}

/// Hands each Focus to the follower of the agent it names. The first Focus, and each that
/// names another agent, aborts the running follower and starts a fresh one through `start`.
/// A follower's panic is re-raised. Returns once `focus` closes.
pub async fn by_agent(
    mut focus: mpsc::Receiver<Focus>,
    mut start: impl FnMut(Agent, mpsc::Receiver<Focus>) -> BoxFuture<'static, ()> + Send,
) {
    let mut running: Option<(Agent, mpsc::Sender<Focus>)> = None;
    let mut follower = JoinSet::new();
    loop {
        let next = tokio::select! {
            next = focus.recv() => next,
            Some(Err(error)) = follower.join_next() => {
                if error.is_panic() {
                    std::panic::resume_unwind(error.into_panic());
                }
                continue;
            }
        };
        let Some(next) = next else { return };

        let sender = match &running {
            Some((agent, sender)) if *agent == next.agent => sender.clone(),
            _ => {
                follower.abort_all();
                let (sender, receiver) = mpsc::channel(16);
                follower.spawn(start(next.agent, receiver));
                running = Some((next.agent, sender.clone()));
                sender
            }
        };
        // A follower that has returned no longer wants Focus.
        let _ = sender.send(next).await;
    }
}

/// The session the companion shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub directory: PathBuf,
    /// `None` on the agent's home screen, or once its session has ended.
    pub session: Option<SessionIds>,
    /// When the agent showed the session, in epoch milliseconds; `0` when the companion chose it
    /// in a manual run.
    pub at: u64,
}

/// A session and the root of its family.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionIds {
    pub id: String,
    pub root: String,
}

impl SessionIds {
    /// A root session, which is its own family's root.
    pub(crate) fn root(root: String) -> Self {
        Self {
            id: root.clone(),
            root,
        }
    }
}

impl From<Focus> for Target {
    fn from(focus: Focus) -> Self {
        let session = focus
            .session_id
            .zip(focus.root_session_id)
            .filter(|_| !focus.ended)
            .map(|(id, root)| SessionIds { id, root });

        Self {
            directory: focus.directory,
            session,
            at: focus.at,
        }
    }
}

/// What a follower, [`crate::opencode::follow_session`] or
/// [`crate::claude::follower::follow_session`], sends.
#[derive(Debug, PartialEq)]
pub enum Followed {
    /// The follower's connection state changed.
    Connection(ConnectionState),
    /// The session to show changed, or its directory moved.
    Target(Target),
    /// The agent exited; its session, if it had one, is no longer shown.
    Exited(Agent),
    /// The followed family's Activity, oldest first, commits resolved.
    Activity(Vec<Activity>),
    /// The stream reconnected; events in the Gap may be lost.
    EventsLost(Gap),
    /// The followed family's turns ended at each of `ats`, epoch ms, in file order; the calls
    /// still running then sent no end record.
    TurnEnds { root: String, ats: Vec<u64> },
    /// The files the user's prompts to the root session named with `@`, one entry per prompt
    /// that named any; a subagent's prompts are the agent's, so they never count.
    Prompts {
        root: String,
        prompts: Vec<Prompted>,
    },
    /// The lines the root session's replies named as `file:line`, one entry per reply that named
    /// any; a subagent's reply goes to the agent, so it never counts.
    Replies { root: String, replies: Vec<Replied> },
    /// A commit's files could not be read.
    GitRescan,
    /// The followed family's history load, `OpenCode`'s Backfill or Claude Code's attach,
    /// left older calls out; holds the root session id.
    Truncated(String),
}

/// Whether the companion hears the agent: `OpenCode`'s service, or the Claude Code session
/// file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectionState {
    /// Subscribed to a service running agent version `version`. The title row labels it
    /// `OpenCode` and warns unless it is [`crate::opencode::TESTED_VERSION`].
    Connected { version: String },
    /// `OpenCode`: the service file names a service, but its stream is down; retrying.
    Reconnecting,
    /// `OpenCode`: no readable service file; retrying.
    NoService,
    /// Claude Code: reading the followed session's file.
    Tailing,
    /// Claude Code: no session is open, or its session file doesn't exist yet; checking again.
    NoSessionFile,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn focus(ended: bool) -> Focus {
        let mut focus: Focus = serde_json::from_str(
            r#"{"agent":"claude-code","pane":"block:1","sessionId":"s1","rootSessionId":"s1","directory":"/work/repo","pid":1,"at":1,"multiplexer":"rex"}"#,
        )
        .unwrap();
        focus.ended = ended;
        focus
    }

    #[test]
    fn an_ended_focus_has_no_session() {
        let target = Target::from(focus(true));

        assert_eq!(target.session, None);
        assert_eq!(target.directory, PathBuf::from("/work/repo"));
    }

    #[test]
    fn a_live_focus_keeps_its_session() {
        let target = Target::from(focus(false));

        assert_eq!(target.session, Some(SessionIds::root("s1".to_owned())));
        assert_eq!(target.at, 1);
    }

    fn focus_of(agent: &str, session: &str) -> Focus {
        serde_json::from_value(serde_json::json!({
            "agent": agent, "pane": "block:1", "sessionId": session, "rootSessionId": session,
            "directory": "/work/repo", "pid": 1, "at": 1, "multiplexer": "rex",
        }))
        .unwrap()
    }

    #[tokio::test]
    async fn focus_for_another_agent_restarts_the_follower() {
        use futures_util::future::FutureExt;

        let (focus_tx, focus_rx) = mpsc::channel(4);
        let (started_tx, mut started) = mpsc::channel(8);
        let (heard_tx, mut heard) = mpsc::channel(8);
        let start = move |agent: Agent, mut focus: mpsc::Receiver<Focus>| {
            let (sentinel, alive) = mpsc::channel::<()>(1);
            started_tx.try_send((agent, alive)).unwrap();
            let heard = heard_tx.clone();
            async move {
                let _sentinel = sentinel;
                while let Some(focus) = focus.recv().await {
                    heard.send((agent, focus.session_id)).await.unwrap();
                }
                std::future::pending::<()>().await;
            }
            .boxed()
        };
        let routing = tokio::spawn(by_agent(focus_rx, start));

        focus_tx.send(focus_of("opencode", "o1")).await.unwrap();
        let (agent, mut opencode_alive) = started.recv().await.unwrap();
        assert_eq!(agent, Agent::Opencode);
        assert_eq!(
            heard.recv().await.unwrap(),
            (Agent::Opencode, Some("o1".into()))
        );

        focus_tx.send(focus_of("opencode", "o2")).await.unwrap();
        assert_eq!(
            heard.recv().await.unwrap(),
            (Agent::Opencode, Some("o2".into()))
        );
        assert!(started.try_recv().is_err());

        focus_tx.send(focus_of("claude-code", "c1")).await.unwrap();
        assert_eq!(opencode_alive.recv().await, None);
        assert_eq!(started.recv().await.unwrap().0, Agent::ClaudeCode);
        assert_eq!(
            heard.recv().await.unwrap(),
            (Agent::ClaudeCode, Some("c1".into()))
        );

        drop(focus_tx);
        routing.await.unwrap();
    }

    #[tokio::test]
    async fn a_follower_panic_reaches_the_router() {
        use futures_util::future::FutureExt;

        let (focus_tx, focus_rx) = mpsc::channel(4);
        let start = |_: Agent, _: mpsc::Receiver<Focus>| async { panic!("follower") }.boxed();
        let routing = tokio::spawn(by_agent(focus_rx, start));

        focus_tx.send(focus_of("opencode", "o1")).await.unwrap();

        assert!(routing.await.unwrap_err().is_panic());
    }
}
