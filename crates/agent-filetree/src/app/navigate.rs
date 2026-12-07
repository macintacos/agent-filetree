//! Moving the cursor and scrolling the tree view.

use std::num::NonZeroUsize;

use agent_filetree::keymap::Action;
use agent_filetree::tree::{Fs, Tree};

use super::{App, Flow};

pub const DOWN: Action = Action {
    name: "down",
    default_keys: &["j"],
    group: "Move",
    description: "move down",
};
pub const UP: Action = Action {
    name: "up",
    default_keys: &["k"],
    group: "Move",
    description: "move up",
};
pub const TOP: Action = Action {
    name: "top",
    default_keys: &["gg"],
    group: "Move",
    description: "go to the first row",
};
pub const BOTTOM: Action = Action {
    name: "bottom",
    default_keys: &["G"],
    group: "Move",
    description: "go to the last row",
};
pub const HALF_PAGE_DOWN: Action = Action {
    name: "half_page_down",
    default_keys: &["<C-d>"],
    group: "Move",
    description: "half a page down",
};
pub const HALF_PAGE_UP: Action = Action {
    name: "half_page_up",
    default_keys: &["<C-u>"],
    group: "Move",
    description: "half a page up",
};
pub const SCROLL_DOWN: Action = Action {
    name: "scroll_down",
    default_keys: &["<C-e>"],
    group: "Move",
    description: "scroll down",
};
pub const SCROLL_UP: Action = Action {
    name: "scroll_up",
    default_keys: &["<C-y>"],
    group: "Move",
    description: "scroll up",
};
pub const CLOSE_NODE: Action = Action {
    name: "close_node",
    default_keys: &["h"],
    group: "Tree",
    description: "collapse, or go to the parent",
};
pub const OPEN: Action = Action {
    name: "open",
    default_keys: &["l", "<CR>"],
    group: "Tree",
    description: "expand the folder",
};
pub const NAVIGATE_UP: Action = Action {
    name: "navigate_up",
    default_keys: &["-"],
    group: "Tree",
    description: "root one folder up",
};
/// The key actions this module performs.
pub const ACTIONS: &[&Action] = &[
    &DOWN,
    &UP,
    &TOP,
    &BOTTOM,
    &HALF_PAGE_DOWN,
    &HALF_PAGE_UP,
    &SCROLL_DOWN,
    &SCROLL_UP,
    &CLOSE_NODE,
    &OPEN,
    &NAVIGATE_UP,
];

/// Performs `action` when it is one of this module's; movement applies `count` as a row
/// count, and the tree actions ignore it.
pub(super) fn perform(
    app: &mut App,
    action: &Action,
    count: Option<NonZeroUsize>,
    fs: &impl Fs,
) -> Option<Flow> {
    let n = count.map(NonZeroUsize::get);
    let half_page = n.unwrap_or((app.viewport / 2).max(1));
    match action {
        a if a == &DOWN => app.cursor = app.cursor.saturating_add(n.unwrap_or(1)),
        a if a == &UP => app.cursor = app.cursor.saturating_sub(n.unwrap_or(1)),
        a if a == &TOP => app.cursor = n.map_or(0, |row| row - 1),
        a if a == &BOTTOM => app.cursor = n.map_or(usize::MAX, |row| row - 1),
        a if a == &HALF_PAGE_DOWN => {
            app.offset = app.offset.saturating_add(half_page).min(app.max_offset());
            app.cursor = app.cursor.saturating_add(half_page);
        }
        a if a == &HALF_PAGE_UP => {
            app.offset = app.offset.saturating_sub(half_page);
            app.cursor = app.cursor.saturating_sub(half_page);
        }
        a if a == &SCROLL_DOWN => {
            app.offset = app
                .offset
                .saturating_add(n.unwrap_or(1))
                .min(app.max_offset());
            app.cursor = app.cursor.max(app.offset);
        }
        a if a == &SCROLL_UP => {
            app.offset = app.offset.saturating_sub(n.unwrap_or(1));
            app.cursor = app.cursor.min(app.offset + app.viewport - 1);
        }
        a if a == &CLOSE_NODE => app.close_node(),
        a if a == &OPEN => app.open(fs),
        a if a == &NAVIGATE_UP => app.navigate_up(fs),
        _ => return None,
    }

    app.keep_cursor_in_view();

    Some(Flow::Redraw)
}

impl App {
    /// Records how many rows the tree view shows, scrolling so the cursor stays on screen.
    pub fn set_viewport(&mut self, rows: usize) {
        self.viewport = rows.max(1);
        self.keep_cursor_in_view();
    }

    /// Collapses the expanded folder under the cursor, or else moves to its parent folder.
    fn close_node(&mut self) {
        let Some(id) = self.cursor_node() else { return };
        if self.tree.node(id).is_expanded() {
            self.tree.collapse(id);
            self.refresh_rows(Some(id));
        } else {
            self.refresh_rows(self.tree.parent(id));
        }
    }

    pub(super) fn open(&mut self, fs: &impl Fs) {
        let Some(id) = self.cursor_node() else { return };
        self.expand(id, fs);
        self.refresh_rows(Some(id));
    }

    /// Re-roots the tree one folder up with the cursor on the old root; the old tree's
    /// expansion and git statuses are not carried over.
    // ponytail: graft the old subtree if users miss its expansion.
    fn navigate_up(&mut self, fs: &impl Fs) {
        let old_root = self.tree.root().to_path_buf();
        let Some(parent) = old_root.parent() else {
            return;
        };

        let tree = match Tree::new(parent, self.tree.sort(), fs) {
            Ok(tree) => tree,
            Err(error) => {
                tracing::warn!(path = %parent.display(), %error, "listing a folder failed");
                return;
            }
        };
        let keep = tree.find(&old_root);
        self.tree = tree;

        self.refresh_rows(keep);
    }

    /// The largest offset that leaves no blank space below the last row.
    fn max_offset(&self) -> usize {
        self.rows.len().saturating_sub(self.viewport)
    }

    /// Clamps the cursor to the rows, then scrolls the least needed to show it.
    pub(super) fn keep_cursor_in_view(&mut self) {
        self.cursor = self.cursor.min(self.rows.len().saturating_sub(1));
        self.offset = self
            .offset
            .min(self.cursor)
            .max((self.cursor + 1).saturating_sub(self.viewport))
            .min(self.max_offset());
    }
}
