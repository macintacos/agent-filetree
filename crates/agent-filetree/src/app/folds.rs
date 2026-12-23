//! Opening and closing folders vim's fold way.

use agent_filetree::keymap::Action;
use agent_filetree::tree::{Fs, Kind};

use super::{App, Flow};

const FOLD_CLOSE: Action = Action {
    name: "fold_close",
    default_keys: &["zc"],
    group: "Folds",
    description: "close the fold",
};
const FOLD_OPEN: Action = Action {
    name: "fold_open",
    default_keys: &["zo"],
    group: "Folds",
    description: "open the fold",
};
const FOLD_TOGGLE: Action = Action {
    name: "fold_toggle",
    default_keys: &["za"],
    group: "Folds",
    description: "toggle the fold",
};
pub(super) const EXPAND_ALL: Action = Action {
    name: "expand_all",
    default_keys: &["zR"],
    group: "Folds",
    description: "expand all",
};
pub(super) const COLLAPSE_ALL: Action = Action {
    name: "collapse_all",
    default_keys: &["zM"],
    group: "Folds",
    description: "collapse all",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[
    &FOLD_CLOSE,
    &FOLD_OPEN,
    &FOLD_TOGGLE,
    &EXPAND_ALL,
    &COLLAPSE_ALL,
];

/// Performs `action` when it is one of this module's.
pub(super) fn perform(app: &mut App, action: &Action, fs: &impl Fs) -> Option<Flow> {
    match action {
        a if a == &FOLD_CLOSE => app.close_fold(),
        a if a == &FOLD_OPEN => app.open(fs),
        a if a == &FOLD_TOGGLE => app.toggle_fold(fs),
        a if a == &EXPAND_ALL => {
            if let Err(error) = app.tree.expand_all(fs) {
                let root = app.tree.root().display();
                tracing::warn!(%root, %error, "listing a folder failed while expanding all");
            }
            app.claim_all_folds();
            app.refresh_rows(app.cursor_node());
        }
        a if a == &COLLAPSE_ALL => {
            app.tree.collapse_all();
            app.claim_all_folds();
            app.refresh_rows(app.cursor_node());
        }
        _ => return None,
    }

    Some(Flow::Redraw)
}

impl App {
    /// Collapses the expanded folder under the cursor, or else its parent folder, moving to it.
    fn close_fold(&mut self) {
        let Some(id) = self.cursor_node() else { return };
        let fold = if self.tree.node(id).is_expanded() {
            Some(id)
        } else {
            self.tree
                .parent(id)
                .filter(|&parent| self.tree.parent(parent).is_some())
        };
        let Some(fold) = fold else { return };

        self.tree.collapse(fold);
        self.claim_fold(fold);
        self.refresh_rows(Some(fold));
    }

    /// Opens the folder on `row`, or closes it when it is open, leaving the cursor on its node
    /// unless that hides it.
    pub(super) fn flip_fold(&mut self, row: usize, fs: &impl Fs) {
        let Some(id) = self.rows.get(row).map(|row| row.id) else {
            return;
        };
        if self.tree.node(id).is_expanded() {
            self.tree.collapse(id);
        } else {
            self.expand(id, fs);
        }

        self.claim_fold(id);
        self.refresh_rows(self.cursor_node());
    }

    fn toggle_fold(&mut self, fs: &impl Fs) {
        let Some(id) = self.cursor_node() else { return };
        match self.tree.node(id).kind() {
            Kind::Dir if !self.tree.node(id).is_expanded() => self.open(fs),
            _ => self.close_fold(),
        }
    }
}
