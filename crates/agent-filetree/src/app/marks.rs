//! Marking rows, one at a time or as a range, for the actions that act on several paths.

use std::collections::BTreeSet;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use agent_filetree::keymap::Action;

use super::{App, Flow, Notice};

const MARK: Action = Action {
    name: "mark",
    default_keys: &["v"],
    description: "mark or unmark the row",
};
const MARK_RANGE: Action = Action {
    name: "mark_range",
    default_keys: &["V"],
    description: "start a marked range",
};
const EXTEND_DOWN: Action = Action {
    name: "extend_down",
    default_keys: &["J"],
    description: "extend the range down",
};
const EXTEND_UP: Action = Action {
    name: "extend_up",
    default_keys: &["K"],
    description: "extend the range up",
};
pub(super) const CLEAR_MARKS: Action = Action {
    name: "clear_marks",
    default_keys: &["<Esc>"],
    description: "clear the marks, or end the search",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] =
    &[&MARK, &MARK_RANGE, &EXTEND_DOWN, &EXTEND_UP, &CLEAR_MARKS];

/// The most paths that can be marked at once.
pub const MAX_MARKS: usize = 100;

/// Performs `action` when it is one of this module's; extending moves `count` rows.
pub(super) fn perform(app: &mut App, action: &Action, count: Option<NonZeroUsize>) -> Option<Flow> {
    let cursor = app.cursor();
    let step = count.map_or(1, NonZeroUsize::get);
    match action {
        a if a == &MARK => app.toggle_mark_at(cursor),
        a if a == &MARK_RANGE => app.start_range_at(cursor),
        a if a == &EXTEND_DOWN => app.extend_marks_to(cursor.saturating_add(step)),
        a if a == &EXTEND_UP => app.extend_marks_to(cursor.saturating_sub(step)),
        a if a == &CLEAR_MARKS && app.marks.is_empty() => {
            if app.search.is_active() {
                app.clear_search();
            } else {
                app.close_beside();
            }
        }
        a if a == &CLEAR_MARKS => app.clear_marks(),
        _ => return None,
    }

    Some(Flow::Redraw)
}

/// The marked paths, at most `MAX_MARKS`, and the range `J`, `K` and Shift-click extend.
// ponytail: marks of deleted paths stay until cleared; pruning them in App::apply_changes
// needs an Fs stat, since Tree::find sees only loaded nodes.
#[derive(Debug, Default, Clone)]
pub struct Marks {
    paths: BTreeSet<PathBuf>,
    range: Option<Range>,
}

#[derive(Debug, Clone)]
struct Range {
    anchor: PathBuf,
    /// The marks from before the range started, which it adds to.
    base: BTreeSet<PathBuf>,
}

/// A mark the cap refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Capped;

impl Marks {
    pub fn len(&self) -> usize {
        self.paths.len()
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    pub fn contains(&self, path: &Path) -> bool {
        self.paths.contains(path)
    }

    /// The marked paths, in path order.
    pub fn iter(&self) -> impl Iterator<Item = &Path> {
        self.paths.iter().map(PathBuf::as_path)
    }

    /// Marks or unmarks `path` and makes it the anchor of a range over the marks after it.
    fn toggle(&mut self, path: PathBuf) -> Result<(), Capped> {
        if !self.paths.remove(&path) {
            if self.paths.len() >= MAX_MARKS {
                return Err(Capped);
            }
            self.paths.insert(path.clone());
        }
        self.range = Some(Range {
            anchor: path,
            base: self.paths.clone(),
        });

        Ok(())
    }

    /// Starts a range at `anchor`, adding to the marks there are, and marks it.
    fn start_range(&mut self, anchor: PathBuf) -> Result<(), Capped> {
        self.range = Some(Range {
            anchor: anchor.clone(),
            base: self.paths.clone(),
        });
        self.set_span([anchor])
    }

    fn anchor(&self) -> Option<&Path> {
        self.range.as_ref().map(|range| range.anchor.as_path())
    }

    /// Sets the marks to the range's base plus `span`, given outward from the anchor, so the
    /// cap refuses the rows farthest from it.
    fn set_span(&mut self, span: impl IntoIterator<Item = PathBuf>) -> Result<(), Capped> {
        let range = self
            .range
            .as_ref()
            .expect("a range is started before it is extended");

        self.paths.clone_from(&range.base);
        let mut result = Ok(());
        for path in span {
            if self.paths.len() >= MAX_MARKS && !self.paths.contains(&path) {
                result = Err(Capped);
                break;
            }
            self.paths.insert(path);
        }

        result
    }

    /// Forgets the range, keeping the marks.
    pub(super) fn drop_range(&mut self) {
        self.range = None;
    }

    fn clear(&mut self) {
        *self = Self::default();
    }
}

impl App {
    pub fn marks(&self) -> &Marks {
        &self.marks
    }

