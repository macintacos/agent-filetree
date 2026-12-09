//! Maps one Claude Code hook payload to Activity through each event module's handlers, and
//! appends it to the session's file.

mod tool;

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use agent_filetree_core::Activity;
use anyhow::Context;
use serde::Deserialize;
use serde_json::Value;

use super::{Opened, SessionId};

/// The fields of a Claude Code hook payload the handlers read; the rest are ignored.
#[derive(Debug, Clone, Deserialize)]
pub struct Payload {
    pub hook_event_name: String,
    pub session_id: SessionId,
    pub cwd: PathBuf,
    /// Tool events only.
    pub tool_name: Option<String>,
    /// Tool events only.
    pub tool_use_id: Option<String>,
    #[serde(default)]
    pub tool_input: Value,
    /// The tool's result; `PostToolUse` only.
    #[serde(default)]
    pub tool_response: Value,
    /// The failure; `PostToolUseFailure` only.
    pub error: Option<String>,
    /// Set only on a subagent's calls, which share the root's `session_id`.
    pub agent_id: Option<String>,
    /// Set only on a subagent's calls, which share the root's `session_id`.
    pub agent_type: Option<String>,
}

/// One event's mapping, registered by the module that owns the event.
#[derive(Debug)]
struct Handler {
    /// The `hook_event_name` it handles.
    event: &'static str,
    /// Maps a payload stamped `at` (epoch ms) to Activity; does no I/O.
    map: fn(&Payload, u64) -> Vec<Activity>,
}

/// Every event module's handlers; a module registers by adding its slice here.
const MODULES: &[&[Handler]] = &[tool::HANDLERS];

/// The Activity `payload` maps to through every handler registered for its event.
#[must_use]
pub fn activities(payload: &Payload, at: u64) -> Vec<Activity> {
    MODULES
        .iter()
        .flat_map(|handlers| handlers.iter())
        .filter(|handler| handler.event == payload.hook_event_name)
        .flat_map(|handler| (handler.map)(payload, at))
        .collect()
}

/// Parses `input` as a hook payload, maps it, and appends the Activity to its session's file
/// under `state_home`; on creating that file, prunes stale ones. A payload that maps to
/// no Activity writes nothing and needs no `state_home`.
///
/// # Errors
///
/// A payload that does not parse (a session id that isn't plain included), no `state_home`
/// when there is Activity to write, or an I/O error.
pub fn handle(input: &[u8], state_home: Option<&Path>, now: SystemTime) -> anyhow::Result<()> {
    let payload: Payload = serde_json::from_slice(input).context("reading the hook payload")?;

    let activities = activities(&payload, epoch_ms(now));
    if activities.is_empty() {
        return Ok(());
    }

    let state_home = state_home.context("no state directory to write the hook's Activity to")?;
    let dir = super::sessions_dir(state_home);
    let opened = super::append(&dir, &payload.session_id, &activities).with_context(|| {
        format!(
            "appending to {}",
            super::session_file(&dir, &payload.session_id).display()
        )
    })?;

    if opened == Opened::Created {
        super::prune(&dir, now).with_context(|| format!("pruning {}", dir.display()))?;
    }

    Ok(())
}

fn epoch_ms(now: SystemTime) -> u64 {
    now.duration_since(UNIX_EPOCH).map_or(0, |since| {
        u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
    })
}
