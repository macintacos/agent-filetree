//! Keeping inspect's diff on the first file or folder the feed cursor's call names.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU16;

use agent_filetree::preview::{Content, PreviewKind};

use super::App;
use super::loader::Loader;
use crate::ui::shown_paths;

/// Inspect's own state; whether it is open is the feed's mode.
#[derive(Debug)]
pub(super) struct InspectState {
    /// The call inspect last followed the feed's cursor to; `None` while it is closed.
    call_id: Option<String>,
    /// Its first path's diff.
    pub(super) diff: Loader,
}

impl InspectState {
    pub(super) fn new(width: Arc<AtomicU16>) -> Self {
        Self {
            call_id: None,
            diff: Loader::new(PreviewKind::Diff, width),
        }
    }
}

/// What inspect draws under its details.
#[derive(Debug)]
pub struct InspectDiff<'a> {
    /// The path the rule names; `None` when the call named none.
    pub path: Option<&'a Path>,
    pub body: DiffBody<'a>,
}

/// The diff, or why there is none.
#[derive(Debug)]
pub enum DiffBody<'a> {
    NoPath,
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
    pub fn inspect_diff(&self) -> Option<InspectDiff<'_>> {
        let line = self.inspected()?;
        let path = shown_paths(line, self.root()).next().map(PathBuf::as_path);

        let loader = &self.inspect.diff;
        let body = match (path, loader.content()) {
            (None, _) => DiffBody::NoPath,
            (Some(path), _) if !self.tree.reaches(path) => DiffBody::OutsideTree,
            (Some(_), Some(content)) => DiffBody::Loaded(content),
            (Some(_), None) => DiffBody::Loading {
                drawing: loader.drawing(),
            },
        };

        Some(InspectDiff { path, body })
    }

    /// Points inspect's diff at the call under the feed's cursor and says whether inspect is
    /// open. The `Previewer` runs only the newest job, so the preview's wait while it is.
    pub(super) fn follow_feed(&mut self) -> bool {
        let Some(line) = self.inspected() else {
            if self.inspect.call_id.take().is_some() {
                self.inspect.diff.clear(PreviewKind::Diff);
                self.preview.loader.resume();
            }
            return false;
        };
        let call_id = line.call_id.clone();
        let path = shown_paths(line, self.root())
            .next()
            .filter(|path| self.tree.reaches(path))
            .cloned();

        if self.inspect.call_id.replace(call_id).is_none() {
            self.preview.loader.suspend();
        }

        let diff = &mut self.inspect.diff;
        if diff.path() != path.as_deref() {
            diff.clear(PreviewKind::Diff);
            if let Some(path) = path {
                diff.request(path, None);
            }
        }

        true
    }
}

#[cfg(test)]
mod tests {
    use std::assert_matches;
    use std::num::NonZeroUsize;

    use agent_filetree::follow::Followed;
    use agent_filetree::git_status::GitRead;
    use agent_filetree::preview::Reading;
    use agent_filetree_core::{Activity, Kind, Phase};
    use crossterm::event::Event;

    use super::*;
    use crate::app::feed::tests::{app_with, call, follow};
    use crate::app::preview::tests::{cursor_path, diff_done, diff_request, done};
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

