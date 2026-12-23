//! What the user typed and the agent's final message, read for the files they name. Only paths
//! that exist, and line numbers in them, leave this module, so no other word of a prompt or a
//! reply reaches the session file.

use std::path::Path;

use agent_filetree_core::{Prompted, Replied, SessionLine};

use super::{Env, Payload};
use crate::mentions::{locate, prompt_paths, references};

/// The line, stamped `at`, holding the files a `UserPromptSubmit` names with `@`, or the lines a
/// `Stop`'s final message names as `file:line`; `None` when it names none in a file that exists,
/// and for a subagent, whose prompt the agent wrote and whose reply goes to the agent.
pub(super) fn line(payload: &Payload, env: &Env, at: u64) -> Option<SessionLine> {
    if payload.agent_id.is_some() {
        return None;
    }
    let bases: Vec<&Path> = std::iter::once(payload.cwd.as_path())
        .chain(env.project_dir)
        .collect();

    match payload.hook_event_name.as_str() {
        "UserPromptSubmit" => {
            let paths = prompt_paths(payload.prompt.as_ref()?.as_str(), |path| {
                locate(path, &bases, Path::exists)
            });
            (!paths.is_empty()).then_some(SessionLine::Prompted(Prompted { at, paths }))
        }
        // `StopFailure` carries an API error in the same field, so it is left out.
        "Stop" => {
            let reply = payload.last_assistant_message.as_ref()?;
            let references = references(reply.as_str(), |path| locate(path, &bases, Path::is_file));
            (!references.is_empty()).then_some(SessionLine::Replied(Replied { at, references }))
        }
        _ => None,
    }
}
