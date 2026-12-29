//! Stepping through the files the agent changed, and through the changes in each.

use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use agent_filetree::keymap::Action;
use agent_filetree::tree::Fs;
use agent_filetree_core::Badge;

use super::page::Landing;
use super::step::{Direction, step};
use super::{App, Flow, Notice};

pub const NEXT_CHANGED: Action = Action {
    name: "next_changed",
    default_keys: &["w", "]f"],
    description: "next file the agent changed",
};
pub(super) const PREV_CHANGED: Action = Action {
    name: "prev_changed",
    default_keys: &["b", "[f"],
    description: "previous file the agent changed",
};
pub(super) const NEXT_CHANGE: Action = Action {
    name: "next_change",
    default_keys: &["]c"],
    description: "next change, then the next changed file",
};
pub(super) const PREV_CHANGE: Action = Action {
    name: "prev_change",
    default_keys: &["[c"],
    description: "previous change, then the file before",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&NEXT_CHANGED, &PREV_CHANGED, &NEXT_CHANGE, &PREV_CHANGE];

/// Performs `action` when it is one of this module's.
pub(super) fn perform(
    app: &mut App,
    action: &Action,
    count: Option<NonZeroUsize>,
    fs: &impl Fs,
) -> Option<Flow> {
    let direction = match action {
        a if a == &NEXT_CHANGED => Direction::Next,
        a if a == &PREV_CHANGED => Direction::Prev,
        a if a == &NEXT_CHANGE => return Some(app.step_change(Direction::Next, fs)),
        a if a == &PREV_CHANGE => return Some(app.step_change(Direction::Prev, fs)),
        _ => return None,
    };
    app.leave_feed();
    let files = owned(&app.files_to_visit());
    if files.is_empty() {
        app.notice = Some(Notice::NoAgentFile);
        return Some(Flow::Redraw);
    }

    app.step_through(files, direction, count.map_or(1, NonZeroUsize::get), fs);

    Some(Flow::Redraw)
}

/// A file among those `w` visits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileToVisit {
    pub path: PathBuf,
    /// Its place among them in row order, from 1.
    pub nth: usize,
    pub of: usize,
}

impl App {
    /// Goes to the next change of the page, Neovim or the peek under the cursor, then to the next file
    /// `w` visits. With none open, starts at the cursor's file if it has changes.
    fn step_change(&mut self, direction: Direction, fs: &impl Fs) -> Flow {
        if self.inspected().is_some() {
            self.step_page(direction);
            return Flow::Redraw;
        }
        self.leave_feed();
        if self.step_nvim(direction) {
            return Flow::Redraw;
        }

        let is_open = self.is_page_shown() || self.is_peek_on_cursor();
        // Its changes are not known yet, and leaving would skip them.
        if is_open && self.is_file_loading() {
            return Flow::Continue;
        }
        let has_stepped = if self.is_page_shown() {
            self.step_page(direction)
        } else {
            is_open && self.step_peek(direction)
        };
        if has_stepped {
            return Flow::Redraw;
        }

        if is_open || !self.is_cursor_changed() {
            return self.step_changed_file(direction, fs);
        }
        self.open_first_change(direction);

        Flow::Redraw
    }

    /// Goes to the next file `w` visits, at its first change on the way there.
    pub(super) fn step_changed_file(&mut self, direction: Direction, fs: &impl Fs) -> Flow {
        let files = owned(&self.files_to_visit());
        if files.is_empty() {
            self.notice = Some(Notice::NoAgentFile);
            return Flow::Redraw;
        }
        self.step_through(files, direction, 1, fs);
        self.open_first_change(direction);

        Flow::Redraw
    }

    fn open_first_change(&mut self, direction: Direction) {
        self.open_change(match direction {
            Direction::Next => Landing::Change(0),
            Direction::Prev => Landing::LastChange,
        });
    }

    /// The place of `path` among the files `w` visits; `None` when it is not one of them.
    pub fn file_to_visit(&self, path: &Path) -> Option<FileToVisit> {
        let files = self.files_to_visit();
        let is_before = |file: &&&Path| self.tree.row_order(file, path).is_lt();

        files.contains(&path).then(|| FileToVisit {
            path: path.to_path_buf(),
            nth: 1 + files.iter().filter(is_before).count(),
            of: files.len(),
        })
    }

    /// Whether `w` goes to another file from the page's.
    pub(super) fn has_next_file_to_visit(&self) -> bool {
        self.shown_path()
            .is_some_and(|from| self.has_file_to_visit_past(Some(from)))
    }

