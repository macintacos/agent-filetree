//! Showing and hiding the preview, keeping it on the node under the tree cursor, opening
//! each node in its diff or file view by its git status, `d` switching between them, moving
//! the keys between the tree and the preview, and deciding whether the preview or inspect may
//! ask the `Previewer`.

use std::fmt;
use std::io;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};

use agent_filetree::keymap::Action;
use agent_filetree::preview::{
    Content, DiffGroups, PreviewDone, PreviewJob, PreviewKind, PreviewPosition,
};
use agent_filetree::tree::{Fs, GitStatus, Kind, NodeId, SymlinkTarget};
use ratatui_image::picker::Picker;
use ratatui_image::protocol::StatefulProtocol;

use super::loader::{Applied, Loader};
use super::view::View;
use super::{App, Flow};

pub(super) const TOGGLE_PREVIEW: Action = Action {
    name: "toggle_preview",
    default_keys: &["P"],
    group: "Preview",
    description: "show or hide the preview",
};
pub(super) const SWITCH_REGION: Action = Action {
    name: "switch_region",
    default_keys: &["<Tab>", "<C-w>w"],
    group: "Preview",
    description: "switch tree and preview",
};
const TOGGLE_DIFF: Action = Action {
    name: "toggle_diff",
    default_keys: &["d"],
    group: "Preview",
    description: "switch the preview between the diff and the file",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&TOGGLE_PREVIEW, &TOGGLE_DIFF, &SWITCH_REGION];

/// The region the Move keys act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Region {
    Tree,
    Preview,
}

/// Whether the preview shows, and whether it holds the keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Hidden,
    Shown,
    Active,
}

/// A loaded picture's terminal image, resized and encoded as it draws. `StatefulProtocol` has
/// no `Debug`, which `PreviewState` derives.
struct ImageState(StatefulProtocol);

impl fmt::Debug for ImageState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ImageState(..)")
    }
}

#[derive(Debug)]
pub(super) struct PreviewState {
    pub(super) mode: Mode,
    /// Names the tree cursor's node, or `show_in_preview`'s file.
    pub(super) loader: Loader,
    view: View,
    /// The body's width as last drawn, which `loader` shares.
    width: Arc<AtomicU16>,
    /// Draws pictures in the terminal's image protocol; half-blocks until main.rs asks.
    picker: Picker,
    /// The terminal image of a loaded `Content::Picture`, which drawing resizes and encodes.
    image: Option<Box<ImageState>>,
}

impl PreviewState {
    /// Records the body's width in `width`, which the caller may share with another view.
    pub(super) fn new(width: Arc<AtomicU16>) -> Self {
        Self {
            mode: Mode::Hidden,
            loader: Loader::new(PreviewKind::File, Arc::clone(&width)),
            view: View::new(),
            width,
            picker: Picker::halfblocks(),
            image: None,
        }
    }

    /// Hides the preview and forgets its file.
    pub(super) fn hide(&mut self) {
        self.clear(self.loader.kind());
        self.mode = Mode::Hidden;
    }

    /// Forgets the file shown, stops any job in flight, and shows `kind` from here on; the
    /// view keeps its height.
    fn clear(&mut self, kind: PreviewKind) {
        self.loader.clear(kind);
        self.image = None;
        self.view.move_to(0, 0);
    }
}

/// Performs `action` when it is one of this module's.
pub(super) fn perform(app: &mut App, action: &Action) -> Option<Flow> {
    if action == &TOGGLE_DIFF {
        let kind = match (app.preview.mode, app.preview.loader.kind()) {
            (Mode::Hidden, _) | (_, PreviewKind::File) => PreviewKind::Diff,
            (_, PreviewKind::Diff) => PreviewKind::File,
        };
        if app.preview.mode == Mode::Hidden {
            app.preview.mode = Mode::Shown;
        }
        if let Some(id) = app.cursor_node() {
            app.show_node(id, kind);
        } else {
            app.preview.clear(kind);
        }
        return Some(Flow::Redraw);
    }

    let preview = &mut app.preview;
    if action == &TOGGLE_PREVIEW {
        if preview.mode == Mode::Hidden {
            preview.mode = Mode::Shown;
        } else {
            preview.hide();
        }
        return Some(Flow::Redraw);
    }
    if action == &SWITCH_REGION {
        preview.mode = match preview.mode {
            Mode::Hidden => return Some(Flow::Continue),
            Mode::Shown => Mode::Active,
            Mode::Active => Mode::Shown,
        };
        return Some(Flow::Redraw);
    }

    None
}

