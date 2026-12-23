//! Moving the cursor, scrolling the tree view, and the tree keys that open, close and
//! re-root folders.

use std::iter;
use std::num::NonZeroUsize;
use std::path::Path;

use agent_filetree::keymap::Action;
use agent_filetree::tree::{Fs, Kind, Row, Tree};

use super::preview::Region;
use super::row_lines::RowLines;
use super::view::{Direction, View};
use super::{App, Flow};

pub(super) const DOWN: Action = Action {
    name: "down",
    default_keys: &["j"],
    description: "move down",
};
pub(super) const UP: Action = Action {
    name: "up",
    default_keys: &["k"],
    description: "move up",
};
pub(super) const TOP: Action = Action {
    name: "top",
    default_keys: &["gg"],
    description: "go to the first row",
};
pub(super) const BOTTOM: Action = Action {
    name: "bottom",
    default_keys: &["G"],
    description: "go to the last row",
};
pub(super) const HALF_PAGE_DOWN: Action = Action {
    name: "half_page_down",
    default_keys: &["<C-d>"],
    description: "half a page down",
};
pub(super) const HALF_PAGE_UP: Action = Action {
    name: "half_page_up",
    default_keys: &["<C-u>"],
    description: "half a page up",
};
const SCROLL_DOWN: Action = Action {
    name: "scroll_down",
    default_keys: &["<C-e>"],
    description: "scroll down",
};
const SCROLL_UP: Action = Action {
    name: "scroll_up",
    default_keys: &["<C-y>"],
    description: "scroll up",
};
pub(super) const CLOSE_NODE: Action = Action {
    name: "close_node",
    default_keys: &["h"],
    description: "go back, collapse, or go to parent",
};
pub(super) const OPEN: Action = Action {
    name: "open",
    default_keys: &["l"],
    description: "expand, or peek at the file, then its page",
};
pub(super) const OPEN_PAGE: Action = Action {
    name: "open_page",
    default_keys: &["<CR>"],
    description: "the file's page, or open and close a folder",
};
pub(super) const NAVIGATE_UP: Action = Action {
    name: "navigate_up",
    default_keys: &["-"],
    description: "root one folder up",
};
const NEXT_SIBLING: Action = Action {
    name: "next_sibling",
    default_keys: &["}"],
    description: "next row at this level",
};
const PREV_SIBLING: Action = Action {
    name: "prev_sibling",
    default_keys: &["{"],
    description: "previous row at this level",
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
    &NEXT_SIBLING,
    &PREV_SIBLING,
    &CLOSE_NODE,
    &OPEN,
    &OPEN_PAGE,
    &NAVIGATE_UP,
];

/// The row past `cursor` in `direction` that is no deeper than it: its next sibling or the next of a
/// folder above, or its previous sibling or the folder it is in.
fn sibling(rows: &[Row], cursor: usize, direction: Direction) -> Option<usize> {
    let depth = rows.get(cursor)?.depth;
    let is_sibling = |&row: &usize| rows[row].depth <= depth;

    match direction {
        Direction::Down => (cursor + 1..rows.len()).find(is_sibling),
        Direction::Up => (0..cursor).rev().find(is_sibling),
    }
}

/// Performs `action` when it is one of this module's; movement applies `count` as a row
/// count, and the tree actions ignore it.
pub(super) fn perform(
    app: &mut App,
    action: &Action,
    count: Option<NonZeroUsize>,
    fs: &impl Fs,
) -> Option<Flow> {
    let (view, lines) = app.active_view();
    if move_view(view, lines, action, count) {
        return Some(Flow::Redraw);
    }

    match action {
        a if a == &NEXT_SIBLING => app.go_to_sibling(Direction::Down, count),
        a if a == &PREV_SIBLING => app.go_to_sibling(Direction::Up, count),
        a if a == &CLOSE_NODE => app.close_node(),
        a if a == &OPEN => app.open(fs),
        a if a == &OPEN_PAGE => app.open_whole(fs),
        a if a == &NAVIGATE_UP => app.navigate_up(fs),
        _ => return None,
    }

    Some(Flow::Redraw)
}

/// Moves or scrolls `view` over `lines` when `action` is a Move action, and says whether it was
/// one.
pub(super) fn move_view(
    view: &mut View,
    lines: impl Into<RowLines>,
    action: &Action,
    count: Option<NonZeroUsize>,
) -> bool {
    let lines = lines.into();
    let typed_count = count.map(NonZeroUsize::get);
    let step = typed_count.unwrap_or(1);
    let half_page = typed_count.unwrap_or((view.height().get() / 2).max(1));
    let cursor = view.cursor();
    match action {
        a if a == &DOWN => view.move_to(cursor.saturating_add(step), lines),
        a if a == &UP => view.move_to(cursor.saturating_sub(step), lines),
        a if a == &TOP => view.move_to(typed_count.map_or(0, |row| row - 1), lines),
        a if a == &BOTTOM => view.move_to(
            typed_count.map_or(lines.rows().saturating_sub(1), |row| row - 1),
            lines,
        ),
        a if a == &HALF_PAGE_DOWN => view.page(Direction::Down, half_page, lines),
        a if a == &HALF_PAGE_UP => view.page(Direction::Up, half_page, lines),
        a if a == &SCROLL_DOWN => view.scroll(Direction::Down, step, lines),
        a if a == &SCROLL_UP => view.scroll(Direction::Up, step, lines),
        _ => return false,
    }

    true
}

