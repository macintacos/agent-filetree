//! The keys that open the node under the cursor outside the companion.

use std::ffi::OsStr;
use std::path::PathBuf;

use agent_filetree::keymap::Action;
use agent_filetree::launch::{Launch, editor_float};
use agent_filetree::rex::Request;
use agent_filetree::tree::{Kind, NodeId};

use super::{App, Flow};

pub(super) const EDIT: Action = Action {
    name: "edit",
    default_keys: &["e"],
    description: "edit over the window",
};
pub(super) const SHELL: Action = Action {
    name: "shell",
    default_keys: &["t"],
    description: "shell in a split below",
};
const DEFAULT_APP: Action = Action {
    name: "default_app",
    default_keys: &["gx"],
    description: "open with the default app",
};
pub(super) const QUICK_LOOK: Action = Action {
    name: "quick_look",
    default_keys: &["gq"],
    description: "Quick Look",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&EDIT, &SHELL, &DEFAULT_APP, &QUICK_LOOK];

/// Performs `action` when it is one of this module's; with no node under the cursor it
/// does nothing.
pub(super) fn perform(app: &mut App, action: &Action) -> Option<Flow> {
    if action == &EDIT {
        app.edit();
        return Some(Flow::Redraw);
    }

    let build: fn(&App, NodeId, PathBuf) -> Launch = match action {
        a if a == &SHELL => |app, id, path| Launch::Shell {
            dir: shell_dir(app, id, path),
        },
        a if a == &DEFAULT_APP => |_, _, path| Launch::DefaultApp { path },
        a if a == &QUICK_LOOK => |_, _, path| Launch::QuickLook { path },
        _ => return None,
    };
    let Some(id) = app.cursor_node() else {
        return Some(Flow::Continue);
    };

    let path = app.tree.path(id);
    app.launch = Some(build(app, id, path));

    // The loop takes the launch only before a draw.
    Some(Flow::Redraw)
}

/// A folder itself; for anything else, the folder holding it.
fn shell_dir(app: &App, id: NodeId, path: PathBuf) -> PathBuf {
    match (app.tree.node(id).kind(), path.parent()) {
        (Kind::Dir, _) | (_, None) => path,
        (_, Some(parent)) => parent.to_owned(),
    }
}

impl App {
    /// The program that edits files.
    pub fn editor(&self) -> &OsStr {
        self.sections.editor.command.as_os_str()
    }

    /// Asks Rex for an editor on the node under the cursor, started in the tree's root so the
    /// editor finds the project.
    fn edit(&mut self) {
        let Some(path) = self.row_or_folder_path(self.cursor()) else {
            return;
        };
        let editor = &self.sections.editor.command;
        let line = self.preview_line(&path);
        let Some(float) = editor_float(editor, &path, line, self.root()) else {
            tracing::warn!(path = %path.display(), "can't edit a path that is not UTF-8");
            return;
        };

        self.rex_requests.push(Request::Float(float));
    }

    /// Hands over the launch a key asked for, once; the loop calls it before each draw.
    pub fn take_launch(&mut self) -> Option<Launch> {
        self.launch.take()
    }
}