impl App {
    pub fn is_preview_visible(&self) -> bool {
        self.preview.mode != Mode::Hidden
    }

    pub fn preview_path(&self) -> Option<&Path> {
        self.preview.loader.path()
    }

    pub fn preview_position(&self) -> PreviewPosition {
        self.sections.preview.position
    }

    pub fn diff_groups(&self) -> DiffGroups {
        self.sections.preview.diff_groups
    }

    pub fn active_region(&self) -> Region {
        match self.preview.mode {
            Mode::Active => Region::Preview,
            Mode::Hidden | Mode::Shown => Region::Tree,
        }
    }

    pub fn preview_kind(&self) -> PreviewKind {
        self.preview.loader.kind()
    }

    pub fn preview_content(&self) -> Option<&Content> {
        self.preview.loader.content()
    }

    /// The pager still drawing the diff the preview waits on, once it is slow.
    pub fn preview_drawing(&self) -> Option<&str> {
        self.preview.loader.drawing()
    }

    /// Draws pictures through `picker`'s protocol. main.rs can ask the terminal only once it
    /// is raw, after the app exists; until then pictures draw in half-blocks.
    pub fn set_image_picker(&mut self, picker: Picker) {
        self.preview.picker = picker;
    }

    /// The loaded picture's terminal image, which drawing resizes and encodes.
    pub fn preview_image(&mut self) -> Option<&mut StatefulProtocol> {
        self.preview.image.as_mut().map(|image| &mut image.0)
    }

    pub fn preview_cursor(&self) -> usize {
        self.preview.view.cursor()
    }

    /// The line of `path` the user placed: the preview cursor's while the preview holds the
    /// keys on it, otherwise the line a caller asked `show_in_preview` for; `None` while the
    /// preview is hidden, shows another file or a diff, or only followed the tree cursor.
    pub(super) fn preview_line(&self, path: &Path) -> Option<NonZeroUsize> {
        let loader = &self.preview.loader;
        if loader.kind() == PreviewKind::Diff || loader.path() != Some(path) {
            return None;
        }

        match self.preview.mode {
            Mode::Hidden => None,
            Mode::Active if loader.content().is_some() => {
                NonZeroUsize::new(self.preview_cursor() + 1)
            }
            Mode::Shown | Mode::Active => loader.line(),
        }
    }

    pub fn preview_offset(&self) -> usize {
        self.preview.view.offset()
    }

    /// Records how many lines the preview shows, scrolling so its cursor stays on screen.
    pub fn set_preview_viewport(&mut self, rows: usize) {
        let len = self.preview_line_count();
        self.preview.view.set_height(rows, len);
    }

    /// Records how many columns wide the body of the preview, or of inspect in its place, is,
    /// which the jobs of both draw a diff to.
    pub fn set_preview_width(&mut self, columns: u16) {
        self.preview.width.store(columns, Ordering::Relaxed);
    }

    /// Points inspect at the feed cursor's call while it is open, or else the preview at the
    /// tree cursor's node, then hands over the job that view waits on, once; the loop calls it
    /// before each draw and submits the job to the `Previewer`.
    pub fn take_preview_request(&mut self) -> Option<PreviewJob> {
        if self.follow_feed() {
            return self.inspect.diff.take_request();
        }

        self.follow_cursor();
        self.preview.loader.take_request()
    }

    /// Shows `path` in the preview with its cursor on `line`, centred, once the file loads.
    /// The preview follows the tree cursor at the next `take_preview_request`, so a caller
    /// such as `open_at` moves that onto `path` first (`Tree::reveal` gives its row).
    pub fn show_in_preview(&mut self, path: PathBuf, line: Option<NonZeroUsize>) {
        if self.preview.mode == Mode::Hidden {
            self.preview.mode = Mode::Shown;
        }

        let preview = &mut self.preview;
        if preview.loader.kind() == PreviewKind::File && preview.loader.set_line(&path, line) {
            if let (Some(line), Some(content)) = (line, preview.loader.content()) {
                center_on(&mut preview.view, line, content.line_count());
            }
            return;
        }

        preview.clear(PreviewKind::File);
        preview.loader.request(path, line);
    }