    pub(super) fn toggle_mark_at(&mut self, row: usize) {
        let Some(path) = self.row_path(row) else {
            return;
        };
        let result = self.marks.toggle(path);
        self.after_marking(row, result);
    }

    pub(super) fn start_range_at(&mut self, row: usize) {
        let Some(path) = self.row_path(row) else {
            return;
        };
        let result = self.marks.start_range(path);
        self.after_marking(row, result);
    }

    /// Marks the rows from the range's anchor to `row`, clamped to the last row, first
    /// starting a range at the cursor when there is none or its anchor is not on a visible row.
    pub(super) fn extend_marks_to(&mut self, row: usize) {
        let Some(last_row) = self.rows.len().checked_sub(1) else {
            return;
        };
        let row = row.min(last_row);

        let anchor_row = self
            .marks
            .anchor()
            .and_then(|anchor| self.tree.find(anchor))
            .and_then(|id| self.rows.iter().position(|r| r.id == id));
        let anchor_row = if let Some(anchor_row) = anchor_row {
            anchor_row
        } else {
            let cursor = self.cursor();
            self.start_range_at(cursor);
            cursor
        };

        // Outward from the anchor, so the cap's refusal stops the path building.
        let (rows, tree) = (&self.rows, &self.tree);
        let span = (0..=anchor_row.abs_diff(row))
            .map(|i| {
                if row >= anchor_row {
                    anchor_row + i
                } else {
                    anchor_row - i
                }
            })
            .map(|r| tree.path(rows[r].id));
        let result = self.marks.set_span(span);
        self.after_marking(row, result);
    }

    pub(super) fn clear_marks(&mut self) {
        self.marks.clear();
    }

    /// Moves the cursor to `row` and shows the notice when the cap refused a mark.
    fn after_marking(&mut self, row: usize, result: Result<(), Capped>) {
        self.view.move_to(row, self.tree_lines());
        if result == Err(Capped) {
            self.notice = Some(Notice::MarkLimit);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use agent_filetree::tree::{SortOrder, Tree};
    use agent_filetree::watch::Changes;

    use super::*;
    use crate::app::tests::{app, app_with_tree, feed, marked};
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs::{self, MemFs};

    fn flat_app(fs: &MemFs) -> App {
        app_with_tree(Tree::new(Path::new("/w"), SortOrder::default(), fs).unwrap())
    }

    #[test]
    fn v_toggles_the_cursor_rows_mark() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        feed(&mut app, "jv", &fs);
        assert_eq!(marked(&app), [1]);

        feed(&mut app, "v", &fs);
        assert!(app.marks().is_empty());
    }

    #[test]
    fn each_esc_cancels_a_count_or_clears_the_marks_or_ends_the_search() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "/crates<CR>v5", &fs);

        let after_each = [(); 3].map(|()| {
            feed(&mut app, "<Esc>", &fs);
            (app.marks().len(), app.search().is_active())
        });

