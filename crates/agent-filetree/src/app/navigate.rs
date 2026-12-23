//! Moving the cursor, scrolling the tree view, and the tree keys that open, close and
//! re-root folders.

use std::num::NonZeroUsize;
use std::path::Path;

use agent_filetree::keymap::Action;
use agent_filetree::tree::{Fs, Kind, Tree};

use super::view::{Direction, View};
use super::{App, Flow};

pub(super) const DOWN: Action = Action {
    name: "down",
    default_keys: &["j"],
    group: "Move",
    description: "move down",
};
pub(super) const UP: Action = Action {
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
pub(super) const CLOSE_NODE: Action = Action {
    name: "close_node",
    default_keys: &["h"],
    group: "Tree",
    description: "collapse, or go to parent",
};
pub(super) const OPEN: Action = Action {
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
/// count, and the tree actions ignore it. While inspect is open, the half-page and scroll
/// actions scroll it, and the rest still move the feed's cursor.
pub(super) fn perform(
    app: &mut App,
    action: &Action,
    count: Option<NonZeroUsize>,
    fs: &impl Fs,
) -> Option<Flow> {
    let scrolls = [&HALF_PAGE_DOWN, &HALF_PAGE_UP, &SCROLL_DOWN, &SCROLL_UP].contains(&action);
    let (view, len) = if scrolls && app.inspected().is_some() {
        app.inspect_view()
    } else {
        app.active_view()
    };
    if move_view(view, len, action, count) {
        return Some(Flow::Redraw);
    }

    match action {
        a if a == &CLOSE_NODE => app.close_node(),
        a if a == &OPEN => app.open(fs),
        a if a == &NAVIGATE_UP => app.navigate_up(fs),
        _ => return None,
    }

    Some(Flow::Redraw)
}

/// Moves or scrolls `view` over `len` rows when `action` is a Move action, and says whether
/// it was one.
pub(super) fn move_view(
    view: &mut View,
    len: usize,
    action: &Action,
    count: Option<NonZeroUsize>,
) -> bool {
    let typed_count = count.map(NonZeroUsize::get);
    let step = typed_count.unwrap_or(1);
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
        _ => return false,
    }

    true
}

impl App {
    /// In the preview, returns the keys to the tree; in the tree, collapses the expanded
    /// folder under the cursor, or else moves to its parent folder.
    fn close_node(&mut self) {
        if self.leave_preview() {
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

    /// Expands the folder under the cursor; on a file or a symlink, shows the preview and
    /// moves the keys into it.
    pub(super) fn open(&mut self, fs: &impl Fs) {
        let Some(id) = self.cursor_node() else { return };
        if self.tree.node(id).kind() != &Kind::Dir {
            self.enter_preview();
            return;
        }
        self.expand(id, fs);
        self.claim_fold(id);
        self.refresh_rows(Some(id));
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
            self.view.move_to(0, self.rows.len());
        }

        true
    }

    /// Drops what belonged to the old root after a re-root: both searches and the preview.
    pub(super) fn clear_root_views(&mut self) {
        self.clear_search();
        self.clear_grep();
        self.leave_preview();
        self.leave_feed();
    }
}
