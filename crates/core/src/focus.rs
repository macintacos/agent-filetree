//! Focus, the session a pane shows.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::Agent;

/// The session a pane shows, as the agent's reporter last saw it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Focus {
    pub agent: Agent,
    /// The multiplexer's pane id; under Rex, a block id such as `block:…`.
    pub pane: String,
    /// The open session, `null` on the agent's home screen.
    pub session_id: Option<String>,
    /// `null` whenever `session_id` is.
    pub root_session_id: Option<String>,
    /// The session's working directory.
    pub directory: PathBuf,
    /// The process id of the agent's UI.
    pub pid: u32,
    /// When the reporter wrote the record, in epoch milliseconds.
    pub at: u64,
    pub multiplexer: Multiplexer,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    /// Claude Code's transcript file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript_path: Option<PathBuf>,
    /// Set on the last record, once the agent exits.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ended: bool,
}

/// The terminal multiplexer the pane lives in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Multiplexer {
    Rex,
    Tmux,
    Herdr,
    None,
}

/// Why Claude Code started the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Startup,
    Resume,
    Clear,
    Compact,
}
