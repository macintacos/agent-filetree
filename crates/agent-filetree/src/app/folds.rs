//! Opening and closing folders vim's fold way.

use agent_filetree::keymap::Action;
use agent_filetree::tree::{Fs, Kind, NodeId};

use super::{App, Cause, Flow};

pub(super) const FOLD_CLOSE: Action = Action {
    name: "fold_close",
    default_keys: &["zc"],
    description: "close the fold",
};
pub(super) const FOLD_OPEN: Action = Action {
    name: "fold_open",
    default_keys: &["zo"],
    description: "open the fold",
};
pub(super) const FOLD_TOGGLE: Action = Action {
    name: "fold_toggle",
    default_keys: &["za"],
    description: "toggle the fold",
};
pub(super) const EXPAND_ALL: Action = Action {
    name: "expand_all",
    default_keys: &["zR"],
    description: "expand all",
};
pub(super) const COLLAPSE_ALL: Action = Action {
    name: "collapse_all",
    default_keys: &["zM"],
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
            app.refresh_rows(Cause::User(app.cursor_node()));
        }
        a if a == &COLLAPSE_ALL => {
            app.tree.collapse_all();
            app.claim_all_folds();
            app.refresh_rows(Cause::User(app.cursor_node()));
        }
        _ => return None,
    }

    Some(Flow::Redraw)
}

impl App {
    /// Collapses every folder on the row of the folder `id`, and returns the topmost, whose row is
    /// left.
    pub(super) fn collapse_row_of(&mut self, id: NodeId) -> NodeId {
        let folders: Vec<NodeId> = self
            .row_of_node(id)
            .map_or_default(|row| self.tree.nodes_on(&self.rows[row]).collect());
        for &folder in &folders {
            self.tree.collapse(folder);
            self.claim_fold(folder);
        }

        folders.last().copied().unwrap_or(id)
    }

    /// Collapses the expanded folder under the cursor, or else its parent folder, and those that
    /// share its row, moving to it.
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

        let top = self.collapse_row_of(fold);
        self.refresh_rows(Cause::User(Some(top)));
    }

    /// Opens the folder on `row`, or closes it and those that share its row when all of it shows,
    /// leaving the cursor on its node unless that hides it.
    pub(super) fn flip_fold(&mut self, row: usize, fs: &impl Fs) {
        let Some(id) = self.rows.get(row).map(|row| row.id) else {
            return;
        };
        if self.tree.shows_whole(id) {
            self.collapse_row_of(id);
        } else {
            self.expand(id, fs);
            self.claim_fold(id);
        }

        self.refresh_rows(Cause::User(self.cursor_node()));
    }

    fn toggle_fold(&mut self, fs: &impl Fs) {
        let Some(id) = self.cursor_node() else { return };
        match self.tree.node(id).kind() {
            Kind::Dir if !self.tree.shows_whole(id) => self.open(fs),
            _ => self.close_fold(),
        }
    }
}
