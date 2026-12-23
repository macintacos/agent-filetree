//! What the user typed, read for the files it names. Only paths that exist leave this module,
//! so no other word of a prompt reaches the session file.

use std::path::Path;

use agent_filetree_core::{Prompted, SessionLine};

use super::{Env, Payload};
use crate::mentions::{locate, prompt_paths};

/// The line holding the files a `UserPromptSubmit` names with `@`, stamped `at`; `None` when it
/// names none that exists, and for a subagent's prompt, which the agent wrote.
pub(super) fn line(payload: &Payload, env: &Env, at: u64) -> Option<SessionLine> {
    if payload.hook_event_name != "UserPromptSubmit" || payload.agent_id.is_some() {
        return None;
    }

    let bases: Vec<&Path> = std::iter::once(payload.cwd.as_path())
        .chain(env.project_dir)
        .collect();
    let paths = prompt_paths(payload.prompt.as_deref()?, |path| {
        locate(path, &bases, Path::exists)
    });

    (!paths.is_empty()).then_some(SessionLine::Prompted(Prompted { at, paths }))
}