    /// Reveals `path` in the tree with the cursor on it, and shows it in the preview at `line`.
    /// Returns false when the tree cannot show it: the cursor and the preview stay, but the
    /// folders above it may open.
    ///
    /// # Errors
    ///
    /// Returns the error from listing a folder above `path`; the folders above that one may
    /// open.
    pub(super) fn open_at(
        &mut self,
        path: &Path,
        line: NonZeroUsize,
        fs: &impl Fs,
    ) -> io::Result<bool> {
        let revealed = self.tree.reveal(path, fs);
        if !matches!(revealed, Ok(Some(_))) {
            // A path the tree can't show may still have opened folders above it.
            self.refresh_rows(self.cursor_node());
            return revealed.map(|_| false);
        }

        self.refresh_rows(self.tree.find(path));
        self.show_in_preview(path.to_path_buf(), Some(line));

        Ok(true)
    }

    /// Shows the preview and moves the keys into it.
    pub(super) fn enter_preview(&mut self) {
        self.preview.mode = Mode::Active;
    }

    /// Returns the keys to the tree when the preview holds them; says whether it did.
    pub(super) fn leave_preview(&mut self) -> bool {
        if self.preview.mode != Mode::Active {
            return false;
        }
        self.preview.mode = Mode::Shown;
        true
    }

    /// The view the Move keys act on: the feed's while it holds the keys, else the active
    /// region's; with its row count.
    pub(super) fn active_view(&mut self) -> (&mut View, usize) {
        if self.is_feed_active() {
            return self.feed_view();
        }
        self.region_view(self.active_region())
    }

    /// `region`'s view and its row count: inspect's, in the preview's place, while it is open.
    pub(super) fn region_view(&mut self, region: Region) -> (&mut View, usize) {
        match region {
            Region::Tree => (&mut self.view, self.rows.len()),
            Region::Preview if self.inspected().is_some() => self.inspect_view(),
            Region::Preview => {
                let len = self.preview_line_count();
                (&mut self.preview.view, len)
            }
        }
    }

    /// Points a visible preview at the tree cursor's node, in the view its git status opens
    /// it in, a node inside a new folder counting as untracked; leaves the preview as it is
    /// when it already names that node.
    fn follow_cursor(&mut self) {
        if self.preview.mode == Mode::Hidden {
            return;
        }
        let Some(id) = self.cursor_node() else { return };
        if self.preview_path() == Some(self.tree.path(id).as_path()) {
            return;
        }

        let status = self.tree.node(id).git_status().or_else(|| {
            self.tree
                .in_untracked_folder(id)
                .then_some(GitStatus::Untracked)
        });
        self.show_node(id, PreviewKind::opening(status));
    }

    /// Shows node `id` in `kind`: any node's diff is requested; for the file, a file or a
    /// resolving symlink is requested, and a folder or a broken link is named with nothing to
    /// load.
    fn show_node(&mut self, id: NodeId, kind: PreviewKind) {
        let path = self.tree.path(id);
        self.preview.clear(kind);

        let loads = match self.tree.node(id).kind() {
            Kind::File
            | Kind::Symlink {
                target: SymlinkTarget::InRoot | SymlinkTarget::OutOfRoot,
                ..
            } => true,
            Kind::Dir
            | Kind::Symlink {
                target: SymlinkTarget::Broken,
                ..
            } => false,
        };
        if kind == PreviewKind::Diff || loads {
            self.preview.loader.request(path, None);
        } else {
            self.preview.loader.name(path);
        }
    }

    /// Asks again for the diff on screen, inspect's while it is open, which stays shown until
    /// the new one lands; says whether it queued a job.
    pub(super) fn refresh_diff(&mut self) -> bool {
        if self.inspected().is_some() {
            self.inspect.diff.refresh()
        } else {
            self.preview.loader.refresh()
        }
    }

    /// Shows a loaded file or diff wherever it is still waited on, or is the refresh of the
    /// diff shown, in the preview, inspect or both; a stale result is dropped. A diff's slow
    /// pager is named only while nothing else shows.
    pub(super) fn apply_preview(&mut self, done: PreviewDone) -> Flow {
        let inspect_applied = self.inspect.diff.apply(done.clone());
        let preview_applied = self.preview.loader.apply(done);
        self.place_preview(preview_applied);

        if (inspect_applied, preview_applied) == (Applied::Dropped, Applied::Dropped) {
            Flow::Continue
        } else {
            Flow::Redraw
        }
    }

