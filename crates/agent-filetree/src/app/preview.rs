//! Showing and hiding the preview, and keeping it on the file under the tree cursor.

use std::path::{Path, PathBuf};

use agent_filetree::keymap::Action;
use agent_filetree::preview::PreviewPosition;

use super::{App, Flow};

const TOGGLE_PREVIEW: Action = Action {
    name: "toggle_preview",
    default_keys: &["P"],
    group: "Preview",
    description: "show or hide the preview",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&TOGGLE_PREVIEW];

#[derive(Debug, Default)]
pub(super) struct PreviewState {
    visible: bool,
    /// The file or folder the preview names: the tree cursor's.
    path: Option<PathBuf>,
}

/// Performs `action` when it is one of this module's.
pub(super) fn perform(app: &mut App, action: &Action) -> Option<Flow> {
    if action != &TOGGLE_PREVIEW {
        return None;
    }

    app.preview.visible = !app.preview.visible;

    Some(Flow::Redraw)
}

impl App {
    pub fn is_preview_visible(&self) -> bool {
        self.preview.visible
    }

    pub fn preview_path(&self) -> Option<&Path> {
        self.preview.path.as_deref()
    }

    pub fn preview_position(&self) -> PreviewPosition {
        self.sections.preview.position
    }

    /// Points a visible preview at the tree cursor's node; a hidden one names nothing.
    pub(super) fn follow_cursor(&mut self) {
        self.preview.path = if self.preview.visible {
            self.cursor_node().map(|id| self.tree.path(id))
        } else {
            None
        };
    }
}