impl App {
    /// Moves `count` siblings in `direction`, as far as there is one; does nothing while a page or
    /// the feed holds the keys.
    fn go_to_sibling(&mut self, direction: Direction, count: Option<NonZeroUsize>) {
        if self.active_region() != Region::Tree || self.is_feed_active() {
            return;
        }

        let start = self.view.cursor();
        let row = iter::successors(Some(start), |&row| sibling(&self.rows, row, direction))
            .take(count.map_or(1, NonZeroUsize::get).saturating_add(1))
            .last();
        if let Some(row) = row {
            self.view.move_to(row, self.tree_lines());
        }
    }

    /// Goes back from a page, or folds the peek under the cursor's file, or collapses the expanded
    /// folder under the cursor, or else moves to its parent folder.
    fn close_node(&mut self) {
        if self.leave_page() || (self.is_peek_on_cursor() && self.fold_peek()) {
            return;
        }
        let Some(id) = self.cursor_node() else { return };
        if self.tree.node(id).is_expanded() {
            self.tree.collapse(id);
            self.claim_fold(id);
            self.refresh_rows(Some(id));
        } else {
            self.refresh_rows(self.tree.parent(id));
        }
    }

    /// Expands the folder under the cursor; opens a peek under a file or a symlink, or its page
    /// when it already has a peek or shows beside the tree. Does nothing on a page.
    pub(super) fn open(&mut self, fs: &impl Fs) {
        if self.active_region() == Region::Page {
            return;
        }
        let Some(id) = self.cursor_node() else { return };
        if self.tree.node(id).kind() == &Kind::Dir {
            self.expand(id, fs);
            self.claim_fold(id);
            self.refresh_rows(Some(id));
        } else if self.is_page_shown() || self.is_peek_on_cursor() {
            self.enter_page();
        } else {
            self.reflow(|app| app.open_peek(id));
        }
    }

    /// Opens or closes the folder under the cursor, or opens the page of a file.
    fn open_whole(&mut self, fs: &impl Fs) {
        let Some(id) = self.cursor_node() else { return };
        if self.active_region() == Region::Tree && self.tree.node(id).kind() == &Kind::Dir {
            self.flip_fold(self.cursor(), fs);
        } else {
            self.enter_page();
        }
    }

    /// Re-roots the tree one folder up with the cursor on the old root, and stops following the
    /// agent.
    fn navigate_up(&mut self, fs: &impl Fs) {
        let old_root = self.tree.root().to_path_buf();
        let Some(parent) = old_root.parent() else {
            return;
        };

        if self.re_root(parent, Some(&old_root), fs) {
            self.claim_root();
        }
    }

    /// Re-roots the tree at `dir`, with the cursor on `keep` when the new tree shows it, else on
    /// the first row; the sort order and name filter carry over, the old tree's expansion and git
    /// statuses don't. Logs and returns false, leaving the tree as it is, when `dir` cannot be
    /// listed.
    // ponytail: `root_at_agent` reopens folders for the agent's moves; do the same here if users
    // miss them. The watcher's git folder stays the startup worktree's, so after a re-root into
    // another worktree or repo only the git poll sees commits made outside the agent.
    pub(super) fn re_root(&mut self, dir: &Path, keep: Option<&Path>, fs: &impl Fs) -> bool {
        let mut tree = match Tree::new(dir, self.tree.sort(), fs) {
            Ok(tree) => tree,
            Err(error) => {
                tracing::warn!(path = %dir.display(), %error, "listing a folder failed");
                return false;
            }
        };
        tree.set_name_filter(self.tree.name_filter().clone());
        let keep = keep
            .filter(|path| !tree.hides(path))
            .and_then(|path| tree.find(path));
        self.search.drop_hidden(&tree);
        self.tree = tree;
        // Their ids name nodes of the old tree.
        self.rows.clear();
        self.repo = None;
        self.request_git();
        self.guards_request = Some(self.root().to_path_buf());

        self.refresh_rows(keep);
        // refresh_rows keeps the old index without a keep; a new root starts at the top.
        if keep.is_none() {
            self.view.move_to(0, self.tree_lines());
        }

        true
    }

    /// Drops what belonged to the old root after a re-root: both searches, and the file that shows
    /// unless it follows the cursor.
    pub(super) fn clear_root_views(&mut self) {
        self.clear_search();
        self.clear_grep();
        self.close_file();
        self.leave_feed();
    }
}