    /// Whether `w` visits a file other than `from`.
    pub(super) fn has_file_to_visit_past(&self, from: Option<&Path>) -> bool {
        self.files_to_visit().iter().any(|&file| Some(file) != from)
    }

    /// The file `w` goes to from the page's; `None` when it would stay.
    pub fn next_file_to_visit(&self) -> Option<FileToVisit> {
        let from = self.shown_path()?;
        let files = self.files_to_visit();
        let next = step(&files, from, Direction::Next, |a, b| {
            self.tree.row_order(a, b)
        })?;

        (next != from).then(|| self.file_to_visit(next)).flatten()
    }

    /// The files under the root the agent changed, or those it read when it changed none.
    fn files_to_visit(&self) -> Vec<&Path> {
        // The family's own badges, since `shown_badges` may own the ones it returns.
        let (read, changed): (Vec<_>, Vec<_>) = self
            .shown_family()
            .into_iter()
            .flat_map(|family| &family.badges)
            .filter(|(_, file)| self.sections.activity.shows_badge(file.badge))
            .filter(|(path, _)| self.has_place_for(path))
            .partition(|(_, file)| file.badge == Badge::Read);
        let files = if changed.is_empty() { read } else { changed };

        files.into_iter().map(|(path, _)| path.as_path()).collect()
    }

    /// How many files under the root the agent changed in its last turn; `None` when it changed
    /// none, while the turn goes on, and once the user has acted since its end.
    pub(super) fn changed_last_turn(&self) -> Option<usize> {
        let family = self.shown_family()?;
        let turn_end = family.last_turn_end()?;
        let turn_start = family.turn_start();
        if turn_start == Some(turn_end) || self.has_acted_since(turn_end) {
            return None;
        }

        let changed = self
            .shown_badges()?
            .iter()
            .filter(|(path, _)| self.has_place_for(path))
            .filter_map(|(_, file)| file.changed_at)
            .filter(|&at| turn_start.is_none_or(|start| at > start))
            .count();

        (changed > 0).then_some(changed)
    }

    /// Whether the tree can show `path`.
    pub(super) fn has_place_for(&self, path: &Path) -> bool {
        path.starts_with(self.root()) && !self.tree.hides(path)
    }
}

fn owned(files: &[&Path]) -> Vec<PathBuf> {
    files.iter().map(|file| file.to_path_buf()).collect()
}

#[cfg(test)]
mod tests {
    use agent_filetree_core::{Activity, WriteKind};

    use super::*;
    use crate::app::Region;
    use crate::app::preview::tests::{answer, diff_of};
    use crate::app::shimmer::tests::{ended_edit_of, hear, read_of, touch};
    use crate::app::tests::{app, feed};
    use crate::test_fs::{self, NOW_MS};

    /// The path under the cursor, below the root.
    fn cursor_file(app: &App) -> String {
        let path = app.row_path(app.cursor()).unwrap();
        path.strip_prefix(app.root()).unwrap().display().to_string()
    }

    /// The files the cursor is on after each press in `keys`.
    fn visits(app: &mut App, keys: &[&str]) -> Vec<String> {
        keys.iter()
            .map(|key| {
                feed(app, key, &test_fs::fixture_fs());
                cursor_file(app)
            })
            .collect()
    }

    fn deleted(file: &str, at: u64) -> Activity {
        Activity {
            call_id: "call_delete".into(),
            write_kind: Some(WriteKind::Deleted),
            ..ended_edit_of(file, at)
        }
    }

    #[test]
    fn w_and_b_step_through_changed_files_in_row_order_and_wrap() {
        let mut app = app();
        touch(&mut app, ended_edit_of("README.md", NOW_MS));
        hear(&mut app, read_of("modified.rs", NOW_MS));
        hear(&mut app, ended_edit_of("docs/config.md", NOW_MS));

        assert_eq!(
            visits(&mut app, &["gg", "w", "w", "w", "b"]),
            [
                ".git",
                "docs/config.md",
                "README.md",
                "docs/config.md",
                "README.md"
            ]
        );
        assert_eq!(visits(&mut app, &["gg", "2w"])[1], "README.md");
    }

    #[test]
    fn w_reaches_a_deleted_file_in_a_closed_folder() {
        let mut app = app();
        touch(&mut app, deleted("docs/gone.md", NOW_MS));

        assert_eq!(visits(&mut app, &["gg", "w"])[1], "docs/gone.md");
    }

