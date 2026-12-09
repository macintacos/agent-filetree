//! What an agent's follower sends the companion: the session to show, the connection to the
//! agent's service, and the Activity it hears.

use std::path::PathBuf;

use agent_filetree_core::{Activity, Focus, Gap};

/// The session the companion shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub directory: PathBuf,
    /// `None` on the agent's home screen.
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
        Self {
            directory: focus.directory,
            session: focus
                .session_id
                .zip(focus.root_session_id)
                .map(|(id, root)| SessionIds { id, root }),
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

/// Whether the companion hears the agent's service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectionState {
    /// Subscribed to a service running agent version `version`. The header labels it
    /// `OpenCode` and warns unless it is [`crate::opencode::TESTED_VERSION`].
    Connected { version: String },
    /// The service file names a service, but its stream is down; retrying.
    Reconnecting,
    /// No readable service file; retrying.
    NoService,
}
