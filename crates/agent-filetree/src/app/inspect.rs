//! Keeping inspect's diff on the first file or folder the feed cursor's call names.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU16;

use agent_filetree::preview::{Content, PreviewKind};
use agent_filetree_core::Outcome;

use super::App;
use super::loader::Loader;
use super::page::{Body, Page, PageRow, Shape};
use super::view::Direction;
use crate::ui::shown_paths;

/// Inspect's own state; whether it is open is the feed's mode.
#[derive(Debug)]
pub(super) struct InspectState {
    /// The call inspect last followed the feed's cursor to; `None` while it is closed.
    call_id: Option<String>,
    /// Its first path's diff.
    pub(super) diff: Loader,
    /// The call's fields, with the diff under them.
    pub(super) page: Page,
}

impl InspectState {
    pub(super) fn new(width: Arc<AtomicU16>) -> Self {
        Self {
            call_id: None,
            diff: Loader::new(PreviewKind::Diff, width),
            page: Page::new(),
        }
    }
}

/// What the page of a feed line has under its fields: the diff of its call's first path, or why
/// there is none.
#[derive(Debug)]
pub enum DiffBody<'a> {
    /// The call named no file or folder, or was denied and never touched the one it named.
    Absent,
    /// The tree doesn't reach the path, so its diff is never asked for.
    OutsideTree,
    /// Waiting on the worker, and on this pager once it is slow.
    Loading {
        drawing: Option<&'a str>,
    },
    Loaded(&'a Content),
}

impl App {
    /// The diff inspect shows; `None` while inspect is closed.
    pub fn inspect_diff(&self) -> Option<DiffBody<'_>> {
        self.inspected()?;
        let Some(path) = self.inspected_path() else {
            return Some(DiffBody::Absent);
        };

        // The loader catches up with the feed's cursor only in `follow_feed`.
        let loader = Some(&self.inspect.diff).filter(|diff| diff.path() == Some(path));
        let body = if !self.tree.reaches(path) {
            DiffBody::OutsideTree
        } else if let Some(content) = loader.and_then(Loader::content) {
            DiffBody::Loaded(content)
        } else {
            DiffBody::Loading {
                drawing: loader.and_then(Loader::drawing),
            }
        };

