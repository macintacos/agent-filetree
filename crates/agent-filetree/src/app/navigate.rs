//! Moving the cursor, scrolling the tree view, and the tree keys that open, close and
//! re-root folders.

use std::iter;
use std::num::NonZeroUsize;
use std::path::Path;

use agent_filetree::keymap::Action;
use agent_filetree::tree::{Fs, Kind, Row, Tree};

use super::frame_clock::FrameClock;
use super::glide::Glide;
use super::page::Page;
use super::preview::Region;
use super::row_lines::RowLines;
use super::step;
use super::view::{Direction, View};
use super::watcher_health::WatcherHealth;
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
    description: "expand, or peek, then page, then window",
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
    let step = count.map_or(1, NonZeroUsize::get);
    let moved_by_fields = match action {
        a if a == &DOWN => app.move_by_fields(Direction::Down, step),
        a if a == &UP => app.move_by_fields(Direction::Up, step),
        _ => false,
    };
    if moved_by_fields {
        return Some(Flow::Redraw);
    }

    let has_page_keys = app.is_page_open() && !app.are_keys_on_feed_lines();
    if has_page_keys && move_by_lines(app.page_mut(), action, count) {
        return Some(Flow::Redraw);
    }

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

/// Moves the cursor of `page` when `action` goes by the file's lines there and not by the page's
/// rows, and says whether it did.
fn move_by_lines(page: &mut Page, action: &Action, count: Option<NonZeroUsize>) -> bool {
    let step = count.map_or(1, NonZeroUsize::get);
    match (action, count) {
        (a, _) if a == &DOWN => page.step_lines(step::Direction::Next, step),
        (a, _) if a == &UP => page.step_lines(step::Direction::Prev, step),
        (a, Some(number)) if a == &TOP || a == &BOTTOM => return page.go_to_line(number),
        _ => return false,
    }

    true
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

    /// Scrolls so that the row of the folder the cursor's row is in shows too, when both fit.
    pub(super) fn show_folder(&mut self) {
        let cursor = self.view.cursor();
        let Some(row) = self.rows.get(cursor) else {
            return;
        };

        let folder = self.rows[..cursor]
            .iter()
            .rposition(|above| above.depth < row.depth);
        let lines = self.tree_lines();
        if let Some(folder) = folder
            && lines.end_of(cursor) - lines.line_of(folder) <= self.view.height().get()
        {
            self.view.lead_with(folder, lines);
        }
    }

    /// Goes back from a page, or folds the peek under the cursor's file, or collapses the expanded
    /// folder under the cursor with those that share its row, or else moves to its parent folder. From
    /// the row for what a folder leaves out, it moves to that folder.
    fn close_node(&mut self) {
        if self.leave_page() || (self.is_peek_on_cursor() && self.fold_peek()) {
            return;
        }
        let Some(&row) = self.rows.get(self.cursor()) else {
            return;
        };
        let id = row.id;
        if row.is_rest() {
            if let Some(folder) = self.row_of_node(id) {
                self.view.move_to(folder, self.tree_lines());
            }
        } else if self.tree.node(id).is_expanded() || self.tree.nodes_on(&row).nth(1).is_some() {
            let top = self.collapse_row_of(id);
            self.refresh_rows(Cause::User(Some(top)));
        } else {
            self.refresh_rows(self.tree.parent(id));
        }
    }

    /// Expands the folder under the cursor; opens a peek under a file or a symlink, or its page
    /// when it already has a peek or shows beside the tree. On a page, shows it across the window.
    pub(super) fn open(&mut self, fs: &impl Fs) {
        if self.active_region() == Region::Page {
            return self.climb();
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
    /// the first row, and finds the project of the new root; the sort order and name filter carry
    /// over, the old tree's expansion and git statuses don't. Logs and returns false, leaving the
    /// tree as it is, when `dir` cannot be listed.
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
        self.note_project(fs);
        self.arrival = Some(FrameClock::default());
        self.glide = Glide::default();
        // Their ids name nodes of the old tree.
        self.rows.clear();
        self.repo = None;
        self.watcher_health = WatcherHealth::default();
        self.request_git();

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

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use agent_filetree::follow::Followed;
    use agent_filetree::search::Found;
    use agent_filetree::tree::SortOrder;
    use agent_filetree_core::Prompted;

    use super::*;
    use crate::app::preview::tests::{answer, diff_of};
    use crate::app::shimmer::tests::{ended_edit_of, hear, read_of, touch};
    use crate::app::tests::{app_with_tree, feed, relative_cursor_path};
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs::{self, MemFs, NOW_MS, ROOT, dir, file};

    /// A root whose folders `big` and `next` hold `f00` to `f09` and `g00` to `g02`, above twenty
    /// files of its own.
    fn tall_fs() -> MemFs {
        let files = |prefix: &str, count: usize| {
            (0..count)
                .map(|i| file(&format!("{prefix}{i:02}"), 1, 1))
                .collect::<Vec<_>>()
        };
        let mut root = vec![dir("big", 1), dir("next", 1)];
        root.extend(files("z", 20));

        MemFs {
            dirs: [
                (PathBuf::from(ROOT), root),
                (Path::new(ROOT).join("big"), files("f", 10)),
                (Path::new(ROOT).join("next"), files("g", 3)),
            ]
            .into(),
            ..MemFs::default()
        }
    }

    /// The tree of [`tall_fs`], eight rows of it on screen and the cursor on the last.
    fn tall_app(fs: &MemFs) -> App {
        let tree = Tree::new(Path::new(ROOT), SortOrder::default(), fs).unwrap();
        let mut app = app_with_tree(tree);
        app.set_viewport(8);
        feed(&mut app, "G", fs);
        app
    }

    /// [`tall_app`] with all of `big` open.
    fn tall_app_with_big_open(fs: &MemFs) -> App {
        let mut app = tall_app(fs);
        feed(&mut app, "gglG", fs);
        app
    }

    /// Has the agent edit `path`, then draws up to `NOW_MS`.
    fn agent_edits(app: &mut App, fs: &MemFs, path: &str) {
        touch(app, ended_edit_of(path, NOW_MS));
        app.advance(test_fs::now(), fs);
    }

    #[test]
    fn a_jump_to_a_file_shows_its_folder_too_while_both_fit() {
        type Jump = fn(&mut App, &MemFs, &str);
        let jumps: [(&str, Jump); 7] = [
            ("the agent", agent_edits),
            ("f", |app, fs, path| {
                agent_edits(app, fs, path);
                feed(app, "Gf", fs);
                app.advance(test_fs::now(), fs);
            }),
            ("w", |app, fs, path| {
                agent_edits(app, fs, path);
                feed(app, "Gw", fs);
            }),
            ("a search", |app, fs, path| {
                // It goes to a match on screen first, so none can be.
                feed(app, "zMG/f", fs);
                let found = Found {
                    generation: app.take_search_job().unwrap().generation,
                    paths: vec![Path::new(ROOT).join(path)],
                    done: true,
                };
                flow_for_event(app, AppEvent::Found(found), fs);
            }),
            ("a picked line", |app, fs, path| {
                let path = Path::new(ROOT).join(path);
                app.open_at(&path, std::num::NonZeroUsize::MIN, fs).unwrap();
            }),
            ("a feed line", |app, fs, path| {
                agent_edits(app, fs, path);
                feed(app, "G<C-w>jl", fs);
            }),
            ("a prompt", |app, fs, path| {
                flow_for_event(app, AppEvent::Followed(test_fs::shows("ses_a", ROOT)), fs);
                let prompts = Followed::Prompts {
                    root: "ses_a".into(),
                    prompts: vec![Prompted {
                        at: NOW_MS,
                        paths: vec![Path::new(ROOT).join(path)],
                    }],
                };
                flow_for_event(app, AppEvent::Followed(prompts), fs);
                app.advance(test_fs::now(), fs);
            }),
        ];

        for (name, jump) in jumps {
            // The file is `big`'s row plus one plus its number; eight rows show.
            for (path, shows_folder) in [("big/f05", true), ("big/f06", true), ("big/f07", false)] {
                let fs = tall_fs();
                let mut app = tall_app_with_big_open(&fs);

                jump(&mut app, &fs, path);

                assert_eq!(relative_cursor_path(&app), Path::new(path), "{name}");
                let shown = app.offset()..app.offset() + 8;
                assert!(shown.contains(&app.cursor()), "{name} to {path}: {shown:?}");
                assert_eq!(
                    shown.contains(&0),
                    shows_folder,
                    "{name} to {path}: {shown:?}"
                );
            }
        }
    }

    #[test]
    fn a_folder_closing_above_the_agents_file_leaves_its_folder_on_screen() {
        let fs = tall_fs();
        let mut app = tall_app(&fs);
        feed(&mut app, "zA", &fs);
        agent_edits(&mut app, &fs, "big/f00");
        hear(&mut app, read_of("next/g02", NOW_MS + 1));
        app.advance(test_fs::now(), &fs);
        let rows = app.rows().len();

        app.advance(test_fs::now() + Duration::from_secs(60), &fs);

        // `f00`, and the row that counts the other nine.
        assert_eq!(app.rows().len(), rows - 2);
        assert_eq!(relative_cursor_path(&app), Path::new("next/g02"));
        assert!(app.offset() <= 1, "`next` is above row {}", app.offset());
    }

    #[test]
    fn a_folder_too_far_above_the_agents_file_to_fit_leaves_the_scroll_alone() {
        let fs = tall_fs();
        let mut app = tall_app_with_big_open(&fs);

        agent_edits(&mut app, &fs, "big/f07");

        // Scrolled up to it from below, with two rows of context.
        assert_eq!(app.offset(), app.cursor() - 2);
    }

    #[test]
    fn the_folder_above_counts_the_lines_of_a_peek() {
        let fs = tall_fs();
        let mut app = tall_app(&fs);
        feed(&mut app, "gglj", &fs);
        assert_eq!(relative_cursor_path(&app), Path::new("big/f00"));
        feed(&mut app, "l", &fs);
        answer(&mut app, diff_of(&["new"]));
        feed(&mut app, "j", &fs);
        assert_eq!(app.folder_above(), None);

        // `big`, `f00` and the first line of its peek scroll off, and `f01` stays on screen.
        let lines = app.tree_lines();
        app.view.wheel(Direction::Down, 3, lines);

        assert_eq!(app.folder_above(), Some(Path::new(ROOT).join("big")));
    }

    #[test]
    fn moving_a_row_scrolls_by_that_row_alone() {
        let fs = tall_fs();
        let mut app = tall_app(&fs);
        agent_edits(&mut app, &fs, "big/f06");
        feed(&mut app, "G", &fs);
        while app.cursor() > app.offset() {
            feed(&mut app, "k", &fs);
        }
        let before = app.offset();

        feed(&mut app, "k", &fs);

        assert_eq!(app.offset(), before - 1);
    }
}
