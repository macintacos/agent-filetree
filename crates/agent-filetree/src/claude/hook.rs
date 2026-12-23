//! Maps one Claude Code hook payload to Activity through each event module's handlers, asks
//! its gates for a permission decision, and appends the Activity, the turn end a `Stop` or
//! `UserPromptSubmit` marks, and the files a prompt or the lines a final message names to the
//! session's file as session lines. `turn` and `text` are the event modules outside the
//! `MODULES` and `GATES` tables, because a turn end, a prompt and a reply are not Activity.

mod guard;
mod text;
mod tool;
mod turn;

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use agent_filetree_core::{Activity, SessionLine};
use anyhow::Context;
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};

use super::{Opened, SessionId};
use crate::git_status::GitRunner;
use crate::guards::decide::{Decision, Effect};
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

/// What `handle` takes from the world: where to record, `$HOME`, the project directory, the
/// clock and git.
#[derive(Debug, Clone, Copy)]
pub struct Env<'a> {
    pub state_home: Option<&'a Path>,
    /// `$HOME`, absolute; expands a Bash word's leading `~/`.
    pub home: Option<&'a Path>,
    /// `$CLAUDE_PROJECT_DIR`, absolute; roots the guards in place of the call's `cwd`, which a
    /// Bash `cd` moves; a prompt's or a reply's relative paths are looked up here after `cwd`.
    pub project_dir: Option<&'a Path>,
    pub now: SystemTime,
    pub git: GitRunner,
}

/// One event's gate, registered by the module that owns it: decides a call before it runs.
/// It may read the file system; its clock, state home, `$HOME`, project directory and git
/// runner come from [`Env`].
#[derive(Debug)]
struct Gate {
    event: &'static str,
    decide: fn(&Payload, &Env, u64) -> Option<Verdict>,
}

/// A gate's decision, and the Activity it adds (a `denied` line on deny).
#[derive(Debug)]
struct Verdict {
    decision: Decision,
    activities: Vec<Activity>,
}

/// What `agent-filetree hook` prints on stdout, and the error it reports on stderr.
#[derive(Debug)]
pub struct Handled {
    pub stdout: Option<String>,
    pub error: Option<anyhow::Error>,
}

/// Every event module's gates; a module registers by adding its slice here.
const GATES: &[&[Gate]] = &[guard::GATES];

/// Parses `input` as a hook payload, asks its event's gates for a decision, and appends the
/// Activity (then the gate's, then the turn end a `Stop` or `UserPromptSubmit` marks, then the
/// files a prompt or the lines a final message names) to its session's file under
/// `env.state_home`, pruning stale files on creating one. The decision is returned even when the
/// append fails.
#[must_use]
pub fn handle(input: &[u8], env: &Env) -> Handled {
    let payload: Payload = match serde_json::from_slice(input).context("reading the hook payload") {
        Ok(payload) => payload,
        Err(error) => {
            return Handled {
                stdout: None,
                error: Some(error),
            };
        }
    };
    let at = epoch_ms(env.now);

    let verdict = GATES
        .iter()
        .flat_map(|gates| gates.iter())
        .filter(|gate| gate.event == payload.hook_event_name)
        .find_map(|gate| (gate.decide)(&payload, env, at));

    let mut activities = activities(&payload, at);
    let stdout = verdict.map(|verdict| {
        activities.extend(verdict.activities);
        render(&payload.hook_event_name, &verdict.decision)
    });

    let lines: Vec<SessionLine> = activities
        .into_iter()
        .map(SessionLine::from)
        .chain(turn::line(&payload, at))
        .chain(text::line(&payload, env, at))
        .collect();

    Handled {
        stdout,
        error: record(&payload, &lines, env).err(),
    }
}

/// Claude Code's `hookSpecificOutput` for `decision`.
fn render(event: &str, decision: &Decision) -> String {
    let effect = match decision.effect {
        Effect::Deny => "deny",
        Effect::Ask => "ask",
    };

    json!({
        "hookSpecificOutput": {
            "hookEventName": event,
            "permissionDecision": effect,
            "permissionDecisionReason": decision.message,
        }
    })
    .to_string()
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