    /// How many lines the diff inspect shows has; `None` while it shows none.
    fn shown_lines(app: &App) -> Option<usize> {
        match app.inspect_diff()?.body {
            DiffBody::Loaded(content) => Some(content.line_count()),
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
        let diff = app.inspect_diff().unwrap();
        assert_eq!(diff.path, Some(at("crates/core/lib.rs").as_path()));
    }

    #[test]
    fn a_fast_move_cancels_the_last_lines_job_and_drops_its_result() {
        let mut app = inspecting(vec![
            call("1", &["AGENTS.md"]),
            call("2", &["CLAUDE.md"]),
            call("3", &["README.md"]),
        ]);
        app.take_preview_request().expect("a request");

        press(&mut app, "k");
        let first = app.take_preview_request().expect("a request");
        press(&mut app, "k");
        let last = app.take_preview_request().expect("a request");

        assert_eq!(first.path, at("CLAUDE.md"));
        assert!(first.cancel.is_cancelled());
        assert_eq!(app.apply_preview(diff_done(first.path, 9)), Flow::Continue);
        assert_eq!(shown_lines(&app), None);
        assert!(!last.cancel.is_cancelled());
        assert_eq!(app.apply_preview(diff_done(last.path, 3)), Flow::Redraw);
        assert_eq!(shown_lines(&app), Some(3));
    }

    #[test]
    fn a_call_that_named_no_file_asks_for_nothing() {
        let mut app = inspecting(vec![call("1", &["README.md"]), call("2", &[])]);

        assert!(app.take_preview_request().is_none());
        assert_matches!(app.inspect_diff().unwrap().body, DiffBody::NoPath);

        press(&mut app, "k");
        let job = app.take_preview_request().expect("a request");
        press(&mut app, "j");
        assert!(app.take_preview_request().is_none());
        assert!(job.cancel.is_cancelled());
    }

    #[test]
    fn a_path_the_tree_does_not_reach_asks_for_nothing() {
        for path in ["/etc/hosts", "../other/x", "link-out/x"] {
            let mut app = inspecting(vec![call("1", &[path])]);

            assert!(app.take_preview_request().is_none(), "{path}");
            let diff = app.inspect_diff().unwrap();
            assert_eq!(diff.path, Some(at(path).as_path()));
            assert_matches!(diff.body, DiffBody::OutsideTree, "{path}");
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
        assert_eq!(shown_lines(&app), Some(3));
        app.apply_preview(diff_done(path.clone(), 5));
        assert_eq!(shown_lines(&app), Some(5));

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
        assert_eq!(shown_lines(&app), Some(3));
        assert_eq!(diff_request(&mut app), path);

        app.apply_preview(diff_done(path, 5));
        assert_eq!(shown_lines(&app), Some(5));
        assert!(app.take_preview_request().is_none());
    }

    #[test]
    fn a_preview_left_loading_behind_inspect_loads_once_it_closes() {
        let mut app = app_with(vec![call("1", &["README.md"])]);
        press(&mut app, "7j");
        let path = cursor_path(&app);
        app.show_in_preview(path.clone(), NonZeroUsize::new(40));
        let left = app.take_preview_request().expect("a request");

        press(&mut app, "<C-w>j<Space>");
        assert_eq!(diff_request(&mut app), at("README.md"));
        assert!(left.cancel.is_cancelled());

        press(&mut app, "<Esc>");
        let again = app.take_preview_request().expect("a request");
        assert_eq!((&again.path, again.kind), (&path, PreviewKind::File));
        assert!(!again.cancel.is_cancelled());
        app.apply_preview(done(path, 100));
        assert_eq!(app.preview_cursor(), 39);
    }

    #[test]
    fn a_diff_left_behind_inspect_refreshes_once_it_closes() {
        let mut app = app_with(vec![call("1", &["README.md"])]);
        press(&mut app, "7jd");
        let path = diff_request(&mut app);
        app.apply_preview(diff_done(path.clone(), 3));

        press(&mut app, "<C-w>j<Space>");
        assert_eq!(diff_request(&mut app), at("README.md"));
        press(&mut app, "<Esc>");

        let job = app.take_preview_request().expect("a refresh");
        assert_eq!((job.path, job.reading), (path, Reading::Refresh));
        assert_eq!(app.preview_content().map(Content::line_count), Some(3));
        assert!(app.take_preview_request().is_none());
    }

    #[test]
    fn a_result_lands_only_where_its_path_shows() {
        let mut app = app_with(vec![call("1", &["README.md"])]);
        press(&mut app, "7jd");
        let previewed = diff_request(&mut app);
        press(&mut app, "<C-w>j<Space>");
        let inspected = diff_request(&mut app);

        app.apply_preview(diff_done(previewed, 5));
        assert_eq!(shown_lines(&app), None);
        assert_eq!(app.preview_content().map(Content::line_count), Some(5));

        app.apply_preview(diff_done(inspected, 3));
        assert_eq!(shown_lines(&app), Some(3));
        assert_eq!(app.preview_content().map(Content::line_count), Some(5));
    }
}