        assert_eq!(after_each, [(1, true), (0, true), (0, false)]);
    }

    #[test]
    fn capital_j_and_k_extend_and_shrink_a_range() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        feed(&mut app, "jV3J", &fs);
        assert_eq!(marked(&app), [1, 2, 3, 4]);
        assert_eq!(app.cursor(), 4);

        feed(&mut app, "2K", &fs);
        assert_eq!(marked(&app), [1, 2]);

        feed(&mut app, "K", &fs);
        assert_eq!(marked(&app), [1]);

        feed(&mut app, "K", &fs);
        assert_eq!(marked(&app), [0, 1]);
    }

    #[test]
    fn a_range_keeps_the_marks_made_before_it() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        feed(&mut app, "v3jVJ", &fs);

        assert_eq!(marked(&app), [0, 3, 4]);
    }

    #[test]
    fn extending_without_a_range_starts_one_at_the_cursor() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        feed(&mut app, "2j2J", &fs);

        assert_eq!(marked(&app), [2, 3, 4]);
    }

    #[test]
    fn v_sets_the_anchor_a_later_j_extends_from() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        feed(&mut app, "V2Jjv", &fs);
        assert_eq!(marked(&app), [0, 1, 2, 3]);

        feed(&mut app, "J", &fs);
        assert_eq!(marked(&app), [0, 1, 2, 3, 4]);
    }

    #[test]
    fn esc_clears_every_mark() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        feed(&mut app, "V3J<Esc>", &fs);
        assert!(app.marks().is_empty());

        feed(&mut app, "J", &fs);
        assert_eq!(marked(&app), [3, 4]);
    }

    #[test]
    fn esc_after_a_pending_prefix_keeps_the_marks() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        feed(&mut app, "vz<Esc>", &fs);

        assert_eq!(app.marks().len(), 1);
    }

    #[test]
    fn marks_stop_at_one_hundred_with_a_notice() {
        let fs = test_fs::flat_fs(120);
        let mut app = flat_app(&fs);
        app.set_viewport(5);

        feed(&mut app, "V119J", &fs);
        assert_eq!(app.marks().len(), 100);
        assert_eq!(app.notice(), Some(Notice::MarkLimit));

        feed(&mut app, "v", &fs);
        assert_eq!(app.marks().len(), 100);
        assert_eq!(app.notice(), Some(Notice::MarkLimit));

        feed(&mut app, "ggv", &fs);
        assert_eq!(app.marks().len(), 99);
        assert_eq!(app.notice(), None);
    }

    #[test]
    fn esc_clears_the_marks_once_every_row_has_gone() {
        let mut fs = test_fs::flat_fs(2);
        let mut app = flat_app(&fs);
        feed(&mut app, "v", &fs);
        fs = test_fs::flat_fs(0);
        let changed = AppEvent::Changed(Changes {
            rescan: true,
            ..Changes::default()
        });
        flow_for_event(&mut app, changed, &fs);
        assert_eq!(app.rows().len(), 0);

        feed(&mut app, "<Esc>", &fs);

        assert!(app.marks().is_empty());
    }

    #[test]
    fn marks_survive_folds_sorts_and_navigate_up() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "4jv", &fs);
        let path = app.tree().path(app.rows()[4].id);

        feed(&mut app, "zMomzR-", &fs);

        assert_eq!(app.marks().len(), 1);
        assert!(app.marks().contains(&path));
    }

    #[test]
    fn the_notice_clears_on_the_next_key() {
        let fs = test_fs::flat_fs(101);
        let mut app = flat_app(&fs);
        feed(&mut app, "V100J", &fs);
        assert_eq!(app.notice(), Some(Notice::MarkLimit));

        let flow = feed(&mut app, "Z", &fs);

        assert_eq!(flow, Flow::Redraw);
        assert_eq!(app.notice(), None);
    }
}
