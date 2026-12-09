//! What an agent's follower sends the companion: the session to show, the connection to the
//! agent's service, and the Activity it hears.

use std::path::{Path, PathBuf};

use agent_filetree_core::{Activity, Focus, Gap};
use tokio::sync::mpsc::{self, error::SendError};
use tokio::task::spawn_blocking;

use crate::commits;

/// The most calls a family's history load keeps: [`crate::opencode::fetch_backfill`], or the Claude Code attach.
pub const BACKFILL_CAP: usize = 2_000;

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

/// The session the companion shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub directory: PathBuf,
    /// `None` on the agent's home screen, or once its session has ended.
    pub session: Option<SessionIds>,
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
        }
    }
}

/// What a follower, such as [`crate::opencode::follow_session`], sends.
#[derive(Debug, PartialEq)]
pub enum Followed {
    /// The stream's connection changed.
    Connection(ConnectionState),
    /// The session to show changed, or its directory moved.
    Target(Target),
    /// The followed family's Activity, oldest first, commits resolved.
    Activity(Vec<Activity>),
    /// The stream reconnected; events in the Gap may be lost.
    EventsLost(Gap),
    /// A commit's files could not be read.
    GitRescan,
    /// The followed family's Backfill left its older calls out; holds the root session id.
    Truncated(String),
}

/// Whether the companion hears the agent: `OpenCode`'s service, or the Claude Code session
/// file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectionState {
    /// Subscribed to a service running agent version `version`. The header labels it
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
    }
}
