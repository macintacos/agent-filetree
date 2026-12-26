//! Maps one Claude Code hook payload to Activity through each event module's handlers, and
//! appends the Activity, the turn end a `Stop` or `UserPromptSubmit` marks, and the files a
//! prompt or the lines a final message names to the session's file as session lines. `turn` and
//! `text` are the event modules outside the `MODULES` table, because a turn end, a prompt and a
//! reply are not Activity.

mod text;
mod tool;
mod turn;

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use agent_filetree_core::{Activity, SessionLine};
use anyhow::Context;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use super::{Opened, SessionId};
use crate::mentions::Unlogged;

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
    /// What the user sent; `UserPromptSubmit` only. Never record it.
    #[serde(default, deserialize_with = "text_if_string")]
    pub prompt: Option<Unlogged>,
    /// The turn's final message on `Stop`, or an API error on `StopFailure`. Never record it.
    #[serde(default, deserialize_with = "text_if_string")]
    pub last_assistant_message: Option<Unlogged>,
    /// Set only on a subagent's calls, which share the root's `session_id`.
    pub agent_id: Option<String>,
    /// Set only on a subagent's calls, which share the root's `session_id`.
    pub agent_type: Option<String>,
}

/// Reads any value but a string as absent, so one of another shape doesn't fail the payload and
/// lose its turn end.
fn text_if_string<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Unlogged>, D::Error> {
    Ok(match Value::deserialize(deserializer)? {
        Value::String(text) => Some(text.into()),
        _ => None,
    })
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

/// What `handle` takes from the world: where to record, the project directory and the clock.
#[derive(Debug, Clone, Copy)]
pub struct Env<'a> {
    pub state_home: Option<&'a Path>,
    /// `$CLAUDE_PROJECT_DIR`, absolute; a prompt's or a reply's relative paths are looked up
    /// here after `cwd`.
    pub project_dir: Option<&'a Path>,
    pub now: SystemTime,
}

/// Parses `input` as a hook payload and appends its Activity (then the turn end a `Stop` or
/// `UserPromptSubmit` marks, then the files a prompt or the lines a final message names) to its
/// session's file under `env.state_home`, pruning stale files on creating one.
///
/// # Errors
///
/// Fails when `input` is not a hook payload, or its lines cannot be appended or stale files
/// pruned.
pub fn handle(input: &[u8], env: &Env) -> anyhow::Result<()> {
    let payload: Payload = serde_json::from_slice(input).context("reading the hook payload")?;
    let at = epoch_ms(env.now);

    let lines: Vec<SessionLine> = activities(&payload, at)
        .into_iter()
        .map(SessionLine::from)
        .chain(turn::line(&payload, at))
        .chain(text::line(&payload, env, at))
        .collect();

    record(&payload, &lines, env)
}

/// Appends `lines` to the payload's session file; no line writes nothing and needs no state
/// home.
fn record(payload: &Payload, lines: &[SessionLine], env: &Env) -> anyhow::Result<()> {
    if lines.is_empty() {
        return Ok(());
    }

    let state_home = env
        .state_home
        .context("no state directory to write the hook's lines to")?;
    let dir = super::sessions_dir(state_home);
    let opened = super::append(&dir, &payload.session_id, lines).with_context(|| {
        format!(
            "appending to {}",
            super::session_file(&dir, &payload.session_id).display()
        )
    })?;

    if opened == Opened::Created {
        super::prune(&dir, env.now).with_context(|| format!("pruning {}", dir.display()))?;
    }

    Ok(())
}

fn epoch_ms(now: SystemTime) -> u64 {
    now.duration_since(UNIX_EPOCH).map_or(0, |since| {
        u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
    })
}
