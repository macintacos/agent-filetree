//! Activity, one phase of one tool call, and Gap, the signal that events between two times may
//! have been lost or a commit's files could not be read; and `TurnEnded`, the signal that a
//! session's turn ended, so a call it still ran then is taken as refused or interrupted; and
//! `Prompted`, the files a prompt named; and `Replied`, the lines a reply named; and
//! `SessionLine`, one line of a session file.

use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The coding agent an event came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Agent {
    Opencode,
    ClaudeCode,
}

/// One phase of one tool call, normalized from an agent's own events.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Activity {
    pub agent: Agent,
    /// The session the call ran in. `OpenCode` gives a subagent its own session; for a Claude Code
    /// subagent this is `<root_session_id>/<agent_id>`.
    pub session_id: String,
    /// The root of the session family; subagent activity rolls up here.
    pub root_session_id: String,
    /// The session that started this one, when the agent reports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<String>,
    /// The subagent that made the call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    /// The type of the subagent that made the call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_type: Option<String>,
    /// The agent's tool-call id, shared by every phase of one call.
    pub call_id: String,
    /// The agent's own tool name, not normalized: `read`, `glob` from `OpenCode`; `Read`, `Bash`
    /// from Claude Code.
    pub tool: String,
    pub kind: Kind,
    /// How a write changed its paths, when the agent reports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub write_kind: Option<WriteKind>,
    /// The git or `gh` subcommand a shell call ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_action: Option<GitAction>,
    /// The SHA a `commit` git action printed; `None` when the SHA or the directory it ran in is
    /// unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// Absolute paths the call touches; see [`Activity::ends_started_deletes`] for a delete with
    /// none.
    pub paths: Vec<PathBuf>,
    /// The directory the call's relative paths resolve against. For a shell call's git action,
    /// the directory git ran in; for every other shell Activity, the directory the call ran in,
    /// except that a finished call whose `cd` moved the agent names where it left the agent.
    pub location: PathBuf,
    /// The sub-commands of a shell call's line, each as the agent wrote it, then each heredoc it
    /// opens, down to its closing tag.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<String>,
    pub phase: Phase,
    /// Why the agent denied or failed the call, as it reports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The error the call failed with: the agent's own, which for Claude Code is cut to its first
    /// line when the rest can hold output, or `Exit code <n>` for a shell command `OpenCode`
    /// reports as a success.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
    /// When the phase happened, in epoch milliseconds.
    pub at: u64,
}

impl Activity {
    /// The directory to rescan after this call: a shell call that ran may have written anywhere
    /// under its location, so the tree rescans it. Every Activity of one shell call carries its
    /// `commands`, so they share the rescan: consumers rescan each directory once per `call_id`.
    #[must_use]
    pub fn rescan_dir(&self) -> Option<&Path> {
        let ran = matches!(self.phase, Phase::Succeeded | Phase::Failed);

        (ran && !self.commands.is_empty()).then_some(self.location.as_path())
    }

    /// Whether this says that the deletes its call started happened: a succeeded delete that names
    /// no path. A command such as `rm *.log` names its files only while they exist, and `rm a; ls`
    /// deletes one that only the disk can prove gone.
    #[must_use]
    pub fn ends_started_deletes(&self) -> bool {
        self.phase == Phase::Succeeded
            && self.write_kind == Some(WriteKind::Deleted)
            && self.paths.is_empty()
    }
}

/// What a tool call does to the tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Read,
    Write,
    Search,
    Shell,
    Git,
    Other,
}

impl Kind {
    /// Every kind, in declaration order.
    pub const ALL: [Self; 6] = [
        Self::Read,
        Self::Write,
        Self::Search,
        Self::Shell,
        Self::Git,
        Self::Other,
    ];
}

/// How a write changed its paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WriteKind {
    Created,
    Modified,
    Deleted,
    /// `paths` holds the source, then the destination.
    Moved,
}

/// A git or `gh` subcommand, spelled on the wire as the tool spells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GitAction {
    Commit,
    Push,
    Switch,
    Checkout,
    #[serde(rename = "pr create")]
    PrCreate,
    #[serde(rename = "pr merge")]
    PrMerge,
}

/// Where a tool call stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Started,
    Succeeded,
    Failed,
    Denied,
}

/// Events between `from` and `to` (epoch ms) may have been lost, or a commit's files could not be
/// read, so the tree must rescan git.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gap {
    pub agent: Agent,
    pub from: u64,
    pub to: u64,
}

/// A session's turn ended: a call it still ran then is taken as refused or interrupted, though a
/// late end record still wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnEnded {
    /// When, in epoch milliseconds.
    #[serde(rename = "turnEndedAt")]
    pub at: u64,
}

/// The files a prompt of the root session named with `@`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prompted {
    /// When the user sent it, in epoch milliseconds.
    #[serde(rename = "promptedAt")]
    pub at: u64,
    /// Absolute paths that existed then, in the order the prompt names them.
    pub paths: Vec<PathBuf>,
}

/// A line of a file a reply named as `file:line`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Reference {
    /// Absolute.
    pub path: PathBuf,
    /// Counted from 1.
    pub line: NonZeroUsize,
}

/// The references in a reply of the root session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Replied {
    /// When, in epoch milliseconds.
    #[serde(rename = "repliedAt")]
    pub at: u64,
    /// To files that existed then, in the order the reply names them.
    pub references: Vec<Reference>,
}

/// One line of a session file. Untagged: a line is a turn end exactly when it carries
/// `turnEndedAt`, a prompt's files exactly when it carries `promptedAt`, and a reply's
/// references exactly when it carries `repliedAt`; no Activity has any of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SessionLine {
    Activity(Box<Activity>),
    TurnEnded(TurnEnded),
    Prompted(Prompted),
    Replied(Replied),
}

impl From<Activity> for SessionLine {
    fn from(activity: Activity) -> Self {
        Self::Activity(Box::new(activity))
    }
}

impl From<TurnEnded> for SessionLine {
    fn from(end: TurnEnded) -> Self {
        Self::TurnEnded(end)
    }
}

impl From<Prompted> for SessionLine {
    fn from(prompted: Prompted) -> Self {
        Self::Prompted(prompted)
    }
}

impl From<Replied> for SessionLine {
    fn from(replied: Replied) -> Self {
        Self::Replied(replied)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The kind declared after `kind`. A new variant stops this compiling until it is placed.
    fn next(kind: Kind) -> Option<Kind> {
        match kind {
            Kind::Read => Some(Kind::Write),
            Kind::Write => Some(Kind::Search),
            Kind::Search => Some(Kind::Shell),
            Kind::Shell => Some(Kind::Git),
            Kind::Git => Some(Kind::Other),
            Kind::Other => None,
        }
    }

    #[test]
    fn all_lists_every_kind() {
        let declared: Vec<Kind> =
            std::iter::successors(Some(Kind::Read), |&kind| next(kind)).collect();

        assert_eq!(Kind::ALL.as_slice(), declared);
    }
}