        Some(body)
    }

    /// The first file or folder the inspected call names; `None` for a denied call's.
    fn inspected_path(&self) -> Option<&Path> {
        let line = self
            .inspected()
            .filter(|line| !matches!(line.outcome, Outcome::Denied { .. }))?;
        shown_paths(line, self.root()).next().map(PathBuf::as_path)
    }

    /// Whether git ignores the file or folder the page that shows is about.
    pub fn is_page_ignored(&self) -> bool {
        self.page_path()
            .and_then(|path| self.row_of(path))
            .is_some_and(|row| self.rows[row].dimmed)
    }

    /// The file or folder the page that shows is about.
    pub(super) fn page_path(&self) -> Option<&Path> {
        if self.inspected().is_some() {
            self.inspected_path()
        } else {
            self.shown_path()
        }
    }

    /// Lays inspect's page out in a body `width` columns wide and `height` rows tall, the call's
    /// fields taking `fields` rows.
    pub fn lay_out_inspect(&mut self, width: u16, height: usize, fields: usize) {
        let shape = Shape {
            width,
            fields,
            is_committed: false,
            has_next: false,
        };
        let shows_diff = match self.inspect_diff() {
            Some(DiffBody::Absent) | None => None,
            Some(body) => Some(matches!(body, DiffBody::Loaded(_))),
        };

        let inspect = &mut self.inspect;
        inspect.diff.set_width(width);
        let body = match shows_diff {
            Some(true) => Body::of(inspect.diff.content(), width),
            Some(false) => Body::Notice,
            None => Body::Empty,
        };
        inspect.page.lay_out(body, shape, height);
    }

    /// Whether the page's cursor shows: anywhere on a file's page, and on the diff alone on a call's,
    /// because no key acts on a field.
    pub fn is_page_cursor_shown(&self) -> bool {
        self.inspected().is_none() || self.page_cursor_rows().start >= self.first_diff_row()
    }

    /// The row of a call's page its diff starts on; past every row while it has none.
    fn first_diff_row(&self) -> usize {
        let rows = self.inspect.page.rows();
        let first = rows.iter().position(|row| matches!(row, PageRow::Line(_)));

        first.unwrap_or(usize::MAX)
    }

    /// Moves `count` rows from or onto the fields of a call's page: they scroll by until the diff's
    /// first row shows, which takes the cursor. Says whether the move was one of those.
    pub(super) fn move_by_fields(&mut self, direction: Direction, count: usize) -> bool {
        if self.inspected().is_none() {
            return false;
        }

        let first = self.first_diff_row();
        let (view, len) = self.inspect.page.view_mut();
        let into_diff = view.cursor().checked_sub(first);
        match (direction, into_diff) {
            (Direction::Down, None) => {
                let end = view.offset() + view.height().get();
                let hidden = first.saturating_add(1).saturating_sub(end);
                view.scroll(Direction::Down, count.min(hidden), len);
                if let Some(left) = count.checked_sub(hidden + 1) {
                    view.move_to(first + left, len);
                }
            }
            (Direction::Up, None) => view.scroll(Direction::Up, count, len),
            (Direction::Up, Some(rows)) if count > rows => {
                view.move_to(first.saturating_sub(1), len);
                view.scroll(Direction::Up, count - rows - 1, len);
            }
            (Direction::Down | Direction::Up, Some(_)) => return false,
        }

        true
    }

    /// Points inspect's diff at the call under the feed's cursor, a new call showing from the
    /// top, and says whether inspect is open. The `Previewer` runs only the newest job, so the
    /// preview's wait while it is.
    pub(super) fn follow_feed(&mut self) -> bool {
        let Some(line) = self.inspected() else {
            if self.inspect.call_id.take().is_some() {
                self.preview.waits_since = None;
                self.inspect.diff.clear(PreviewKind::Diff);
                self.preview.loader.resume();
            }
            return false;
        };
        let call_id = line.call_id.clone();
        let path = self
            .inspected_path()
            .filter(|path| self.tree.reaches(path))
            .map(Path::to_path_buf);

        if self.inspect.call_id.as_ref() != Some(&call_id) {
            self.inspect.page = Page::new();
        }
        if self.inspect.call_id.replace(call_id).is_none() {
            self.preview.waits_since = None;
            self.preview.loader.suspend();
        }

        let diff = &mut self.inspect.diff;
        if diff.path() != path.as_deref() {
            match path {
                Some(path) => diff.request(path, None),
                None => diff.clear(PreviewKind::Diff),
            }
        }

        true
    }
}

#[cfg(test)]
mod tests {
    use std::assert_matches;

    use agent_filetree::follow::Followed;
    use agent_filetree::git_status::GitRead;
    use agent_filetree::preview::Reading;
    use agent_filetree_core::{Activity, Kind, Phase};
    use crossterm::event::Event;

    use super::*;
    use crate::app::feed::tests::{app_with, call, follow};
    use crate::app::preview::tests::{cursor_path, diff_done, diff_request, done, size};
    use crate::app::tests::feed;
    use crate::app::{AppEvent, Flow, flow_for_event, flow_for_input};
    use crate::test_fs::{self, ROOT};

    fn at(path: &str) -> PathBuf {
        Path::new(ROOT).join(path)
    }

    fn press(app: &mut App, keys: &str) {
        feed(app, keys, &test_fs::fixture_fs());
    }

    /// An app inspecting the newest of `calls`.
    fn inspecting(calls: Vec<Activity>) -> App {
        let mut app = app_with(calls);
        press(&mut app, "<C-w>j<Space>");
        app
    }

    /// How many changes the diff inspect shows has; `None` while it shows none.
    fn shown_changes(app: &App) -> Option<usize> {
        match app.inspect_diff()? {
            DiffBody::Loaded(content) => Some(size(content)),
            _ => None,
        }
    }

