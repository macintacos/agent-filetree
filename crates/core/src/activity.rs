use std::path::PathBuf;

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
    pub session_id: String,
    pub root_session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_type: Option<String>,
    pub call_id: String,
    pub tool: String,
    pub kind: Kind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub write_kind: Option<WriteKind>,
    /// The git subcommand as git spells it, such as `commit` or `push`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_action: Option<String>,
    /// Absolute paths the call touches.
    pub paths: Vec<PathBuf>,
    /// The directory the call's relative paths resolve against.
    pub location: PathBuf,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<String>,
    pub phase: Phase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
    /// When the phase happened, in epoch milliseconds.
    pub at: u64,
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

/// How a write changed its paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WriteKind {
    Created,
    Modified,
    Deleted,
    Moved,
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

/// Events between `from` and `to` (epoch ms) may have been lost, so the tree must rescan git.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gap {
    pub agent: Agent,
    pub from: u64,
    pub to: u64,
}
