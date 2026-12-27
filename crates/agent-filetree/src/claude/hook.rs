//! Maps one Claude Code hook payload to records through each event module's handlers, looks up
//! the paths they name, and appends the resulting Activity, the turn end a `Stop` or
//! `UserPromptSubmit` marks, and the files a prompt or the lines a final message names to the
//! session's file as session lines. `turn` and `text` are the event modules outside the `MODULES`
//! table, because a turn end, a prompt and a reply are not Activity.

mod text;
mod tool;
mod turn;

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use agent_filetree_core::SessionLine;
use anyhow::Context;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use super::{Opened, SessionId};
use crate::mentions::Unlogged;
use crate::shell;
use crate::tool_paths::{Unresolved, resolve_on_disk};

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
    /// Maps a payload stamped `at` (epoch ms) to records; does no I/O.
    map: fn(&Payload, &Place, at: u64) -> Vec<Unresolved>,
}

/// Every event module's handlers; a module registers by adding its slice here.
const MODULES: &[&[Handler]] = &[tool::HANDLERS];

/// Where a call ran, as far as its payload doesn't say.
#[derive(Debug, Clone, Copy)]
pub struct Place<'a> {
    /// The folder the session works in.
    pub home: &'a Path,
    /// The folder the call started in; an ended command's `cwd` is the one it ended in.
    pub started_in: &'a Path,
}

/// The records `payload` maps to through every handler registered for its event, before their
/// paths are looked up.
#[must_use]
pub fn activities(payload: &Payload, place: &Place, at: u64) -> Vec<Unresolved> {
    MODULES
        .iter()
        .flat_map(|handlers| handlers.iter())
        .filter(|handler| handler.event == payload.hook_event_name)
        .flat_map(|handler| (handler.map)(payload, place, at))
        .collect()
}

/// What `handle` takes from the world.
#[derive(Debug, Clone, Copy)]
pub struct Env<'a> {
    pub state_home: Option<&'a Path>,
    /// `$CLAUDE_PROJECT_DIR`, absolute: the session's home, which decides the project a call's
    /// found paths must lie in, and where a prompt's or a reply's relative paths are looked up
    /// after `cwd`.
    pub project_dir: Option<&'a Path>,
    pub now: SystemTime,
}

/// Parses `input` as a hook payload and appends its Activity (then the turn end a `Stop` or
/// `UserPromptSubmit` marks, then the files a prompt or the lines a final message names) to its
/// session's file under `env.state_home`, pruning stale files on creating one. Looks up the paths
/// the call names on disk first, and may read the session's file for the folder it started in.
///
/// # Errors
///
/// Fails when `input` is not a hook payload, or its lines cannot be appended or stale files
/// pruned.
pub fn handle(input: &[u8], env: &Env) -> anyhow::Result<()> {
    let payload: Payload = serde_json::from_slice(input).context("reading the hook payload")?;
    let at = epoch_ms(env.now);

    let started_in = recorded_start(&payload, env);
    let place = Place {
        home: env.project_dir.unwrap_or(&payload.cwd),
        started_in: started_in.as_deref().unwrap_or(&payload.cwd),
    };

    let lines: Vec<SessionLine> = resolve_on_disk(activities(&payload, &place, at))
        .into_iter()
        .map(SessionLine::from)
        .chain(turn::line(&payload, at))
        .chain(text::line(&payload, env, at))
        .collect();

    record(&payload, &lines, env)
}

/// The folder an ended Bash call that may have changed folder started in, from its start record.
fn recorded_start(payload: &Payload, env: &Env) -> Option<PathBuf> {
    let has_ended = payload.hook_event_name != "PreToolUse";
    let is_bash = payload.tool_name.as_deref() == Some("Bash");
    let command = payload.tool_input["command"].as_str()?;
    if !(has_ended && is_bash && shell::may_change_folder(command)) {
        return None;
    }

    super::started_in(
        &super::sessions_dir(env.state_home?),
        &payload.session_id,
        payload.tool_use_id.as_deref()?,
    )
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