    fn git_read(app: &mut App) -> Flow {
        let read = AppEvent::GitRead(GitRead {
            root: PathBuf::from(ROOT),
            repo: None,
        });
        flow_for_event(app, read, &test_fs::fixture_fs())
    }

    fn resize(app: &mut App) {
        flow_for_input(app, &Event::Resize(120, 40), &test_fs::fixture_fs());
    }

    #[test]
    fn inspect_asks_for_the_diff_of_the_first_path_it_names() {
        let mut app = inspecting(vec![Activity {
            paths: vec![PathBuf::from(ROOT), at("crates/core/lib.rs")],
            ..test_fs::activity("1", Kind::Search, Phase::Succeeded)
        }]);

        assert_eq!(diff_request(&mut app), at("crates/core/lib.rs"));
        assert!(app.take_preview_request().is_none());
    }

    #[test]
    fn opening_another_line_cancels_the_last_ones_job_and_drops_its_result() {
        let mut app = inspecting(vec![
            call("1", &["AGENTS.md"]),
            call("2", &["CLAUDE.md"]),
            call("3", &["README.md"]),
        ]);
        app.take_preview_request().expect("a request");

        press(&mut app, "hk<Space>");
        let superseded = app.take_preview_request().expect("a request");
        press(&mut app, "hk<Space>");
        let last = app.take_preview_request().expect("a request");

        assert_eq!(superseded.path, at("CLAUDE.md"));
        assert!(superseded.cancel.is_cancelled());
        assert_eq!(
            app.apply_preview(diff_done(superseded.path, 9)),
            Flow::Continue
        );
        assert_eq!(shown_changes(&app), None);
        assert!(!last.cancel.is_cancelled());
        assert_eq!(app.apply_preview(diff_done(last.path, 3)), Flow::Redraw);
        assert_eq!(shown_changes(&app), Some(3));
    }

    #[test]
    fn a_diff_never_shows_under_another_calls_path() {
        let mut app = inspecting(vec![call("1", &["AGENTS.md"]), call("2", &["README.md"])]);
        let path = diff_request(&mut app);
        app.apply_preview(diff_done(path, 3));

        press(&mut app, "hk<Space>");

        assert_matches!(
            app.inspect_diff(),
            Some(DiffBody::Loading { drawing: None })
        );
    }

    #[test]
    fn a_call_that_named_no_file_asks_for_nothing() {
        let mut app = inspecting(vec![call("1", &["README.md"]), call("2", &[])]);

        assert!(app.take_preview_request().is_none());
        assert_matches!(app.inspect_diff(), Some(DiffBody::Absent));

        press(&mut app, "hk<Space>");
        let job = app.take_preview_request().expect("a request");
        press(&mut app, "hj<Space>");
        assert!(app.take_preview_request().is_none());
        assert!(job.cancel.is_cancelled());
    }

    #[test]
    fn a_denied_call_asks_for_nothing() {
        let mut app = inspecting(vec![Activity {
            phase: Phase::Denied,
            ..call("1", &["README.md"])
        }]);

        assert!(app.take_preview_request().is_none());
        assert_matches!(app.inspect_diff(), Some(DiffBody::Absent));
    }

    #[test]
    fn a_path_the_tree_does_not_reach_asks_for_nothing() {
        for path in ["/etc/hosts", "../other/x", "link-out/x"] {
            let mut app = inspecting(vec![call("1", &[path])]);

            assert!(app.take_preview_request().is_none(), "{path}");
            assert_matches!(app.inspect_diff(), Some(DiffBody::OutsideTree), "{path}");
        }
    }

    #[test]
    fn a_running_calls_diff_is_asked_for_once_it_names_a_file() {
        let started = test_fs::activity("1", Kind::Write, Phase::Started);
        let mut app = inspecting(vec![started.clone()]);
        assert!(app.take_preview_request().is_none());

        let named = Activity {
            paths: vec![at("README.md")],
            ..started
        };
        follow(&mut app, Followed::Activity(vec![named.clone()]));
        assert_eq!(diff_request(&mut app), at("README.md"));

        let ended = Activity {
            phase: Phase::Succeeded,
            ..named
        };
        follow(&mut app, Followed::Activity(vec![ended]));
        assert!(app.take_preview_request().is_none());
    }

