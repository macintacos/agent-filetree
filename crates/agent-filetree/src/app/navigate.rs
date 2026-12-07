//! Moving the cursor, scrolling the tree view, and the tree keys that open, close and
//! re-root folders.

use std::num::NonZeroUsize;

use agent_filetree::keymap::Action;
use agent_filetree::tree::{Fs, Kind, Tree};

use super::preview::Region;
use super::view::Direction;
use super::{App, Flow};

const DOWN: Action = Action {
    name: "down",
    default_keys: &["j"],
    group: "Move",
    description: "move down",
};
const UP: Action = Action {
    name: "up",
    default_keys: &["k"],
    group: "Move",
    description: "move up",
};
const TOP: Action = Action {
    name: "top",
    default_keys: &["gg"],
    group: "Move",
    description: "go to the first row",
};
const BOTTOM: Action = Action {
    name: "bottom",
    default_keys: &["G"],
    group: "Move",
    description: "go to the last row",
};
const HALF_PAGE_DOWN: Action = Action {
    name: "half_page_down",
    default_keys: &["<C-d>"],
    group: "Move",
    description: "half a page down",
};
const HALF_PAGE_UP: Action = Action {
    name: "half_page_up",
    default_keys: &["<C-u>"],
    group: "Move",
    description: "half a page up",
};
const SCROLL_DOWN: Action = Action {
    name: "scroll_down",
    default_keys: &["<C-e>"],
    group: "Move",
    description: "scroll down",
};
const SCROLL_UP: Action = Action {
    name: "scroll_up",
    default_keys: &["<C-y>"],
    group: "Move",
    description: "scroll up",
};
const CLOSE_NODE: Action = Action {
    name: "close_node",
    default_keys: &["h"],
    group: "Tree",
    description: "collapse, or go to parent",
};
const OPEN: Action = Action {
    name: "open",
    default_keys: &["l", "<CR>"],
    group: "Tree",
    description: "expand, or preview the file",
};
const NAVIGATE_UP: Action = Action {
    name: "navigate_up",
    default_keys: &["-"],
    group: "Tree",
    description: "root one folder up",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[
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
    let typed_count = count.map(NonZeroUsize::get);
    let step = typed_count.unwrap_or(1);
    let (view, len) = app.active_view();
    let half_page = typed_count.unwrap_or((view.height().get() / 2).max(1));
    let cursor = view.cursor();
    match action {
        a if a == &DOWN => view.move_to(cursor.saturating_add(step), len),
        a if a == &UP => view.move_to(cursor.saturating_sub(step), len),
        a if a == &TOP => view.move_to(typed_count.map_or(0, |row| row - 1), len),
        a if a == &BOTTOM => view.move_to(
            typed_count.map_or(len.saturating_sub(1), |row| row - 1),
            len,
        ),
        a if a == &HALF_PAGE_DOWN => view.page(Direction::Down, half_page, len),
        a if a == &HALF_PAGE_UP => view.page(Direction::Up, half_page, len),
        a if a == &SCROLL_DOWN => view.scroll(Direction::Down, step, len),
        a if a == &SCROLL_UP => view.scroll(Direction::Up, step, len),
        a if a == &CLOSE_NODE => app.close_node(),
        a if a == &OPEN => app.open(fs),
        a if a == &NAVIGATE_UP => app.navigate_up(fs),
        _ => return None,
    }

    Some(Flow::Redraw)
}

impl App {
    /// In the preview, returns the keys to the tree; in the tree, collapses the expanded
    /// folder under the cursor, or else moves to its parent folder.
    fn close_node(&mut self) {
        if self.region == Region::Preview {
            self.region = Region::Tree;
            return;
        }
        let Some(id) = self.cursor_node() else { return };
        if self.tree.node(id).is_expanded() {
            self.tree.collapse(id);
            self.refresh_rows(Some(id));
        } else {
            self.refresh_rows(self.tree.parent(id));
        }
    }

    /// Expands the folder under the cursor; on a file or a symlink, shows the preview and
    /// moves the keys into it.
    pub(super) fn open(&mut self, fs: &impl Fs) {
        let Some(id) = self.cursor_node() else { return };
        if self.tree.node(id).kind() != &Kind::Dir {
            self.enter_preview();
            return;
        }
        self.expand(id, fs);
        self.refresh_rows(Some(id));
    }

    /// Re-roots the tree one folder up with the cursor on the old root; the old tree's
    /// expansion and git statuses are not carried over.
    // ponytail: graft the old subtree if users miss its expansion; EXC-2476's git-status
    // source must re-supply statuses after a re-root.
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
}