    /// Puts the preview's cursor where the content that just landed wants it, and makes a
    /// picture's terminal image.
    fn place_preview(&mut self, applied: Applied) {
        let len = self.preview_line_count();
        let preview = &mut self.preview;
        match applied {
            Applied::Dropped | Applied::Drawing => return,
            Applied::Opened { line: Some(line) } => center_on(&mut preview.view, line, len),
            Applied::Opened { line: None } => preview.view.move_to(0, len),
            Applied::Refreshed => preview.view.move_to(preview.view.cursor(), len),
        }

        preview.image = match preview.loader.content() {
            Some(Content::Picture(picture)) => Some(Box::new(ImageState(
                preview.picker.new_resize_protocol(picture.image.clone()),
            ))),
            _ => None,
        };
    }

    fn preview_line_count(&self) -> usize {
        self.preview_content().map_or(0, Content::line_count)
    }
}

/// Puts `view`'s cursor on the 1-based `line`, in the middle row.
fn center_on(view: &mut View, line: NonZeroUsize, len: usize) {
    view.move_to(line.get() - 1, len);
    view.center(len);
}

#[cfg(test)]
pub(super) mod tests {
    use std::sync::atomic::Ordering;

    use agent_filetree::git_status::GitRead;
    use agent_filetree::preview::{Outcome, Picture, Reading};
    use agent_filetree::rex::Request;
    use crossterm::event::Event;
    use image::DynamicImage;
    use ratatui::text::Line;

    use super::*;
    use crate::app::tests::{app, edited, feed};
    use crate::app::{AppEvent, flow_for_event, flow_for_input};
    use crate::test_fs;

    fn lines(count: usize) -> Arc<Content> {
        Arc::new(Content::Text {
            lines: (1..=count).map(|n| Line::from(n.to_string())).collect(),
            truncated: None,
        })
    }

    pub(in crate::app) fn done(path: PathBuf, count: usize) -> PreviewDone {
        PreviewDone {
            path,
            kind: PreviewKind::File,
            outcome: Outcome::Loaded(lines(count)),
        }
    }

    pub(in crate::app) fn cursor_path(app: &App) -> PathBuf {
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
    fn the_request_follows_a_cursor_moved_outside_a_key_action() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "P", &fs);
        app.take_preview_request();

        let len = app.rows.len();
        app.view.move_to(7, len);

        let job = app.take_preview_request().expect("a request");
        assert_eq!(job.path, cursor_path(&app));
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
        app.take_preview_request();
        let stale_path = cursor_path(&app);
        feed(&mut app, "j", &fs);
        app.take_preview_request();
        let current_path = cursor_path(&app);

        assert_eq!(app.apply_preview(done(stale_path, 3)), Flow::Continue);
        assert!(app.preview_content().is_none());

