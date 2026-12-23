//! A file's peek, page and place beside the tree: what each shows, which one has the keys, and
//! when it asks the `Previewer` for a file or a diff.

use std::fmt;
use std::io;
use std::num::NonZeroUsize;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU16;

use agent_filetree::keymap::Action;
use agent_filetree::preview::{
    Content, DiffGroups, Patch, PreviewDone, PreviewJob, PreviewKind, PreviewPosition,
};
use agent_filetree::tree::{Fs, GitStatus, Kind, NodeId, SymlinkTarget};
use agent_filetree_core::{Badge, FeedLine, Outcome};
use ratatui_image::picker::Picker;
use ratatui_image::protocol::StatefulProtocol;

use super::loader::{Applied, Loader};
use super::page::{Body, Landing, Page, PageRow, Shape};
use super::peek::{self, Calls, Peek};
use super::row_lines::{Block, RowLines};
use super::step::Direction;
use super::view::View;
use super::{App, Flow};
use crate::ui::shown_paths;

pub(super) const TOGGLE_PREVIEW: Action = Action {
    name: "toggle_preview",
    default_keys: &["P"],
    description: "keep a peek open under the cursor",
};
pub(super) const SWITCH_REGION: Action = Action {
    name: "switch_region",
    default_keys: &["<Tab>", "<C-w>w"],
    description: "switch tree and page, or activity",
};
const TOGGLE_DIFF: Action = Action {
    name: "toggle_diff",
    default_keys: &["d"],
    description: "switch between the diff and the file",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&TOGGLE_PREVIEW, &TOGGLE_DIFF, &SWITCH_REGION];

/// The narrowest pane, in columns, that has room for a page beside the tree.
pub(super) const BESIDE_MIN_WIDTH: u16 = 100;

/// The region the Move keys act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Region {
    Tree,
    /// The page, or inspect's.
    Page,
}

/// Where a file shows, and whether it has the keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Hidden,
    /// In a block under its row.
    Peek,
    /// In a look's frame beside the tree, which has the keys and which it follows.
    Beside,
    /// Holding the keys, over the pane or in a frame beside the tree.
    Page {
        /// What going back shows.
        back: Back,
    },
}

/// What was open when a page opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Back {
    Tree,
    Peek,
    Beside,
}

/// What picked the view, diff or lines, the open file shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PickedBy {
    /// A key, or a caller that shows a line of the file.
    Key,
    /// The file's git status, this one.
    Status(Option<GitStatus>),
}

impl Mode {
    /// Whether the file has a block under its row, seen or behind its page.
    fn has_peek(self) -> bool {
        matches!(self, Self::Peek | Self::Page { back: Back::Peek })
    }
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
    /// Whether a peek stays open under the cursor.
    keeps_peek: bool,
    pub(super) loader: Loader,
    picked_by: PickedBy,
    /// Each change's lines in the loaded diff.
    hunks: Vec<Range<usize>>,
    /// The change the peek is at.
    change: usize,
    /// The peek's parts, once its content is loaded.
    peek: Option<Peek>,
    page: Page,
    /// Draws pictures in the terminal's image protocol; half-blocks until main.rs asks.
    picker: Picker,
    /// The terminal image of a loaded `Content::Picture`, which drawing resizes and encodes.
    image: Option<Box<ImageState>>,
}

impl PreviewState {
    /// Records the page's width in `width`, 0 for a peek, which the caller may share with another
    /// view.
    pub(super) fn new(width: Arc<AtomicU16>) -> Self {
        Self {
            mode: Mode::Hidden,
            keeps_peek: false,
            loader: Loader::new(PreviewKind::File, width),
            picked_by: PickedBy::Key,
            hunks: Vec::new(),
            change: 0,
            peek: None,
            page: Page::new(),
            picker: Picker::halfblocks(),
            image: None,
        }
    }

    /// Closes whatever shows and forgets its file.
    pub(super) fn hide(&mut self) {
        self.clear(self.loader.kind());
        self.mode = Mode::Hidden;
    }

    /// Forgets the file shown, stops any job in flight, and shows `kind` from here on, at its
    /// first change.
    fn clear(&mut self, kind: PreviewKind) {
        self.loader.clear(kind);
        self.picked_by = PickedBy::Key;
        self.hunks.clear();
        self.change = 0;
        self.peek = None;
        self.image = None;
        self.page = Page::new();
        self.page.land(Landing::Change(0));
    }

    fn patch(&self) -> Option<&Patch> {
        match self.loader.content()? {
            Content::Diff { patch, .. } => Some(patch),
            _ => None,
        }
    }
}

/// Performs `action` when it is one of this module's.
pub(super) fn perform(app: &mut App, action: &Action) -> Option<Flow> {
    match action {
        a if a == &TOGGLE_DIFF => app.toggle_diff(),
        a if a == &TOGGLE_PREVIEW => app.toggle_kept_peek(),
        a if a == &SWITCH_REGION => match app.preview.mode {
            Mode::Beside => app.enter_page(),
            Mode::Page { .. } => {
                app.leave_page();
            }
            Mode::Hidden | Mode::Peek if app.is_feed_shown() => app.enter_feed(),
            Mode::Hidden | Mode::Peek => return Some(Flow::Continue),
        },
        _ => return None,
    }

    Some(Flow::Redraw)
}

impl App {
    /// Whether a file has a page or its place beside the tree, or a peek that the user opened.
    pub(super) fn is_file_opened(&self) -> bool {
        match self.preview.mode {
            Mode::Hidden => false,
            Mode::Peek => !self.preview.keeps_peek,
            Mode::Beside | Mode::Page { .. } => true,
        }
    }

    /// Whether the open file is still on its way.
    pub(super) fn is_file_loading(&self) -> bool {
        self.preview.loader.is_loading()
    }

    /// Whether git or the agent has changed the cursor's file.
    pub(super) fn is_cursor_changed(&self) -> bool {
        self.cursor_node().is_some_and(|id| {
            self.tree.node(id).kind() != &Kind::Dir
                && (PreviewKind::opening(self.git_status_of(id)) == PreviewKind::Diff
                    || self.is_changed_by_agent(&self.tree.path(id)))
        })
    }

