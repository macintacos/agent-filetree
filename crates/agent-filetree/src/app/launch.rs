//! The keys that open the node under the cursor outside the companion.

use agent_filetree::keymap::Action;
use agent_filetree::launch::Launch;
use agent_filetree::tree::Kind;

use super::{App, Flow};

const EDIT: Action = Action {
    name: "edit",
    default_keys: &["e"],
    group: "Tree",
    description: "edit in a split below",
};
const SHELL: Action = Action {
    name: "shell",
    default_keys: &["t"],
    group: "Tree",
    description: "shell in a split below",
};
const OPEN_DEFAULT_APP: Action = Action {
    name: "open_default_app",
    default_keys: &["gx"],
    group: "Tree",
    description: "open with the default app",
};
const QUICK_LOOK: Action = Action {
    name: "quick_look",
    default_keys: &["<Space>"],
    group: "Tree",
    description: "Quick Look",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&EDIT, &SHELL, &OPEN_DEFAULT_APP, &QUICK_LOOK];

pub(super) fn perform(app: &mut App, action: &Action) -> Option<Flow> {
    if !ACTIONS.contains(&action) {
        return None;
    }
    let Some(id) = app.cursor_node() else {
        return Some(Flow::Continue);
    };

    let path = app.tree.path(id);
    let launch = if action == &EDIT {
        Launch::Edit {
            editor: app.sections.editor.command.clone(),
            line: app.preview_line(&path),
            path,
        }
    } else if action == &SHELL {
        let dir = match (app.tree.node(id).kind(), path.parent()) {
            (Kind::Dir, _) | (_, None) => path,
            (_, Some(parent)) => parent.to_owned(),
        };
        Launch::Shell { dir }
    } else if action == &OPEN_DEFAULT_APP {
        Launch::DefaultApp { path }
    } else {
        Launch::QuickLook { path }
    };
    app.launch = Some(launch);

    // The loop takes the launch only before a draw.
    Some(Flow::Redraw)
}