        assert_eq!(app.apply_preview(done(current_path, 3)), Flow::Redraw);
        assert_eq!(app.preview_content().map(Content::line_count), Some(3));
    }

    #[test]
    fn a_loaded_picture_gets_a_terminal_image_until_the_preview_moves_on() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "P7j", &fs);
        app.take_preview_request();
        let picture = Content::Picture(Picture {
            image: DynamicImage::new_rgb8(2, 2),
            width: 2,
            height: 2,
        });
        app.apply_preview(PreviewDone {
            path: cursor_path(&app),
            kind: PreviewKind::File,
            outcome: Outcome::Loaded(Arc::new(picture)),
        });
        assert!(app.preview_image().is_some());

        feed(&mut app, "j", &fs);
        app.take_preview_request();
        assert!(app.preview_image().is_none());

        app.apply_preview(done(cursor_path(&app), 3));
        assert!(app.preview_image().is_none());
    }

    #[test]
    fn move_keys_scroll_the_active_preview() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "7jl", &fs);
        app.take_preview_request();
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

    pub(in crate::app) fn launched_edit(app: &mut App) -> (PathBuf, Option<NonZeroUsize>) {
        match &app.take_rex_requests()[..] {
            [Request::Float(float)] => edited(float),
            other => panic!("expected an edit, got {other:?}"),
        }
    }

    #[test]
    fn edit_opens_at_the_line_the_preview_waits_for() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "7j", &fs);
        let path = cursor_path(&app);

        app.show_in_preview(path.clone(), NonZeroUsize::new(7));
        feed(&mut app, "e", &fs);

        assert_eq!(launched_edit(&mut app), (path, NonZeroUsize::new(7)));
    }

    /// Puts the tree cursor on a file and loads 100 lines of it into a 10-row preview that
    /// asked for `line`; returns the file's path.
    fn loaded_preview(app: &mut App, fs: &test_fs::MemFs, line: Option<NonZeroUsize>) -> PathBuf {
        feed(app, "7j", fs);
        let path = cursor_path(app);
        app.show_in_preview(path.clone(), line);
        app.set_preview_viewport(10);
        app.apply_preview(done(path.clone(), 100));
        path
    }

    #[test]
    fn edit_opens_at_the_preview_cursor() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        let path = loaded_preview(&mut app, &fs, None);

        feed(&mut app, "l", &fs);
        feed(&mut app, "jj", &fs);
        feed(&mut app, "e", &fs);

        assert_eq!(launched_edit(&mut app), (path, NonZeroUsize::new(3)));
    }

    #[test]
    fn edit_keeps_the_asked_for_line_once_it_loads() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        let path = loaded_preview(&mut app, &fs, NonZeroUsize::new(40));

        feed(&mut app, "e", &fs);

        assert_eq!(launched_edit(&mut app), (path, NonZeroUsize::new(40)));
    }

    #[test]
    fn edit_sends_no_line_for_a_followed_file() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "P7j", &fs);
        let path = cursor_path(&app);
        app.take_preview_request().expect("a request");
        app.apply_preview(done(path.clone(), 100));

        feed(&mut app, "e", &fs);

        assert_eq!(launched_edit(&mut app), (path, None));
    }

    pub(in crate::app) fn diff_done(path: PathBuf, count: usize) -> PreviewDone {
        PreviewDone {
            kind: PreviewKind::Diff,
            ..done(path, count)
        }
    }

    pub(in crate::app) fn diff_request(app: &mut App) -> PathBuf {
        let job = app.take_preview_request().expect("a request");
        assert_eq!(job.kind, PreviewKind::Diff);
        job.path
    }

    #[test]
    fn d_requests_the_diff_of_the_cursor_file() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "P7j", &fs);
        app.take_preview_request();

        feed(&mut app, "d", &fs);

        assert_eq!(diff_request(&mut app), cursor_path(&app));
    }

    #[test]
    fn d_requests_the_diff_of_the_cursor_folder() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "jPd", &fs);

        assert_eq!(diff_request(&mut app), cursor_path(&app));
    }

    #[test]
    fn d_while_hidden_shows_the_diff() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "7jd", &fs);

        assert!(app.is_preview_visible());
        assert_eq!(app.preview_kind(), PreviewKind::Diff);
        assert_eq!(diff_request(&mut app), cursor_path(&app));
    }

    /// Marks the root-relative `names` modified, as a git read would; a git read marks a
    /// folder itself.
    fn changed(app: &mut App, names: &[&str]) {
        app.tree.set_git_statuses(
            names
                .iter()
                .map(|name| (PathBuf::from(name), GitStatus::Modified))
                .collect(),
        );
    }

    fn file_request(app: &mut App) -> PathBuf {
        let job = app.take_preview_request().expect("a request");
        assert_eq!(job.kind, PreviewKind::File);
        job.path
    }

    fn drawing(path: PathBuf, pager: &str) -> PreviewDone {
        PreviewDone {
            path,
            kind: PreviewKind::Diff,
            outcome: Outcome::Drawing {
                pager: pager.to_owned(),
            },
        }
    }

    #[test]
    fn a_loading_diff_names_its_pager_until_the_diff_lands() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "7jd", &fs);
        let path = diff_request(&mut app);

        assert_eq!(
            app.apply_preview(drawing(path.clone(), "delta")),
            Flow::Redraw
        );
        assert_eq!(app.preview_drawing(), Some("delta"));

        app.apply_preview(diff_done(path, 3));
        assert_eq!(app.preview_line_count(), 3);
    }

    #[test]
    fn a_refreshing_diff_stays_shown_while_its_pager_draws() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "7jd", &fs);
        let path = diff_request(&mut app);
        app.apply_preview(diff_done(path.clone(), 3));
        app.refresh_diff();

        assert_eq!(app.apply_preview(drawing(path, "delta")), Flow::Continue);
        assert_eq!(app.preview_line_count(), 3);
    }

    #[test]
    fn a_job_draws_at_the_width_the_preview_last_drew() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "7jd", &fs);
        app.set_preview_width(40);

        let job = app.take_preview_request().expect("a request");
        assert_eq!(job.width.load(Ordering::Relaxed), 40);

        app.set_preview_width(72);
        assert_eq!(job.width.load(Ordering::Relaxed), 72);
    }

    #[test]
    fn a_resize_asks_again_for_the_shown_diff() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "7jd", &fs);
        let path = diff_request(&mut app);
        app.apply_preview(diff_done(path.clone(), 3));

        let flow = flow_for_input(&mut app, &Event::Resize(120, 40), &fs);

        assert_eq!(flow, Flow::Redraw);
        assert_eq!(diff_request(&mut app), path);
    }

    #[test]
    fn a_changed_file_opens_in_the_diff_view() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "7j", &fs);
        changed(&mut app, &["a-file-name-longer-than-thirty-cells.txt"]);

        feed(&mut app, "P", &fs);

        assert_eq!(diff_request(&mut app), cursor_path(&app));
        assert_eq!(app.preview_kind(), PreviewKind::Diff);
    }

    #[test]
    fn a_changed_folder_opens_in_the_diff_view() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        changed(&mut app, &["crates"]);

        feed(&mut app, "jP", &fs);

        assert_eq!(cursor_path(&app).file_name().unwrap(), "crates");
        assert_eq!(diff_request(&mut app), cursor_path(&app));
    }

    /// Puts the tree cursor on the root-relative `path`, listing the folders above it, and
    /// gives the tree git's `statuses`.
    fn on_with_statuses(
        app: &mut App,
        fs: &test_fs::MemFs,
        path: &str,
        statuses: &[(&str, GitStatus)],
    ) {
        app.tree.reveal(Path::new(path), fs).unwrap();
        app.refresh_rows(app.tree.find(Path::new(path)));
        assert!(cursor_path(app).ends_with(path));
        app.tree.set_git_statuses(
            statuses
                .iter()
                .map(|&(name, status)| (PathBuf::from(name), status))
                .collect(),
        );
    }

    #[test]
    fn a_file_inside_a_new_folder_opens_in_the_diff_view() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        on_with_statuses(
            &mut app,
            &fs,
            "crates/core/lib.rs",
            &[
                ("crates", GitStatus::Untracked),
                ("crates/core", GitStatus::Untracked),
            ],
        );

        feed(&mut app, "P", &fs);

        assert_eq!(diff_request(&mut app), cursor_path(&app));
    }

    #[test]
    fn a_clean_file_beside_a_new_folder_opens_in_the_file_view() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        on_with_statuses(
            &mut app,
            &fs,
            "crates/Cargo.toml",
            &[
                ("crates", GitStatus::Untracked),
                ("crates/core", GitStatus::Untracked),
            ],
        );

        feed(&mut app, "P", &fs);

        assert_eq!(file_request(&mut app), cursor_path(&app));
    }

    #[test]
    fn each_node_the_cursor_lands_on_opens_in_its_own_view() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        changed(&mut app, &["a-file-name-longer-than-thirty-cells.txt"]);
        feed(&mut app, "7jP", &fs);
        app.take_preview_request();

        feed(&mut app, "j", &fs);
        assert_eq!(file_request(&mut app), cursor_path(&app));

        feed(&mut app, "k", &fs);
        assert_eq!(diff_request(&mut app), cursor_path(&app));
    }

    #[test]
    fn d_switches_only_the_node_on_screen() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        changed(&mut app, &["a-file-name-longer-than-thirty-cells.txt"]);
        feed(&mut app, "7jP", &fs);
        app.take_preview_request();

        feed(&mut app, "d", &fs);
        assert_eq!(file_request(&mut app), cursor_path(&app));

        feed(&mut app, "j", &fs);
        app.take_preview_request();
        feed(&mut app, "k", &fs);
        assert_eq!(diff_request(&mut app), cursor_path(&app));
    }

    #[test]
    fn d_again_returns_to_the_file_preview() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "7jd", &fs);
        app.take_preview_request();

        feed(&mut app, "d", &fs);

        assert_eq!(app.preview_kind(), PreviewKind::File);
        let job = app.take_preview_request().expect("a request");
        assert_eq!((job.kind, job.path), (PreviewKind::File, cursor_path(&app)));
    }

    #[test]
    fn a_stale_file_result_is_dropped_in_the_diff_view() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "7jd", &fs);
        app.take_preview_request();

        assert_eq!(
            app.apply_preview(done(cursor_path(&app), 3)),
            Flow::Continue
        );
        assert!(app.preview_content().is_none());
    }

    #[test]
    fn a_git_read_refreshes_the_shown_diff() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "7jd", &fs);
        let path = diff_request(&mut app);
        app.apply_preview(diff_done(path.clone(), 3));

        let read = AppEvent::GitRead(GitRead {
            root: PathBuf::from(test_fs::ROOT),
            repo: None,
        });
        assert_eq!(flow_for_event(&mut app, read, &fs), Flow::Redraw);

        assert_eq!(diff_request(&mut app), path);
        assert_eq!(app.preview_content().map(Content::line_count), Some(3));
    }

    /// Loads 100 diff lines for the cursor file into a 10-row preview, puts its cursor on
    /// line 6, then queues a refresh; returns the path and the refresh's job.
    fn refreshing_diff(app: &mut App, fs: &test_fs::MemFs) -> (PathBuf, PreviewJob) {
        feed(app, "7jd", fs);
        let path = diff_request(app);
        app.set_preview_viewport(10);
        app.apply_preview(diff_done(path.clone(), 100));
        feed(app, "l5j", fs);
        assert!(app.refresh_diff());
        let job = app.take_preview_request().expect("a refresh");
        (path, job)
    }

    #[test]
    fn only_a_refresh_of_the_shown_diff_may_reuse_its_draw() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "7jd", &fs);
        let opened = app.take_preview_request().expect("a request");
        app.apply_preview(diff_done(opened.path.clone(), 3));

        app.refresh_diff();
        let refreshed = app.take_preview_request().expect("a refresh");

        assert_eq!(
            (opened.reading, refreshed.reading),
            (Reading::Open, Reading::Refresh)
        );
    }

    #[test]
    fn a_landed_refresh_keeps_the_preview_cursor() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        let (path, _) = refreshing_diff(&mut app, &fs);

        assert_eq!(app.apply_preview(diff_done(path, 50)), Flow::Redraw);

        assert_eq!(app.preview_cursor(), 5);
        assert_eq!(app.preview_content().map(Content::line_count), Some(50));
    }

    #[test]
    fn the_newest_of_two_refreshes_shows() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        let (path, first) = refreshing_diff(&mut app, &fs);

        assert!(app.refresh_diff());
        app.take_preview_request().expect("a second refresh");
        assert!(first.cancel.is_cancelled());

        app.apply_preview(diff_done(path.clone(), 50));
        app.apply_preview(diff_done(path, 70));
        assert_eq!(app.preview_content().map(Content::line_count), Some(70));
    }

    #[test]
    fn moving_on_cancels_a_refresh_and_drops_its_result() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        let (path, job) = refreshing_diff(&mut app, &fs);

        feed(&mut app, "<Tab>j", &fs);
        app.take_preview_request();

        assert!(job.cancel.is_cancelled());
        assert_eq!(app.apply_preview(diff_done(path, 50)), Flow::Continue);
    }

    #[test]
    fn a_repeat_result_for_the_loaded_file_is_ignored() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "P7j", &fs);
        let path = cursor_path(&app);
        app.take_preview_request();
        app.apply_preview(done(path.clone(), 3));

        assert_eq!(app.apply_preview(done(path, 9)), Flow::Continue);
        assert_eq!(app.preview_content().map(Content::line_count), Some(3));
    }

    #[test]
    fn the_diff_view_names_no_editor_line() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "7jd", &fs);
        let path = diff_request(&mut app);
        app.apply_preview(diff_done(path.clone(), 10));
        feed(&mut app, "ljj", &fs);

        assert_eq!(app.preview_line(&path), None);
    }

    #[test]
    fn content_search_leaves_the_diff_view() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "7jd", &fs);
        app.take_preview_request();

        app.show_in_preview(cursor_path(&app), NonZeroUsize::new(4));

        assert_eq!(app.preview_kind(), PreviewKind::File);
        let job = app.take_preview_request().expect("a request");
        assert_eq!(job.kind, PreviewKind::File);
    }

    #[test]
    fn hiding_returns_the_keys_to_the_tree() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "7jl", &fs);
        let job = app.take_preview_request().expect("a request");

        feed(&mut app, "P", &fs);

        assert!(!app.is_preview_visible());
        assert_eq!(app.active_region(), Region::Tree);
        assert!(job.cancel.is_cancelled());
    }
}
