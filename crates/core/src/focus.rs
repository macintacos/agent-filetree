//! Focus, the session a pane shows.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::Agent;

/// macOS's `sun_path` limit minus its NUL; the reporter and the companion both cut at it.
pub const MAX_SOCKET_PATH_BYTES: usize = 103;

/// Where a pane's reporter publishes its Focus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelPaths {
    pub socket: PathBuf,
    pub state_file: PathBuf,
}

/// Names a pane's socket and state file in `dir` as the agents' reporters do: the pane id
/// made file-safe, or a hash of it when the socket path would pass [`MAX_SOCKET_PATH_BYTES`].
/// `None` when even the hashed socket path is too long. Mirrors `channelPaths` in
/// `plugins/opencode/reporter/channel.ts`; `tests/fixtures/contracts/pane-channels.jsonl`
/// pins both.
#[must_use]
pub fn channel_paths(dir: &Path, pane: &str) -> Option<ChannelPaths> {
    // JavaScript's regex replaces each UTF-16 code unit, so one char may become two `_`.
    let file_safe: String = pane
        .chars()
        .flat_map(|c| {
            let safe = c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-');
            let (keep, count) = if safe { (c, 1) } else { ('_', c.len_utf16()) };
            std::iter::repeat_n(keep, count)
        })
        .collect();
    let fits =
        |name: &str| dir.join(format!("{name}.sock")).as_os_str().len() <= MAX_SOCKET_PATH_BYTES;
    let name = if fits(&file_safe) {
        file_safe
    } else {
        format!("{:x}", Sha256::digest(pane.as_bytes()))[..16].to_owned()
    };

    fits(&name).then(|| ChannelPaths {
        socket: dir.join(format!("{name}.sock")),
        state_file: dir.join(format!("{name}.json")),
    })
}

/// The session a pane shows, as the agent's reporter last saw it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", try_from = "FocusJson")]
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

/// [`Focus`] as it arrives, before the rules serde can't state: ids null together, an
/// absolute directory, a pid kill(2) can probe.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FocusJson {
    agent: Agent,
    pane: String,
    session_id: Option<String>,
    root_session_id: Option<String>,
    directory: PathBuf,
    pid: u32,
    at: u64,
    multiplexer: Multiplexer,
    #[serde(default)]
    source: Option<Source>,
    #[serde(default)]
    transcript_path: Option<PathBuf>,
    #[serde(default)]
    ended: bool,
}

impl TryFrom<FocusJson> for Focus {
    type Error = &'static str;

    fn try_from(json: FocusJson) -> Result<Self, Self::Error> {
        if json.session_id.is_some() != json.root_session_id.is_some() {
            return Err("sessionId and rootSessionId must be null together");
        }
        if !json.directory.is_absolute() {
            return Err("directory must be absolute");
        }
        if json.pid == 0 || i32::try_from(json.pid).is_err() {
            return Err("pid must be between 1 and i32::MAX");
        }

        Ok(Self {
            agent: json.agent,
            pane: json.pane,
            session_id: json.session_id,
            root_session_id: json.root_session_id,
            directory: json.directory,
            pid: json.pid,
            at: json.at,
            multiplexer: json.multiplexer,
            source: json.source,
            transcript_path: json.transcript_path,
            ended: json.ended,
        })
    }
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
