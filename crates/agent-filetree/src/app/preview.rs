//! Showing and hiding the preview, keeping it on the file under the tree cursor, and moving
//! the keys between the tree and the preview.

use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use agent_filetree::keymap::Action;
use agent_filetree::preview::{Content, PreviewDone, PreviewJob, PreviewPosition};
use agent_filetree::tree::{CancelToken, Kind, SymlinkTarget};

use super::view::View;
use super::{App, Flow};

const TOGGLE_PREVIEW: Action = Action {
    name: "toggle_preview",
    default_keys: &["P"],
    group: "Preview",
    description: "show or hide the preview",
};
const SWITCH_REGION: Action = Action {
    name: "switch_region",
    default_keys: &["<Tab>", "<C-w>w"],
    group: "Preview",
    description: "switch tree and preview",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&TOGGLE_PREVIEW, &SWITCH_REGION];

/// The region the Move keys act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Region {
    Tree,
    Preview,
}

#[derive(Debug)]
pub(super) struct PreviewState {
    visible: bool,
    /// The file or folder the preview names: the tree cursor's, or `show_in_preview`'s.
    path: Option<PathBuf>,
    /// `None` while loading, and for a folder.
    content: Option<Arc<Content>>,
    /// Where the cursor goes once the file loads, 1-based.
    line: Option<NonZeroUsize>,
    /// The next job for the loop to submit.
    request: Option<PreviewJob>,
    /// The latest job's token, cancelled when the preview moves on.
    cancel: Option<CancelToken>,
    view: View,
}

impl PreviewState {
    pub(super) fn new() -> Self {
        Self {
            visible: false,
            path: None,
            content: None,
            line: None,
            request: None,
            cancel: None,
            view: View::new(),
        }
    }

    /// Forgets the file shown and stops any job in flight; the view keeps its height.
    fn clear(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.cancel();
        }
        self.path = None;
        self.content = None;
        self.line = None;
        self.request = None;
        self.view.move_to(0, 0);
    }
}

/// Performs `action` when it is one of this module's.
pub(super) fn perform(app: &mut App, action: &Action) -> Option<Flow> {
    if action == &TOGGLE_PREVIEW {
        if app.preview.visible {
            app.preview.clear();
            app.preview.visible = false;
            app.region = Region::Tree;
        } else {
            app.preview.visible = true;
        }
        return Some(Flow::Redraw);
    }
    if action == &SWITCH_REGION {
        if !app.preview.visible {
            return Some(Flow::Continue);
        }
        app.region = match app.region {
            Region::Tree => Region::Preview,
            Region::Preview => Region::Tree,
        };
        return Some(Flow::Redraw);
    }

    None
}

impl App {
    pub fn is_preview_visible(&self) -> bool {
        self.preview.visible
    }

    pub fn preview_path(&self) -> Option<&Path> {
        self.preview.path.as_deref()
    }

    pub fn preview_position(&self) -> PreviewPosition {
        self.sections.preview.position
    }

    pub fn region(&self) -> Region {
        self.region
    }

    pub fn preview_content(&self) -> Option<&Content> {
        self.preview.content.as_deref()
    }

    pub fn preview_cursor(&self) -> usize {
        self.preview.view.cursor()
    }

    pub fn preview_offset(&self) -> usize {
        self.preview.view.offset()
    }

    /// Records how many lines the preview shows, scrolling so its cursor stays on screen.
    pub fn set_preview_viewport(&mut self, rows: usize) {
        let len = self.preview_line_count();
        self.preview.view.set_height(rows, len);
    }

    /// The job the preview waits on, once; the loop submits it to the `Previewer`.
    pub fn take_preview_request(&mut self) -> Option<PreviewJob> {
        self.preview.request.take()
    }

    /// Shows `path` in the preview with its cursor on `line`, centred, once the file loads.
    /// The preview follows the tree cursor, so a caller such as content search moves that
    /// onto `path` first (`Tree::reveal` gives its row).
    pub fn show_in_preview(&mut self, path: PathBuf, line: Option<NonZeroUsize>) {
        self.preview.visible = true;

        if self.preview.path.as_deref() == Some(path.as_path()) {
            match (line, self.preview.content.as_deref()) {
                (Some(line), Some(content)) => {
                    center_on(&mut self.preview.view, line, content.line_count());
                }
                (Some(_), None) => self.preview.line = line,
                (None, _) => {}
            }
            return;
        }

        self.preview.clear();
        let cancel = CancelToken::new();
        self.preview.request = Some(PreviewJob {
            path: path.clone(),
            cancel: cancel.clone(),
        });
        self.preview.cancel = Some(cancel);
        self.preview.path = Some(path);
        self.preview.line = line;
    }

    /// Shows the preview on the tree cursor's file and moves the keys into it.
    pub(super) fn enter_preview(&mut self) {
        self.preview.visible = true;
        self.follow_cursor();
        self.region = Region::Preview;
    }

    /// The active region's view and its row count, which the Move keys act on.
    pub(super) fn active_view(&mut self) -> (&mut View, usize) {
        match self.region {
            Region::Tree => (&mut self.view, self.rows.len()),
            Region::Preview => {
                let len = self.preview_line_count();
                (&mut self.preview.view, len)
            }
        }
    }

