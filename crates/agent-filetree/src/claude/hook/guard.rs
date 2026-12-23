//! Gates `PreToolUse` on the worktree's guards: denies an edit under a guard or in the guard
//! directory, and asks before a Bash command that names one.

use std::fs;
use std::path::Path;

use agent_filetree_core::{Activity, Phase};

use super::tool::{Call, Tool};
use super::{Env, Gate, Payload, Verdict};
use crate::guards::decide::{self, Action, Effect, Scope};
use crate::guards::{self, paths};

pub(super) const GATES: &[Gate] = &[Gate {
    event: "PreToolUse",
    decide: pre_tool_use,
}];

fn pre_tool_use(payload: &Payload, env: &Env, at: u64) -> Option<Verdict> {
    let call = Call::new(payload)?;
    let input = &payload.tool_input;
    let (action, resource) = match call.tool {
        Tool::Edit | Tool::Write | Tool::NotebookEdit => (
            Action::Edit,
            input["file_path"]
                .as_str()
                .or_else(|| input["notebook_path"].as_str())?,
        ),
        Tool::Bash => (Action::Shell, input["command"].as_str()?),
        Tool::Read | Tool::Glob | Tool::Grep | Tool::Other => return None,
    };

    let state_home = env.state_home?;
    let project_dir = env.project_dir.unwrap_or(&payload.cwd);
    // Every call waits for git here, and without a guard file no decision depends on its answer.
    let root = if guards::has_files(state_home) {
        paths::worktree_root(project_dir, env.git, |path| fs::canonicalize(path)).ok()?
    } else {
        project_dir.to_path_buf()
    };
    let guard_list = guards::list(&guards::guard_file(state_home, root.to_str()?));
    let scope = Scope {
        directory: payload.cwd.clone(),
        case: paths::volume_case(&root),
        guard_dir: paths::realpath_deep(&guards::guard_dir(state_home), |path| {
            fs::canonicalize(path)
        }),
        home: env.home.map(Path::to_path_buf),
        realpath: |path| fs::canonicalize(path),
        root,
    };

    let decision = decide::decide(action, &[resource], &scope, &guard_list)?;

    let activities = match decision.effect {
        Effect::Deny => vec![Activity {
            reason: Some(decision.message.clone()),
            ..call.activity(Phase::Denied, call.input_paths(), at)
        }],
        Effect::Ask => Vec::new(),
    };

    Some(Verdict {
        decision,
        activities,
    })
}