    #[test]
    fn a_git_read_and_a_resize_refresh_inspects_diff() {
        let mut app = inspecting(vec![call("1", &["README.md"])]);
        let path = diff_request(&mut app);
        app.apply_preview(diff_done(path.clone(), 3));

        assert_eq!(git_read(&mut app), Flow::Redraw);
        let job = app.take_preview_request().expect("a refresh");
        assert_eq!((&job.path, job.reading), (&path, Reading::Refresh));
        assert_eq!(shown_changes(&app), Some(3));
        app.apply_preview(diff_done(path.clone(), 5));
        assert_eq!(shown_changes(&app), Some(5));

        resize(&mut app);
        assert_eq!(diff_request(&mut app), path);
    }

    #[test]
    fn a_refresh_asked_for_while_loading_runs_once_the_diff_lands() {
        let mut app = inspecting(vec![call("1", &["README.md"])]);
        let path = diff_request(&mut app);

        git_read(&mut app);
        resize(&mut app);
        assert!(app.take_preview_request().is_none());

        app.apply_preview(diff_done(path.clone(), 3));
        assert_eq!(shown_changes(&app), Some(3));
        assert_eq!(diff_request(&mut app), path);

        app.apply_preview(diff_done(path, 5));
        assert_eq!(shown_changes(&app), Some(5));
        assert!(app.take_preview_request().is_none());
    }

    /// Follows the feed, then lays the page out in 34 columns and 10 rows with 5 rows of fields, as
    /// a draw does.
    fn draw(app: &mut App) {
        app.take_preview_request();
        app.lay_out_inspect(34, 10, 5);
    }

    /// An app on the page of an edit of README.md, laid out over a diff of `changes`.
    fn inspecting_changes(changes: usize) -> App {
        let mut app = inspecting(vec![call("1", &["AGENTS.md"]), call("2", &["README.md"])]);
        let path = diff_request(&mut app);
        app.apply_preview(diff_done(path, changes));
        draw(&mut app);
        app
    }

    /// The page's cursor where it shows.
    fn shown_cursor(app: &App) -> Option<usize> {
        app.is_page_cursor_shown()
            .then(|| app.page_cursor_rows().start)
    }

    #[test]
    fn the_cursor_shows_on_the_diff_alone_and_leaves_the_feeds_cursor() {
        let mut app = inspecting_changes(20);
        let cursor = app.feed_cursor();
        assert_eq!(shown_cursor(&app), None);

        // The diff starts on row 7, under 5 fields, a blank row and its heading.
        for (keys, page_cursor) in [
            ("j", Some(7)),
            ("4j", Some(11)),
            ("4k", Some(7)),
            ("k", None),
            ("2j", Some(8)),
            ("5k", None),
            ("<C-d><C-d>", Some(16)),
            ("gg", None),
            // Each change is a line of the file ten after the last, under a heading of its own.
            ("11gg", Some(11)),
            ("1G", Some(8)),
            ("gg", None),
            ("G", Some(app.page_rows().len() - 1)),
        ] {
            press(&mut app, keys);
            assert_eq!(shown_cursor(&app), page_cursor, "{keys}");
            assert_eq!(app.feed_cursor(), cursor, "{keys}");
        }
    }

    #[test]
    fn the_move_keys_scroll_fields_longer_than_the_page_from_the_top() {
        let mut app = inspecting_changes(20);
        // The diff starts on row 17, 8 rows under the last one that shows.
        app.lay_out_inspect(34, 10, 15);

        for (keys, offset, page_cursor) in [
            ("j", 1, None),
            ("k", 0, None),
            ("8j", 8, None),
            ("j", 8, Some(17)),
            ("2k", 7, None),
            ("gg", 0, None),
            ("10j", 9, Some(18)),
        ] {
            press(&mut app, keys);
            assert_eq!(
                (app.page_offset(), shown_cursor(&app)),
                (offset, page_cursor),
                "{keys}"
            );
        }
    }