    /// Whether a peek stays open under the cursor.
    pub fn keeps_peek(&self) -> bool {
        self.preview.keeps_peek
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
            Mode::Page { .. } => Region::Page,
            Mode::Hidden | Mode::Peek | Mode::Beside => Region::Tree,
        }
    }

    /// Whether the page of a file, or of a feed line, has the keys, or only the feed under it does.
    pub fn is_page_open(&self) -> bool {
        self.active_region() == Region::Page || self.inspected().is_some()
    }

    /// Whether an open page takes the whole pane but the open feed and the footer.
    pub fn is_page_covering(&self) -> bool {
        self.is_page_open() && !self.is_look_across_window() && !self.has_room_beside()
    }

    /// Whether a file shows on a page, with the keys or beside the tree.
    pub fn is_page_shown(&self) -> bool {
        matches!(self.preview.mode, Mode::Beside | Mode::Page { .. })
    }

    pub fn preview_kind(&self) -> PreviewKind {
        self.preview.loader.kind()
    }

    pub fn preview_content(&self) -> Option<&Content> {
        self.preview.loader.content()
    }

    /// The pager still drawing the diff the page waits on, once it is slow.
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

    /// The page that shows: inspect's while it is open, else the file's.
    fn page(&self) -> &Page {
        if self.inspected().is_some() {
            &self.inspect.page
        } else {
            &self.preview.page
        }
    }

    /// The rows of the page that shows, as last laid out.
    pub fn page_rows(&self) -> &[PageRow] {
        self.page().rows()
    }

    pub fn page_cursor(&self) -> usize {
        self.page().view.cursor()
    }

    pub fn page_offset(&self) -> usize {
        self.page().view.offset()
    }

    /// The number, in its file, of the line under the page's cursor.
    pub fn page_line(&self) -> Option<NonZeroUsize> {
        self.page().line_number()
    }

    /// The line of `path` to edit it at: the page cursor's while the page shows it, the change its
    /// peek is at, or the line a caller asked [`Self::show_on_page`] for; `None` while nothing
    /// shows it.
    pub(super) fn preview_line(&self, path: &Path) -> Option<NonZeroUsize> {
        let preview = &self.preview;
        if preview.loader.path() != Some(path) {
            return None;
        }

        match preview.mode {
            Mode::Hidden => None,
            Mode::Peek => self.peek_line(),
            Mode::Beside => preview.loader.line(),
            Mode::Page { .. } => preview.page.line_number().or(preview.loader.line()),
        }
    }

    /// The line the peek's change starts on.
    fn peek_line(&self) -> Option<NonZeroUsize> {
        let patch = self.preview.patch()?;
        let hunk = self.preview.hunks.get(self.preview.change)?;

        patch.lines[patch.first_change(hunk)].number
    }

    /// Lays the page out in a body `width` columns wide and `height` rows tall, and asks again for
    /// a diff that is now wide enough for the user's pager to draw.
    pub fn lay_out_page(&mut self, width: u16, height: usize) {
        let shape = Shape {
            width,
            fields: 0,
            has_next: self.next_changed_file().is_some(),
        };
        let preview = &mut self.preview;
        preview.loader.set_width(width);

        let body = Body::of(preview.loader.content(), width);
        preview.page.lay_out(body, shape, height);
    }

    /// Points inspect at the feed cursor's call while it is open, or else the peek or the page at
    /// its node, then hands over the job that view waits on, once; the loop calls it before each
    /// draw, and after one that changed the page's width, and submits the job to the `Previewer`.
    pub fn take_preview_request(&mut self) -> Option<PreviewJob> {
        if self.follow_feed() {
            return self.inspect.diff.take_request();
        }

        self.follow_cursor();
        if self.preview.mode == Mode::Peek {
            self.preview.loader.set_width(0);
        }
        self.lay_out_peek();
        self.preview.loader.take_request()
    }

    /// Shows `path` on its page, or beside the tree during a look, with the cursor on `line`,
    /// centred, once the file loads. The page follows the tree cursor at the next
    /// `take_preview_request`, so a caller such as `open_at` moves that onto `path` first
    /// (`Tree::reveal` gives its row).
    pub fn show_on_page(&mut self, path: PathBuf, line: Option<NonZeroUsize>) {
        if self.preview.mode != Mode::Beside {
            self.enter_page();
        }

        let preview = &mut self.preview;
        let is_shown =
            preview.loader.kind() == PreviewKind::File && preview.loader.set_line(&path, line);
        if !is_shown {
            preview.clear(PreviewKind::File);
            preview.loader.request(path, line);
        }
        if let Some(line) = line {
            preview.page.land(Landing::Line(line));
        }
    }

    /// Reveals `path` in the tree with the cursor on it, and shows it on its page at `line`.
    /// Returns false when the tree cannot show it: the cursor and what shows stay, but the folders
    /// above it may open.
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
        self.show_folder();
        self.show_on_page(path.to_path_buf(), Some(line));

        Ok(true)
    }

    /// Opens the peek of the file `id` in place of any other.
    pub(super) fn open_peek(&mut self, id: NodeId) {
        self.preview.mode = Mode::Peek;
        self.show_node(id, None);
    }

    /// Opens the page of the cursor's node, which a peek on it goes behind.
    pub(super) fn enter_page(&mut self) {
        let back = match self.preview.mode {
            Mode::Page { .. } => return,
            Mode::Beside => Back::Beside,
            Mode::Peek if self.is_peek_on_cursor() => Back::Peek,
            Mode::Peek | Mode::Hidden => Back::Tree,
        };

        self.leave_feed();

        self.reflow(|app| app.preview.mode = Mode::Page { back });
        if back != Back::Beside {
            let preview = &mut self.preview;
            preview.page.land(Landing::Change(preview.change));
        }
    }

    /// Shows the file in `mode`, keeping the cursor's row where it is on screen.
    pub(super) fn show_in(&mut self, mode: Mode) {
        self.reflow(|app| app.preview.mode = mode);
    }

    /// Shows the file as it did `before` a look, on the cursor's node, which has moved since; a
    /// folder has no peek.
    pub(super) fn show_as_before(&mut self, before: Mode) {
        let is_on_folder = self
            .cursor_node()
            .is_none_or(|id| self.tree.node(id).kind() == &Kind::Dir);
        match before {
            Mode::Hidden => self.preview.hide(),
            Mode::Peek if is_on_folder => self.preview.hide(),
            mode => self.show_in(mode),
        }
    }

    /// Goes from the page back to what was open before it; says whether a page was open.
    pub(super) fn leave_page(&mut self) -> bool {
        let Mode::Page { back } = self.preview.mode else {
            return false;
        };

        match back {
            Back::Tree => self.preview.hide(),
            Back::Peek => self.preview.mode = Mode::Peek,
            Back::Beside => self.preview.mode = Mode::Beside,
        }
        true
    }

    /// Closes the page or the peek that shows, or takes the keys back from the page beside the tree
    /// during a look.
    pub(super) fn close_file(&mut self) {
        match self.preview.mode {
            Mode::Hidden | Mode::Beside => {}
            Mode::Page { back: Back::Beside } => self.preview.mode = Mode::Beside,
            Mode::Peek | Mode::Page { .. } => self.reflow(|app| app.preview.hide()),
        }
    }

    /// Whether the cursor is on the row the peek is under.
    pub(super) fn is_peek_on_cursor(&self) -> bool {
        self.preview.mode == Mode::Peek && self.peek_row() == Some(self.cursor())
    }

    /// Folds a peek the user opened; says whether there was one.
    pub(super) fn fold_peek(&mut self) -> bool {
        if self.preview.mode != Mode::Peek || self.preview.keeps_peek {
            return false;
        }

        self.reflow(|app| app.preview.hide());
        true
    }

    /// Keeps a peek open under the cursor, going back to the tree to show it, or stops, which
    /// closes the peek.
    fn toggle_kept_peek(&mut self) {
        self.close_look();
        self.preview.keeps_peek = !self.preview.keeps_peek;
        if self.preview.mode != Mode::Peek || !self.preview.keeps_peek {
            self.reflow(|app| app.preview.hide());
        }
    }

    /// Switches the open file between its diff and its lines, its page staying on its line, or opens
    /// the page of the cursor's diff when nothing on it is open.
    fn toggle_diff(&mut self) {
        let is_open = match self.preview.mode {
            Mode::Hidden => false,
            Mode::Peek => self.is_peek_on_cursor(),
            Mode::Beside | Mode::Page { .. } => true,
        };
        let kind = match self.preview.loader.kind() {
            PreviewKind::Diff if is_open => PreviewKind::File,
            PreviewKind::Diff | PreviewKind::File => PreviewKind::Diff,
        };
        let line = self.page().line_number().filter(|_| self.is_page_shown());
        if !is_open {
            self.enter_page();
        }

        if let Some(id) = self.cursor_node() {
            self.show_node(id, Some(kind));
        } else {
            self.preview.clear(kind);
        }
        if let Some(line) = line {
            self.preview.page.land(Landing::Line(line));
        }
    }

    /// The row the peek is under, which the tree can fold away.
    pub fn peek_row(&self) -> Option<usize> {
        let path = self
            .preview_path()
            .filter(|_| self.preview.mode.has_peek())?;
        self.row_of(path)
    }

    /// The peek's parts, once its file is loaded.
    pub fn peek(&self) -> Option<&Peek> {
        self.preview.peek.as_ref()
    }

    /// The lines of the diff the peek's change is in.
    pub fn peek_hunk(&self) -> Option<Range<usize>> {
        self.preview.hunks.get(self.preview.change).cloned()
    }

    /// The lines the tree's rows take, with the peek's under its own.
    pub fn tree_lines(&self) -> RowLines {
        let block = self.preview.peek.as_ref().and_then(|peek| {
            Some(Block {
                row: self.peek_row()?,
                height: peek.height(),
            })
        });

        RowLines::new(self.rows.len(), block)
    }

    /// The calls on `path` in the shown family, oldest first.
    pub fn calls_on(&self, path: &Path) -> impl Iterator<Item = &FeedLine> {
        let feed = self
            .store
            .shown()
            .into_iter()
            .flat_map(|family| &family.feed);

        feed.filter(move |line| shown_paths(line, self.root()).any(|named| named == path))
    }

    /// Lays the peek out again after its content, the tree's height or the calls on its file
    /// changed.
    pub(super) fn lay_out_peek(&mut self) {
        let peek = self
            .preview
            .loader
            .path()
            .filter(|_| self.preview.mode.has_peek())
            .and_then(|path| {
                let last = self.calls_on(path).last();
                let calls = Calls {
                    are_any: last.is_some(),
                    has_trouble: last.is_some_and(|line| {
                        matches!(
                            line.outcome,
                            Outcome::Denied { .. } | Outcome::Failed { .. }
                        )
                    }),
                };
                let preview = &self.preview;
                Some(Peek::new(
                    preview.loader.content()?,
                    &preview.hunks,
                    preview.change,
                    calls,
                    peek::tallest(self.view.height().get()),
                ))
            });

        if self.preview.peek != peek {
            self.reflow(|app| app.preview.peek = peek);
        }
    }

    /// Runs `change`, which changes the lines under the tree's rows, and keeps the cursor's row on
    /// its line of the screen, or the first row shown there while the cursor is off screen.
    pub(super) fn reflow(&mut self, change: impl FnOnce(&mut Self)) {
        let before = self.tree_lines();
        let (cursor, offset) = (self.cursor(), self.offset());
        let is_shown = |row| {
            let line = before.line_of(row);
            (offset..offset + self.view.height().get()).contains(&line)
        };
        let row = if is_shown(cursor) {
            cursor
        } else {
            before.row_from(offset)
        };

        change(self);

        let after = self.tree_lines();
        if after != before {
            let line = before.line_of(row).saturating_sub(offset);
            self.view.hold(row, line, after);
        }
    }

    /// The view the Move keys act on, with its rows: the feed's while it holds the keys, else the
    /// active region's.
    pub(super) fn active_view(&mut self) -> (&mut View, RowLines) {
        if self.is_feed_active() && self.inspected().is_none() {
            let (view, len) = self.feed_view();
            return (view, len.into());
        }
        if self.is_page_open() {
            let (view, len) = self.page_view();
            return (view, len.into());
        }

        let lines = self.tree_lines();
        (&mut self.view, lines)
    }

    /// The view of the page that shows, inspect's while it is open, and its row count.
    pub(super) fn page_view(&mut self) -> (&mut View, usize) {
        if self.inspected().is_some() {
            self.inspect.page.view_mut()
        } else {
            self.preview.page.view_mut()
        }
    }

    /// Points a peek that stays under the cursor, or a page, at the cursor's node; the file keeps
    /// its view while it stays the same one, but a peek of a file git now sees otherwise opens in
    /// the view for that. Closes a peek whose row the tree no longer shows.
    fn follow_cursor(&mut self) {
        match self.preview.mode {
            Mode::Hidden | Mode::Peek if self.preview.keeps_peek => self.follow_with_peek(),
            Mode::Hidden => return,
            Mode::Peek if self.peek_row().is_none() => self.reflow(|app| app.preview.hide()),
            Mode::Peek => {}
            Mode::Beside | Mode::Page { .. } => {
                let Some(id) = self.cursor_node() else { return };
                if self.preview_path() != Some(self.tree.path(id).as_path()) {
                    self.show_node(id, None);
                }
                return;
            }
        }

        self.review_peek();
    }

    /// Moves the kept peek under the cursor's file, or closes it on a folder.
    fn follow_with_peek(&mut self) {
        let file = self
            .cursor_node()
            .filter(|&id| self.tree.node(id).kind() != &Kind::Dir);
        match file {
            Some(id) if self.preview_path() == Some(self.tree.path(id).as_path()) => {}
            Some(id) => self.reflow(|app| app.open_peek(id)),
            None if self.preview.mode == Mode::Peek => self.reflow(|app| app.preview.hide()),
            None => {}
        }
    }

    /// Opens the peek's file again when git has come to see it another way since the view was
    /// picked by its status.
    fn review_peek(&mut self) {
        let Some(id) = self
            .peek_row()
            .and_then(|row| self.rows.get(row))
            .map(|row| row.id)
        else {
            return;
        };
        let status = self.git_status_of(id);
        if [PickedBy::Key, PickedBy::Status(status)].contains(&self.preview.picked_by) {
            return;
        }

        if self.preview.loader.kind() == PreviewKind::opening(status) {
            self.preview.picked_by = PickedBy::Status(status);
        } else {
            self.show_node(id, None);
        }
    }

    /// Node `id`'s git status, a node inside a new folder counting as untracked.
    fn git_status_of(&self, id: NodeId) -> Option<GitStatus> {
        self.tree.node(id).git_status().or_else(|| {
            self.tree
                .in_untracked_folder(id)
                .then_some(GitStatus::Untracked)
        })
    }

    /// Shows node `id` in `picked`, or else in the view its git status opens it in; a file the
    /// agent changed since the last git read, and a folder on a page, open in the diff. Any node's
    /// diff is requested; for the file, a file or a resolving symlink is requested, and a folder or
    /// a broken link is named with nothing to load.
    fn show_node(&mut self, id: NodeId, picked: Option<PreviewKind>) {
        let path = self.tree.path(id);
        let status = self.git_status_of(id);
        let is_page_of_folder =
            self.active_region() == Region::Page && self.tree.node(id).kind() == &Kind::Dir;
        let kind = picked.unwrap_or_else(|| {
            if is_page_of_folder || self.is_changed_by_agent(&path) {
                PreviewKind::Diff
            } else {
                PreviewKind::opening(status)
            }
        });

        self.reflow(|app| app.preview.clear(kind));
        self.preview.picked_by = picked.map_or(PickedBy::Status(status), |_| PickedBy::Key);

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

    /// Whether the agent changed `path` and has not committed it since.
    fn is_changed_by_agent(&self, path: &Path) -> bool {
        let badge = self
            .store
            .shown()
            .and_then(|family| family.badges.get(path))
            .map(|file| file.badge);

        matches!(badge, Some(Badge::Edited | Badge::Created | Badge::Deleted))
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
    /// diff shown, in a peek, a page, inspect or several; a stale result is dropped. A diff's slow
    /// pager is named only while nothing else shows.
    pub(super) fn apply_preview(&mut self, done: PreviewDone) -> Flow {
        let older = self
            .follows_agent_with_peek()
            .then(|| self.preview.patch().cloned())
            .flatten();
        let inspect_applied = self.inspect.diff.apply(done.clone());
        let preview_applied = self.preview.loader.apply(done);
        match inspect_applied {
            Applied::Dropped | Applied::Drawing => {}
            Applied::Opened | Applied::Refreshed => self.inspect.page.change(None),
        }
        match preview_applied {
            Applied::Dropped | Applied::Drawing => {}
            Applied::Opened => self.place_opened(),
            Applied::Refreshed => self.place_refreshed(older.as_ref()),
        }

        if (inspect_applied, preview_applied) == (Applied::Dropped, Applied::Dropped) {
            Flow::Continue
        } else {
            Flow::Redraw
        }
    }

    /// Takes in the content that just opened: finds its changes, lays the peek out and makes a
    /// picture's terminal image. A file whose diff turned out empty shows its lines instead, unless
    /// a key asked for the diff.
    fn place_opened(&mut self) {
        let is_unchanged = self
            .preview
            .patch()
            .is_some_and(|patch| patch.lines.is_empty());
        if is_unchanged
            && let PickedBy::Status(status) = self.preview.picked_by
            && let Some(path) = self.preview_path()
            && let Some(row) = self.row_of(path).map(|row| self.rows[row])
            && !row.ghost
            && self.tree.node(row.id).kind() != &Kind::Dir
        {
            self.show_node(row.id, Some(PreviewKind::File));
            self.preview.picked_by = PickedBy::Status(status);
            return;
        }

        let preview = &mut self.preview;
        preview.hunks = preview
            .patch()
            .map_or_default(|patch| patch.hunks().collect());
        preview.change = match preview.page.landing() {
            Some(Landing::LastChange) => preview.hunks.len().saturating_sub(1),
            Some(Landing::Change(_) | Landing::Line(_)) | None => 0,
        };
        preview.page.change(None);
        preview.image = match preview.loader.content() {
            Some(Content::Picture(picture)) => Some(Box::new(ImageState(
                preview.picker.new_resize_protocol(picture.image.clone()),
            ))),
            _ => None,
        };
        self.lay_out_peek();
    }

    /// Whether the kept peek goes where the agent goes.
    fn follows_agent_with_peek(&self) -> bool {
        self.preview.keeps_peek && !self.is_cursor_users()
    }

    /// Takes in a newer diff, going to the first change that `older` lacks, when given, and else
    /// staying where it is.
    fn place_refreshed(&mut self, older: Option<&Patch>) {
        let preview = &mut self.preview;
        preview.hunks = preview
            .patch()
            .map_or_default(|patch| patch.hunks().collect());

        let newest = preview
            .patch()
            .zip(older)
            .and_then(|(patch, older)| patch.first_new_hunk(older));
        preview.change = newest
            .unwrap_or(preview.change)
            .min(preview.hunks.len().saturating_sub(1));
        preview.page.change(None);
        self.lay_out_peek();
    }

    /// Moves the peek to the change after or before its own, as far as there is one, and says
    /// whether it did.
    pub(super) fn step_peek(&mut self, direction: Direction) -> bool {
        let change = self.preview.change;
        let next = match direction {
            Direction::Next => Some(change + 1),
            Direction::Prev => change.checked_sub(1),
        };
        let Some(next) = next.filter(|&next| next < self.preview.hunks.len()) else {
            return false;
        };

        self.preview.change = next;
        self.lay_out_peek();
        true
    }

    /// Moves the open page's cursor to the change after or before it, and says whether there is one.
    pub(super) fn step_page(&mut self, direction: Direction) -> bool {
        if self.inspected().is_some() {
            self.inspect.page.step_change(direction)
        } else {
            self.preview.page.step_change(direction)
        }
    }

    /// Opens the cursor's file at its first or last change, in a peek unless a page or the place
    /// beside the tree is open.
    pub(super) fn open_change(&mut self, landing: Landing) {
        let Some(id) = self.cursor_node() else { return };
        if !self.is_page_shown() {
            self.reflow(|app| app.preview.mode = Mode::Peek);
        }

        self.show_node(id, None);
        self.preview.page.land(landing);
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::sync::atomic::Ordering;

    use agent_filetree::git_status::GitRead;
    use agent_filetree::preview::{LineKind, Outcome, PatchLine, Picture, Reading};
    use agent_filetree::rex::Request;
    use crossterm::event::Event;
    use image::DynamicImage;
    use ratatui::text::Line;

    use super::*;
    use crate::app::shimmer::tests::{ended_edit_of, hear, touch};
    use crate::app::tests::{app, edited, feed};
    use crate::app::{AppEvent, flow_for_event, flow_for_input};
    use crate::test_fs::{self, NOW_MS};

    fn lines(count: usize) -> Content {
        Content::Text {
            lines: (1..=count).map(|n| Line::from(n.to_string())).collect(),
            truncated: None,
        }
    }

    /// A diff that adds one line for each of `texts`, each in a hunk ten lines after the last.
    pub(in crate::app) fn diff_of(texts: &[&str]) -> Content {
        let hunks = (1..).step_by(10).zip(texts).flat_map(|(number, text)| {
            let line = |kind, text: &str| PatchLine {
                kind,
                number: NonZeroUsize::new(number),
                text: Line::from(text.to_owned()),
            };
            [line(LineKind::Hunk, ""), line(LineKind::Added, text)]
        });

        Content::Diff {
            patch: Patch {
                lines: hunks.collect(),
            },
            paged: None,
            truncated: false,
            pager_failed: None,
        }
    }

    fn loaded(path: PathBuf, kind: PreviewKind, content: Content) -> PreviewDone {
        PreviewDone {
            path,
            kind,
            outcome: Outcome::Loaded(Arc::new(content)),
        }
    }

    /// `path`'s lines, `count` of them.
    pub(in crate::app) fn done(path: PathBuf, count: usize) -> PreviewDone {
        loaded(path, PreviewKind::File, lines(count))
    }

    /// `path`'s diff, of `count` changes.
    pub(in crate::app) fn diff_done(path: PathBuf, count: usize) -> PreviewDone {
        loaded(path, PreviewKind::Diff, diff_of(&vec!["new"; count]))
    }

    /// How many lines `content` has of a file, or changes of a diff.
    pub(in crate::app) fn size(content: &Content) -> usize {
        match content {
            Content::Text { lines, .. } => lines.len(),
            Content::Diff { patch, .. } => patch.hunks().count(),
            other => panic!("expected lines or a diff, got {other:?}"),
        }
    }

    pub(in crate::app) fn cursor_path(app: &App) -> PathBuf {
        app.tree().path(app.rows()[app.cursor()].id)
    }

    pub(in crate::app) fn diff_request(app: &mut App) -> PathBuf {
        let job = app.take_preview_request().expect("a request");
        assert_eq!(job.kind, PreviewKind::Diff);
        job.path
    }

    fn file_request(app: &mut App) -> PathBuf {
        let job = app.take_preview_request().expect("a request");
        assert_eq!(job.kind, PreviewKind::File);
        job.path
    }

    /// Answers what the app waits on with `content`.
    pub(in crate::app) fn answer(app: &mut App, content: Content) {
        let job = app.take_preview_request().expect("a request");
        app.apply_preview(loaded(job.path, job.kind, content));
    }

    /// An app in 20 rows of tree with the cursor on its first file, after `keys`.
    fn on_first_file(keys: &str) -> App {
        let mut app = app();
        app.set_viewport(20);
        press(&mut app, "7j");
        if !keys.is_empty() {
            press(&mut app, keys);
        }
        app
    }

    fn press(app: &mut App, keys: &str) {
        feed(app, keys, &test_fs::fixture_fs());
    }

    /// Where the first file shows after `keys`, once its 100 lines have loaded.
    fn shown_after(keys: &str) -> (Mode, Option<usize>) {
        let mut app = on_first_file("");
        for key in keys.chars() {
            press(&mut app, &key.to_string());
            if let Some(job) = app.take_preview_request() {
                app.apply_preview(done(job.path, 100));
            }
        }
        (app.preview.mode, app.peek().map(Peek::height))
    }

    #[test]
    fn l_goes_from_the_row_to_the_peek_to_the_page_and_h_back() {
        let page = Mode::Page { back: Back::Peek };

        assert_eq!(shown_after(""), (Mode::Hidden, None));
        assert_eq!(shown_after("l"), (Mode::Peek, Some(6)));
        assert_eq!(shown_after("ll"), (page, Some(6)));
        assert_eq!(shown_after("llh"), (Mode::Peek, Some(6)));
        assert_eq!(shown_after("llhh"), (Mode::Hidden, None));
    }

    #[test]
    fn enter_opens_the_page_which_every_back_key_closes() {
        for key in ["h", "<Esc>", "q", "<Tab>"] {
            let mut app = on_first_file("<CR>");
            assert_eq!(app.active_region(), Region::Page, "{key}");
            assert!(app.is_page_covering(), "{key}");

            press(&mut app, key);

            assert_eq!(app.preview.mode, Mode::Hidden, "{key}");
            assert_eq!(app.cursor(), 7, "{key}");
        }
    }

    #[test]
    fn a_second_peek_closes_the_first() {
        let mut app = on_first_file("l");
        answer(&mut app, lines(100));

        press(&mut app, "jl");
        app.take_preview_request();

        assert_eq!(app.preview_path(), Some(cursor_path(&app).as_path()));
        assert_eq!(app.peek_row(), Some(8));
    }

    #[test]
    fn a_peek_scrolls_the_tree_the_least_that_shows_it() {
        let mut app = on_first_file("");
        app.set_viewport(12);

        press(&mut app, "l");
        answer(&mut app, lines(100));

        // Eight rows down to the file's, and the four of its peek.
        assert_eq!((app.offset(), app.cursor()), (0, 7));

        press(&mut app, "hjl");
        answer(&mut app, lines(100));
        assert_eq!((app.offset(), app.cursor()), (1, 8));
    }

    #[test]
    fn folding_a_peek_above_the_cursor_keeps_the_cursors_line() {
        let mut app = on_first_file("l");
        app.set_viewport(6);
        answer(&mut app, lines(100));
        press(&mut app, "jj");
        let line = |app: &App| app.tree_lines().line_of(app.cursor()) - app.offset();
        let before = line(&app);

        app.fold_peek();

        assert_eq!(line(&app), before);
    }

    #[test]
    fn a_page_goes_back_to_the_scroll_it_left() {
        let mut app = on_first_file("");
        app.set_viewport(6);
        press(&mut app, "<C-e>");
        let before = (app.cursor(), app.offset());

        press(&mut app, "<CR>");
        answer(&mut app, lines(100));
        app.lay_out_page(34, 30);
        press(&mut app, "20jh");

        assert_eq!((app.cursor(), app.offset()), before);
    }

    #[test]
    fn a_kept_peek_follows_the_cursor_and_requests_each_file_once() {
        let mut app = on_first_file("P");
        let first = app.take_preview_request().expect("a request");
        assert_eq!(first.path, cursor_path(&app));
        assert!(app.take_preview_request().is_none());

        press(&mut app, "j");
        let second = app.take_preview_request().expect("a request");

        assert_eq!(second.path, cursor_path(&app));
        assert_ne!(second.path, first.path);
        assert!(first.cancel.is_cancelled());
    }

    #[test]
    fn rows_passed_between_two_draws_are_never_requested() {
        let mut app = on_first_file("P");
        app.take_preview_request();

        press(&mut app, "jjj");

        assert_eq!(file_request(&mut app), cursor_path(&app));
        assert!(app.take_preview_request().is_none());
    }

    #[test]
    fn a_kept_peek_closes_on_a_folder_and_opens_again_on_a_file() {
        let mut app = on_first_file("P");
        answer(&mut app, lines(100));
        assert!(app.peek().is_some());

        press(&mut app, "gg");
        assert!(app.take_preview_request().is_none());
        assert_eq!((app.preview.mode, app.peek()), (Mode::Hidden, None));

        press(&mut app, "7j");
        assert_eq!(file_request(&mut app), cursor_path(&app));
    }

    #[test]
    fn the_kept_peek_folds_with_its_key_alone() {
        let mut app = on_first_file("P");
        answer(&mut app, lines(100));

        press(&mut app, "h");
        press(&mut app, "7j");
        app.take_preview_request();
        assert_eq!(app.preview.mode, Mode::Peek);

        press(&mut app, "P");
        app.take_preview_request();
        assert_eq!(app.preview.mode, Mode::Hidden);
    }

    #[test]
    fn a_stale_result_is_dropped() {
        let mut app = on_first_file("P");
        let stale = file_request(&mut app);
        press(&mut app, "j");
        let current = file_request(&mut app);

        assert_eq!(app.apply_preview(done(stale, 3)), Flow::Continue);
        assert!(app.preview_content().is_none());

        assert_eq!(app.apply_preview(done(current, 3)), Flow::Redraw);
        assert_eq!(app.preview_content().map(size), Some(3));
    }

    #[test]
    fn a_loaded_picture_gets_a_terminal_image_until_the_page_moves_on() {
        let mut app = on_first_file("P");
        answer(
            &mut app,
            Content::Picture(Picture {
                image: DynamicImage::new_rgb8(2, 2),
                width: 2,
                height: 2,
            }),
        );
        assert!(app.preview_image().is_some());

        press(&mut app, "j");
        app.take_preview_request();
        assert!(app.preview_image().is_none());

        app.apply_preview(done(cursor_path(&app), 3));
        assert!(app.preview_image().is_none());
    }

    #[test]
    fn the_move_keys_move_the_pages_cursor() {
        let mut app = on_first_file("<CR>");
        answer(&mut app, lines(100));
        app.lay_out_page(34, 10);

        let mut seen = Vec::new();
        for keys in ["5j", "G", "<C-u>"] {
            press(&mut app, keys);
            seen.push((app.page_cursor(), app.page_offset()));
        }

        assert_eq!(seen, [(5, 0), (99, 90), (94, 85)]);
        assert_eq!(app.cursor(), 7);
    }

    #[test]
    fn a_page_asked_for_at_a_line_centres_it() {
        let mut app = on_first_file("");
        let path = cursor_path(&app);

        app.show_on_page(path.clone(), NonZeroUsize::new(50));
        answer(&mut app, lines(100));
        app.lay_out_page(34, 10);
        assert_eq!((app.page_cursor(), app.page_offset()), (49, 44));

        app.show_on_page(path, NonZeroUsize::new(80));
        assert!(app.take_preview_request().is_none());
        app.lay_out_page(34, 10);
        assert_eq!((app.page_cursor(), app.page_offset()), (79, 74));
    }

    pub(in crate::app) fn launched_edit(app: &mut App) -> (PathBuf, Option<NonZeroUsize>) {
        match &app.take_rex_requests()[..] {
            [Request::Float(float)] => edited(float),
            other => panic!("expected an edit, got {other:?}"),
        }
    }

    #[test]
    fn edit_opens_at_the_line_that_shows() {
        let path = cursor_path(&on_first_file(""));
        let edited_after = |keys, content, moves| {
            let mut app = on_first_file(keys);
            answer(&mut app, content);
            app.lay_out_page(34, 10);
            press(&mut app, moves);
            let (edited, line) = launched_edit(&mut app);
            assert_eq!(edited, path, "{keys}");
            line.map(NonZeroUsize::get)
        };

        assert_eq!(edited_after("<CR>", lines(100), "jje"), Some(3));
        assert_eq!(edited_after("d", diff_of(&["a", "b"]), "]ce"), Some(11));
        assert_eq!(edited_after("l", lines(100), "e"), None);
    }

    #[test]
    fn edit_from_a_peek_opens_at_its_change() {
        let mut app = on_first_file("");
        changed(&mut app, &["a-file-name-longer-than-thirty-cells.txt"]);
        press(&mut app, "l");
        answer(&mut app, diff_of(&["a", "b"]));

        press(&mut app, "]ce");

        assert_eq!(launched_edit(&mut app).1, NonZeroUsize::new(11));
    }

    #[test]
    fn edit_opens_at_the_line_the_page_waits_for() {
        let mut app = on_first_file("");
        let path = cursor_path(&app);

        app.show_on_page(path.clone(), NonZeroUsize::new(7));
        press(&mut app, "e");

        assert_eq!(launched_edit(&mut app), (path, NonZeroUsize::new(7)));
    }

    #[test]
    fn d_opens_the_page_of_a_file_or_folders_diff() {
        for keys in ["d", "ggjd"] {
            let mut app = on_first_file(keys);

            assert_eq!(app.active_region(), Region::Page, "{keys}");
            assert_eq!(diff_request(&mut app), cursor_path(&app), "{keys}");
        }
    }

    #[test]
    fn d_switches_an_open_peek_or_page_and_leaves_the_next_file_its_own_view() {
        for open in ["l", "<CR>"] {
            let mut app = on_first_file(open);
            app.take_preview_request();

            press(&mut app, "d");
            assert_eq!(diff_request(&mut app), cursor_path(&app), "{open}");

            press(&mut app, "d");
            assert_eq!(file_request(&mut app), cursor_path(&app), "{open}");
        }

        let mut app = on_first_file("P");
        app.take_preview_request();
        press(&mut app, "d");
        assert_eq!(diff_request(&mut app), cursor_path(&app));
        press(&mut app, "j");
        assert_eq!(file_request(&mut app), cursor_path(&app));
    }

    #[test]
    fn d_keeps_the_pages_line() {
        let mut app = on_first_file("<CR>d");
        answer(&mut app, diff_of(&["one", "two", "three"]));
        app.lay_out_page(34, 10);
        press(&mut app, "]c");
        assert_eq!(app.page_line(), NonZeroUsize::new(11));

        press(&mut app, "d");
        answer(&mut app, lines(100));
        app.lay_out_page(34, 10);
        assert_eq!(app.page_line(), NonZeroUsize::new(11));

        press(&mut app, "10jd");
        answer(&mut app, diff_of(&["one", "two", "three"]));
        app.lay_out_page(34, 10);
        assert_eq!(app.page_line(), NonZeroUsize::new(21));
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
        let mut app = on_first_file("d");
        let path = diff_request(&mut app);

        assert_eq!(
            app.apply_preview(drawing(path.clone(), "delta")),
            Flow::Redraw
        );
        assert_eq!(app.preview_drawing(), Some("delta"));

        app.apply_preview(diff_done(path, 3));
        assert_eq!(app.preview_content().map(size), Some(3));
    }

    #[test]
    fn a_refreshing_diff_stays_shown_while_its_pager_draws() {
        let mut app = on_first_file("d");
        let path = diff_request(&mut app);
        app.apply_preview(diff_done(path.clone(), 3));
        app.refresh_diff();

        assert_eq!(app.apply_preview(drawing(path, "delta")), Flow::Continue);
        assert_eq!(app.preview_content().map(size), Some(3));
    }

    #[test]
    fn a_job_draws_at_the_width_the_page_last_drew() {
        let mut app = on_first_file("d");
        app.lay_out_page(40, 10);

        let job = app.take_preview_request().expect("a request");
        assert_eq!(job.width.load(Ordering::Relaxed), 40);

        app.lay_out_page(72, 10);
        assert_eq!(job.width.load(Ordering::Relaxed), 72);
    }

    #[test]
    fn a_page_that_grows_wide_enough_for_the_pager_asks_for_its_diff_again() {
        let mut app = on_first_file("d");
        app.lay_out_page(40, 10);
        let path = diff_request(&mut app);
        app.apply_preview(diff_done(path.clone(), 3));
        app.lay_out_page(59, 10);
        assert!(app.take_preview_request().is_none());

        app.lay_out_page(60, 10);

        assert_eq!(diff_request(&mut app), path);
    }

    #[test]
    fn a_resize_asks_again_for_the_shown_diff() {
        let fs = test_fs::fixture_fs();
        let mut app = on_first_file("d");
        let path = diff_request(&mut app);
        app.apply_preview(diff_done(path.clone(), 3));

        let flow = flow_for_input(&mut app, &Event::Resize(120, 40), &fs);

        assert_eq!(flow, Flow::Redraw);
        assert_eq!(diff_request(&mut app), path);
    }

    #[test]
    fn a_changed_file_opens_in_its_diff() {
        for open in ["l", "<CR>", "P"] {
            let mut app = on_first_file("");
            changed(&mut app, &["a-file-name-longer-than-thirty-cells.txt"]);

            press(&mut app, open);

            assert_eq!(diff_request(&mut app), cursor_path(&app), "{open}");
        }
    }

    #[test]
    fn a_file_the_agent_edited_since_the_last_git_read_opens_in_its_diff() {
        let mut app = on_first_file("");
        touch(
            &mut app,
            ended_edit_of("a-file-name-longer-than-thirty-cells.txt", NOW_MS),
        );

        press(&mut app, "l");

        assert_eq!(diff_request(&mut app), cursor_path(&app));
    }

    #[test]
    fn a_file_whose_diff_is_empty_opens_in_its_lines() {
        let mut app = on_first_file("");
        changed(&mut app, &["a-file-name-longer-than-thirty-cells.txt"]);
        press(&mut app, "l");

        answer(&mut app, diff_of(&[]));

        assert_eq!(file_request(&mut app), cursor_path(&app));
    }

    #[test]
    fn a_diff_asked_for_by_its_key_stays_when_it_is_empty() {
        let mut app = on_first_file("d");

        answer(&mut app, diff_of(&[]));

        assert!(app.take_preview_request().is_none());
        assert_eq!(app.preview_kind(), PreviewKind::Diff);
    }

    #[test]
    fn an_open_peek_turns_to_the_diff_once_git_sees_a_change() {
        let mut app = on_first_file("l");
        answer(&mut app, lines(100));

        changed(&mut app, &["a-file-name-longer-than-thirty-cells.txt"]);

        assert_eq!(diff_request(&mut app), cursor_path(&app));
    }

    /// Puts the tree cursor on the root-relative `path`, listing the folders above it, and
    /// gives the tree git's `statuses`.
    fn on_with_statuses(app: &mut App, path: &str, statuses: &[(&str, GitStatus)]) {
        app.tree
            .reveal(Path::new(path), &test_fs::fixture_fs())
            .unwrap();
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
    fn a_file_inside_a_new_folder_opens_in_its_diff() {
        let mut app = app();
        on_with_statuses(
            &mut app,
            "crates/core/lib.rs",
            &[
                ("crates", GitStatus::Untracked),
                ("crates/core", GitStatus::Untracked),
            ],
        );

        press(&mut app, "l");

        assert_eq!(diff_request(&mut app), cursor_path(&app));
    }

    #[test]
    fn a_clean_file_beside_a_new_folder_opens_in_its_lines() {
        let mut app = app();
        on_with_statuses(
            &mut app,
            "crates/Cargo.toml",
            &[
                ("crates", GitStatus::Untracked),
                ("crates/core", GitStatus::Untracked),
            ],
        );

        press(&mut app, "l");

        assert_eq!(file_request(&mut app), cursor_path(&app));
    }

    #[test]
    fn a_stale_file_result_is_dropped_in_the_diff_view() {
        let mut app = on_first_file("d");
        app.take_preview_request();

        assert_eq!(
            app.apply_preview(done(cursor_path(&app), 3)),
            Flow::Continue
        );
        assert!(app.preview_content().is_none());
    }

    #[test]
    fn a_git_read_refreshes_the_shown_diff() {
        let mut app = on_first_file("d");
        let path = diff_request(&mut app);
        app.apply_preview(diff_done(path.clone(), 3));

        let read = AppEvent::GitRead(GitRead {
            root: PathBuf::from(test_fs::ROOT),
            repo: None,
        });
        let flow = flow_for_event(&mut app, read, &test_fs::fixture_fs());

        assert_eq!(flow, Flow::Redraw);
        assert_eq!(diff_request(&mut app), path);
        assert_eq!(app.preview_content().map(size), Some(3));
    }

    /// An app on a page of 100 changes, its cursor five rows past the first, waiting on a refresh;
    /// with the page's path and the refresh's job.
    fn refreshing_diff() -> (App, PathBuf, PreviewJob) {
        let mut app = on_first_file("d");
        let path = diff_request(&mut app);
        app.apply_preview(diff_done(path.clone(), 100));
        app.lay_out_page(34, 10);
        press(&mut app, "5j");
        assert!(app.refresh_diff());
        let job = app.take_preview_request().expect("a refresh");

        (app, path, job)
    }

    #[test]
    fn only_a_refresh_of_the_shown_diff_may_reuse_its_draw() {
        let mut app = on_first_file("d");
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
    fn a_landed_refresh_keeps_the_pages_cursor() {
        let (mut app, path, _) = refreshing_diff();
        let before = app.page_cursor();

        assert_eq!(app.apply_preview(diff_done(path, 50)), Flow::Redraw);
        app.lay_out_page(34, 10);

        assert_eq!(app.page_cursor(), before);
        assert_eq!(app.preview_content().map(size), Some(50));
    }

    #[test]
    fn the_newest_of_two_refreshes_shows() {
        let (mut app, path, first) = refreshing_diff();

        assert!(app.refresh_diff());
        app.take_preview_request().expect("a second refresh");
        assert!(first.cancel.is_cancelled());

        app.apply_preview(diff_done(path.clone(), 50));
        app.apply_preview(diff_done(path, 70));
        assert_eq!(app.preview_content().map(size), Some(70));
    }

    #[test]
    fn closing_the_page_cancels_a_refresh_and_drops_its_result() {
        let (mut app, path, job) = refreshing_diff();

        press(&mut app, "h");
        app.take_preview_request();

        assert!(job.cancel.is_cancelled());
        assert_eq!(app.apply_preview(diff_done(path, 50)), Flow::Continue);
    }

    #[test]
    fn a_repeat_result_for_the_loaded_file_is_ignored() {
        let mut app = on_first_file("l");
        let path = file_request(&mut app);
        app.apply_preview(done(path.clone(), 3));

        assert_eq!(app.apply_preview(done(path, 9)), Flow::Continue);
        assert_eq!(app.preview_content().map(size), Some(3));
    }

    /// The change the peek is at, from 1, and how many there are.
    fn peeked_change(app: &App) -> (usize, usize) {
        (app.preview.change + 1, app.preview.hunks.len())
    }

    #[test]
    fn a_kept_peek_goes_to_each_edit_only_while_the_cursor_is_the_agents() {
        for (takes_cursor, change) in [(false, 2), (true, 1)] {
            let mut app = on_first_file("P");
            app.hand_back();
            touch(&mut app, ended_edit_of("README.md", NOW_MS));
            app.advance(test_fs::now(), &test_fs::fixture_fs());
            answer(&mut app, diff_of(&["one", "two"]));
            if takes_cursor {
                press(&mut app, "kj");
            }

            hear(&mut app, ended_edit_of("README.md", NOW_MS));
            app.refresh_diff();
            answer(&mut app, diff_of(&["one", "new", "two"]));

            assert_eq!(peeked_change(&app), (change, 3), "{takes_cursor}");
        }
    }

    #[test]
    fn a_search_hit_opens_the_file_and_not_its_diff() {
        let mut app = on_first_file("d");
        app.take_preview_request();

        app.show_on_page(cursor_path(&app), NonZeroUsize::new(4));

        assert_eq!(app.preview_kind(), PreviewKind::File);
        assert_eq!(file_request(&mut app), cursor_path(&app));
    }

    #[test]
    fn a_page_leaves_the_tree_a_line_for_each_row() {
        let mut app = on_first_file("l");
        answer(&mut app, lines(100));
        let height = app.tree_lines().len() - app.rows().len();
        assert_eq!(height, app.peek().map_or(0, Peek::height));

        press(&mut app, "jj<CR>");

        assert_eq!(app.tree_lines(), RowLines::from(app.rows().len()));
    }
}