    #[test]
    fn w_steps_through_the_files_the_agent_read_when_it_changed_none() {
        let mut app = app();
        touch(&mut app, read_of("README.md", NOW_MS));

        assert_eq!(visits(&mut app, &["gg", "w"])[1], "README.md");
    }

    #[test]
    fn w_says_so_when_the_agent_touched_no_file_here() {
        let mut app = app();
        assert_eq!(visits(&mut app, &["j", "w"])[1], "crates");
        assert_eq!(app.notice(), Some(Notice::NoAgentFile));
    }

    #[test]
    fn w_takes_an_open_page_along() {
        let mut app = app();
        touch(&mut app, ended_edit_of("README.md", NOW_MS));
        hear(&mut app, ended_edit_of("docs/config.md", NOW_MS));

        feed(&mut app, "G<CR>", &test_fs::fixture_fs());
        app.take_preview_request();

        assert_eq!(visits(&mut app, &["w"]), ["docs/config.md"]);
        assert_eq!(app.active_region(), Region::Page);
        let shown = app.take_preview_request().unwrap().path;
        assert_eq!(shown, app.root().join("docs/config.md"));
    }

    /// An app on README.md, the second of two files the agent edited, with a diff of two changes
    /// open by `open`.
    fn on_a_diff(open: &str) -> App {
        let mut app = app();
        app.set_viewport(20);
        touch(&mut app, ended_edit_of("README.md", NOW_MS));
        hear(&mut app, ended_edit_of("docs/config.md", NOW_MS));
        feed(&mut app, open, &test_fs::fixture_fs());
        load(&mut app);
        app
    }

    /// Answers a request with a diff of two changes, on lines 1 and 11.
    fn load(app: &mut App) {
        answer(app, diff_of(&["one", "two"]));
        app.lay_out_page(34, 20);
    }

    /// The file under the cursor and the line its peek or page is at.
    fn place(app: &App) -> (String, usize) {
        let path = app.row_path(app.cursor()).unwrap();
        let line = app.preview_line(&path).map_or(0, NonZeroUsize::get);
        (cursor_file(app), line)
    }

    #[test]
    fn the_change_keys_step_through_a_file_and_on_to_the_next() {
        for open in ["Gl", "G<CR>"] {
            let mut app = on_a_diff(open);
            let fs = test_fs::fixture_fs();
            let mut seen = vec![place(&app)];

            for key in ["]c", "]c", "[c", "[c"] {
                feed(&mut app, key, &fs);
                if app.is_file_loading() || app.preview_content().is_none() {
                    load(&mut app);
                }
                seen.push(place(&app));
            }

            let expected = [
                ("README.md", 1),
                ("README.md", 11),
                ("docs/config.md", 1),
                ("README.md", 11),
                ("README.md", 1),
            ];
            assert_eq!(
                seen,
                expected.map(|(file, line)| (file.to_owned(), line)),
                "{open}"
            );
        }
    }

    #[test]
    fn a_change_key_waits_for_the_file_it_went_to() {
        for open in ["Gl", "G<CR>"] {
            let mut app = on_a_diff(open);

            feed(&mut app, "]c]c]c]c", &test_fs::fixture_fs());
            load(&mut app);

            assert_eq!(place(&app), ("docs/config.md".to_owned(), 1), "{open}");
        }
    }

    #[test]
    fn a_change_key_in_the_tree_opens_the_peek_of_the_next_changed_file() {
        let mut app = app();
        touch(&mut app, ended_edit_of("README.md", NOW_MS));

        feed(&mut app, "gg]c", &test_fs::fixture_fs());
        load(&mut app);

        assert_eq!(place(&app), ("README.md".to_owned(), 1));
        assert!(app.is_peek_on_cursor());
    }

    #[test]
    fn a_pages_file_knows_its_place_and_the_next_one() {
        let app = on_a_diff("G<CR>");

        let here = app.file_to_visit(&app.root().join("README.md")).unwrap();
        let next = app.next_file_to_visit().unwrap();

        assert_eq!((here.nth, here.of), (2, 2));
        assert_eq!(
            (next.path, next.nth),
            (app.root().join("docs/config.md"), 1)
        );
        assert!(app.has_next_file_to_visit());
    }

    #[test]
    fn the_page_of_the_only_changed_file_has_no_next_one() {
        let mut app = app();
        touch(&mut app, ended_edit_of("README.md", NOW_MS));

        feed(&mut app, "G<CR>", &test_fs::fixture_fs());

        assert_eq!(app.next_file_to_visit(), None);
        assert!(!app.has_next_file_to_visit());
    }
}