    #[test]
    fn a_page_without_a_diff_scrolls_and_shows_no_cursor() {
        let mut app = inspecting(vec![call("1", &[])]);
        app.take_preview_request();
        app.lay_out_inspect(34, 10, 15);

        for (keys, offset) in [("3j", 3), ("9j", 5), ("k", 4), ("G", 5)] {
            press(&mut app, keys);
            assert_eq!((app.page_offset(), shown_cursor(&app)), (offset, None));
        }
    }

    #[test]
    fn each_call_opens_at_its_top() {
        for other in ["AGENTS.md", "README.md"] {
            let mut app = inspecting(vec![call("1", &[other]), call("2", &["README.md"])]);
            draw(&mut app);
            press(&mut app, "5j");

            press(&mut app, "hk<Space>");
            draw(&mut app);

            assert_eq!(app.page_cursor_rows().start, 0, "{other}");
        }
    }

    #[test]
    fn a_new_record_and_a_refresh_keep_the_pages_cursor() {
        let mut app = inspecting_changes(3);
        press(&mut app, "4j");

        follow(
            &mut app,
            Followed::Activity(vec![call("3", &["CLAUDE.md"])]),
        );
        draw(&mut app);
        assert_eq!(app.page_cursor_rows().start, 10);

        git_read(&mut app);
        draw(&mut app);
        app.apply_preview(diff_done(at("README.md"), 5));
        draw(&mut app);
        assert_eq!(app.page_cursor_rows().start, 10);
        assert_eq!(shown_changes(&app), Some(5));
    }

    #[test]
    fn the_scroll_keys_scroll_the_feed_once_inspect_closes() {
        let calls = (1..=20).map(|n| call(&n.to_string(), &["README.md"]));
        let mut app = inspecting(calls.collect());
        app.set_feed_viewport(5);
        draw(&mut app);

        press(&mut app, "<C-y>");
        assert_eq!(app.feed_offset(), 15);

        press(&mut app, "<Esc><C-y>");
        assert_eq!(app.feed_offset(), 14);
    }

    #[test]
    fn a_peek_left_loading_behind_inspect_loads_once_it_closes() {
        let mut app = app_with(vec![call("1", &["README.md"])]);
        press(&mut app, "7jl");
        let path = cursor_path(&app);
        let left = app.take_preview_request().expect("a request");

        press(&mut app, "<C-w>j<Space>");
        assert_eq!(diff_request(&mut app), at("README.md"));
        assert!(left.cancel.is_cancelled());

        press(&mut app, "<Esc>");
        let again = app.take_preview_request().expect("a request");
        assert_eq!((&again.path, again.kind), (&path, PreviewKind::File));
        assert!(!again.cancel.is_cancelled());
        app.apply_preview(done(path, 100));
        assert!(app.peek().is_some());
    }

    #[test]
    fn a_diff_left_behind_inspect_refreshes_once_it_closes() {
        let mut app = app_with(vec![call("1", &["README.md"])]);
        press(&mut app, "7jld");
        let path = diff_request(&mut app);
        app.apply_preview(diff_done(path.clone(), 3));

        press(&mut app, "<C-w>j<Space>");
        assert_eq!(diff_request(&mut app), at("README.md"));
        press(&mut app, "<Esc>");

        let job = app.take_preview_request().expect("a refresh");
        assert_eq!((job.path, job.reading), (path, Reading::Refresh));
        assert_eq!(app.preview_content().map(size), Some(3));
        assert!(app.take_preview_request().is_none());
    }

    #[test]
    fn a_result_lands_only_where_its_path_shows() {
        let mut app = app_with(vec![call("1", &["README.md"])]);
        press(&mut app, "7jld");
        let previewed = diff_request(&mut app);
        press(&mut app, "<C-w>j<Space>");
        let inspected = diff_request(&mut app);

        app.apply_preview(diff_done(previewed, 5));
        assert_eq!(shown_changes(&app), None);
        assert_eq!(app.preview_content().map(size), Some(5));

        app.apply_preview(diff_done(inspected, 3));
        assert_eq!(shown_changes(&app), Some(3));
        assert_eq!(app.preview_content().map(size), Some(5));
    }
}