    /// Points a visible preview at the tree cursor's node: a file or a resolving symlink is
    /// requested, a folder or a broken link is named with nothing to load.
    pub(super) fn follow_cursor(&mut self) {
        if !self.preview.visible {
            return;
        }
        let Some(id) = self.cursor_node() else { return };
        let path = self.tree.path(id);

        match self.tree.node(id).kind() {
            Kind::File
            | Kind::Symlink {
                target: SymlinkTarget::InRoot | SymlinkTarget::OutOfRoot,
                ..
            } => self.show_in_preview(path, None),
            Kind::Dir
            | Kind::Symlink {
                target: SymlinkTarget::Broken,
                ..
            } => {
                self.preview.clear();
                self.preview.path = Some(path);
            }
        }
    }

    /// Shows a loaded file when it is still the one the preview names; a stale result is
    /// dropped.
    pub(super) fn apply_preview(&mut self, done: PreviewDone) -> Flow {
        if self.preview.path.as_deref() != Some(done.path.as_path())
            || self.preview.content.is_some()
        {
            return Flow::Continue;
        }

        let len = done.content.line_count();
        match self.preview.line.take() {
            Some(line) => center_on(&mut self.preview.view, line, len),
            None => self.preview.view.move_to(0, len),
        }
        self.preview.content = Some(done.content);

        Flow::Redraw
    }

    fn preview_line_count(&self) -> usize {
        self.preview.content.as_ref().map_or(0, |c| c.line_count())
    }
}

/// Puts `view`'s cursor on the 1-based `line`, in the middle row.
fn center_on(view: &mut View, line: NonZeroUsize, len: usize) {
    view.move_to(line.get() - 1, len);
    view.center(len);
}

#[cfg(test)]
mod tests {
    use ratatui::text::Line;

    use super::*;
    use crate::app::tests::{app, feed};
    use crate::test_fs;

    fn lines(count: usize) -> Arc<Content> {
        Arc::new(Content::Text {
            lines: (1..=count).map(|n| Line::from(n.to_string())).collect(),
            truncated: None,
        })
    }

    fn done(path: PathBuf, count: usize) -> PreviewDone {
        PreviewDone {
            path,
            content: lines(count),
        }
    }

    fn cursor_path(app: &App) -> PathBuf {
        app.tree().path(app.rows()[app.cursor()].id)
    }

    #[test]
    fn following_the_cursor_requests_each_file_once() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        feed(&mut app, "P7j", &fs);
        let first = app.take_preview_request().expect("a request");
        assert_eq!(first.path, cursor_path(&app));
        assert!(app.take_preview_request().is_none());

        feed(&mut app, "j", &fs);
        let second = app.take_preview_request().expect("a request");
        assert_eq!(second.path, cursor_path(&app));
        assert_ne!(second.path, first.path);
        assert!(first.cancel.is_cancelled());
    }

    #[test]
    fn a_folder_or_a_hidden_preview_requests_nothing() {
        let fs = test_fs::fixture_fs();

        let mut shown = app();
        feed(&mut shown, "jP", &fs);
        assert_eq!(cursor_path(&shown).file_name().unwrap(), "crates");
        assert!(shown.take_preview_request().is_none());

        let mut hidden = app();
        feed(&mut hidden, "7j", &fs);
        assert!(hidden.take_preview_request().is_none());
    }

    #[test]
    fn a_stale_result_is_dropped() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "P7j", &fs);
        let a = cursor_path(&app);
        feed(&mut app, "j", &fs);
        let b = cursor_path(&app);

        assert_eq!(app.apply_preview(done(a, 3)), Flow::Continue);
        assert!(app.preview_content().is_none());

        assert_eq!(app.apply_preview(done(b, 3)), Flow::Redraw);
        assert_eq!(app.preview_content().map(Content::line_count), Some(3));
    }

    #[test]
    fn move_keys_scroll_the_active_preview() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "7jl", &fs);
        app.apply_preview(done(cursor_path(&app), 100));
        app.set_preview_viewport(10);

        let mut seen = Vec::new();
        for keys in ["5j", "G", "<C-u>"] {
            feed(&mut app, keys, &fs);
            seen.push((app.preview_cursor(), app.preview_offset()));
        }

        assert_eq!(seen, [(5, 0), (99, 90), (94, 85)]);
        assert_eq!(app.cursor(), 7);
    }

    #[test]
    fn opening_at_a_line_centres_it() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "7j", &fs);
        let path = cursor_path(&app);

        app.show_in_preview(path.clone(), NonZeroUsize::new(50));
        app.set_preview_viewport(10);
        app.apply_preview(done(path.clone(), 100));
        assert_eq!((app.preview_cursor(), app.preview_offset()), (49, 44));

        app.take_preview_request();
        app.show_in_preview(path, NonZeroUsize::new(80));
        assert!(app.take_preview_request().is_none());
        assert_eq!((app.preview_cursor(), app.preview_offset()), (79, 74));
    }

    #[test]
    fn hiding_returns_the_keys_to_the_tree() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "7jl", &fs);
        let job = app.take_preview_request().expect("a request");

        feed(&mut app, "P", &fs);

        assert!(!app.is_preview_visible());
        assert_eq!(app.region(), Region::Tree);
        assert!(job.cancel.is_cancelled());
    }
}
