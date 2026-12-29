//! A file's peek, page and place beside the tree: what each shows, which one has the keys, and
//! when it asks the `Previewer` for a file or a diff.

use std::fmt;
use std::io;
use std::num::NonZeroUsize;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU16;
use std::time::{Duration, SystemTime};

use agent_filetree::keymap::Action;
use agent_filetree::preview::{
    Content, DiffGroups, PAGER_MIN_WIDTH, Patch, PreviewDone, PreviewJob, PreviewKind,
    PreviewPosition,
};
use agent_filetree::tree::{Fs, GitStatus, Kind, NodeId};
use agent_filetree_core::{Badge, FeedLine, FileBadge, Outcome};
use ratatui_image::picker::Picker;
use ratatui_image::protocol::StatefulProtocol;

use super::indent::{Depths, Indent, Unit};
use super::loader::{Applied, Loader};
use super::page::{Body, Gutter, Landing, Page, PageRow, Shape};
use super::peek::{self, Calls, Peek, PeekBody};
use super::row_lines::{Block, RowLines};
use super::step::Direction;
use super::view::View;
use super::{App, Cause, DiffBody, Flow};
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
pub(super) const TOGGLE_DIFF: Action = Action {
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
    /// On a page in a frame beside the tree, which has the keys and which it follows.
    Beside {
        /// What closing it shows.
        back: Back,
    },
    /// On a page that has the keys, over the pane or in a frame beside the tree.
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
    /// A look, which keeps the page beside the tree until it closes.
    Look,
    /// What showed before the look the page is in, which going back closes.
    BeforeLook,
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
    /// Whether the file has a block under its row, shown or folded.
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

/// How long a page may take to load before it says so.
const SLOW: Duration = Duration::from_millis(200);

/// A page as it is on screen.
#[derive(Debug, Clone)]
struct Shown {
    path: PathBuf,
    kind: PreviewKind,
    content: Arc<Content>,
    page: Page,
}

/// The page that had the keys before the user went to the tree for a while.
#[derive(Debug)]
pub(super) struct PageAside {
    back: Back,
    /// `None` when it had not loaded.
    shown: Option<Shown>,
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
    /// What the loaded file, or the file of the loaded diff, indents a level by.
    unit: Unit,
    /// The change the peek is at.
    change: usize,
    /// The peek's parts, once its content is loaded.
    peek: Option<Peek>,
    page: Page,
    /// The page before, which stays on screen with its `image` until this one loads or is slow to.
    held: Option<Shown>,
    /// When the page that shows, a file's or a call's, first drew without the content it waits on.
    pub(super) waits_since: Option<SystemTime>,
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
            unit: Unit::KEPT,
            change: 0,
            peek: None,
            page: Page::new(),
            held: None,
            waits_since: None,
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
        self.held = None;
        self.waits_since = None;
        self.page = Page::new();
        self.page.land(Landing::Change(0));
    }

    /// Clears the page for the next one, which shows `kind`, and holds it on screen until that has
    /// loaded.
    fn clear_for_next(&mut self, kind: PreviewKind) {
        let held = self.shown();
        let image = self.image.take().filter(|_| held.is_some());
        let waits_since = self.waits_since;

        self.clear(kind);

        self.held = held;
        self.image = image;
        self.waits_since = waits_since;
    }

    /// The page on screen; `None` until its content has drawn.
    fn shown(&self) -> Option<Shown> {
        if self.held.is_some() {
            return self.held.clone();
        }
        if !self.page.is_laid_out() {
            return None;
        }

        Some(Shown {
            path: self.loader.path()?.to_path_buf(),
            kind: self.loader.kind(),
            content: self.loader.shared_content()?,
            page: self.page.clone(),
        })
    }

    fn drop_held(&mut self) {
        if self.held.take().is_some() {
            self.image = None;
        }
    }

    /// Puts `shown` back on screen.
    fn restore(&mut self, shown: Shown) {
        self.clear(shown.kind);
        self.loader.restore(shown.path, shown.content);
        self.page = shown.page;
        self.take_in_content();
    }

    /// Finds the changes of the content that loaded, and makes a picture's terminal image.
    fn take_in_content(&mut self) {
        self.find_changes();
        self.image = match self.loader.content() {
            Some(Content::Picture(picture)) => Some(Box::new(ImageState(
                self.picker.new_resize_protocol(picture.image.clone()),
            ))),
            _ => None,
        };
    }

    /// Finds the changes of the content that loaded and the unit it is indented by, both of which
    /// take reading all of it.
    fn find_changes(&mut self) {
        self.hunks = self.patch().map_or_default(|patch| patch.hunks().collect());
        self.unit = match self.loader.content() {
            Some(Content::Text { lines, .. }) => Unit::of_file(lines),
            Some(Content::Diff { patch, .. }) => Unit::of_diff(&patch.lines),
            _ => Unit::KEPT,
        };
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
        a if a == &TOGGLE_DIFF => {
            if !app.trade_nvim() {
                app.toggle_diff();
            }
        }
        a if a == &TOGGLE_PREVIEW => app.toggle_kept_peek(),
        a if a == &SWITCH_REGION => match app.preview.mode {
            Mode::Beside { .. } => app.enter_page(),
            Mode::Page { .. } => app.release_page(),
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
            Mode::Beside { .. } | Mode::Page { .. } => true,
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
            Mode::Hidden | Mode::Peek | Mode::Beside { .. } => Region::Tree,
        }
    }

    /// Whether a page has the keys, or the feed below a call's page does.
    pub fn is_page_open(&self) -> bool {
        self.active_region() == Region::Page || self.inspected().is_some()
    }

    /// Whether an open page takes the whole pane but the open feed, the row of keys and the footer.
    pub fn is_page_covering(&self) -> bool {
        self.is_page_open() && !self.is_look_across_window() && !self.has_room_beside()
    }

    /// Whether a file shows on a page, with the keys or beside the tree.
    pub fn is_page_shown(&self) -> bool {
        matches!(self.preview.mode, Mode::Beside { .. } | Mode::Page { .. })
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

    /// The path of the file's page on screen, which stays the one before while the next loads.
    pub fn shown_path(&self) -> Option<&Path> {
        match &self.preview.held {
            Some(held) => Some(&held.path),
            None => self.preview_path(),
        }
    }

    /// The view of the file's page on screen.
    pub fn shown_kind(&self) -> PreviewKind {
        match &self.preview.held {
            Some(held) => held.kind,
            None => self.preview_kind(),
        }
    }

    /// The content of the file's page on screen.
    pub fn shown_content(&self) -> Option<&Content> {
        match &self.preview.held {
            Some(held) => Some(&held.content),
            None => self.preview_content(),
        }
    }

    /// Times how long the page has waited for its content, and gives up the page held in its place
    /// once that is slow. A frame that draws a page calls it first.
    pub fn time_page(&mut self, now: SystemTime) {
        let is_waiting = match self.inspect_diff() {
            Some(body) => matches!(body, DiffBody::Loading { .. }),
            None => self.is_file_loading(),
        };
        if !is_waiting {
            self.preview.waits_since = None;
            return;
        }

        self.preview.waits_since.get_or_insert(now);
        if self.is_page_slow(now) {
            self.preview.drop_held();
        }
    }

    /// Whether the page has waited so long for its content that it says so.
    pub fn is_page_slow(&self, now: SystemTime) -> bool {
        self.preview
            .waits_since
            .is_some_and(|since| since + SLOW <= now)
    }

    /// How long until the page has waited long enough to say so.
    pub(super) fn next_slow_page(&self, now: SystemTime) -> Option<Duration> {
        let slow_at = self.preview.waits_since? + SLOW;

        slow_at
            .duration_since(now)
            .ok()
            .filter(|left| !left.is_zero())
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

    /// The page on screen: inspect's while it is open, else the file's.
    pub(super) fn page(&self) -> &Page {
        if self.inspected().is_some() {
            &self.inspect.page
        } else if let Some(held) = &self.preview.held {
            &held.page
        } else {
            &self.preview.page
        }
    }

    /// As [`Self::page`]. `page_mut` skips a held page instead, because no key acts on one.
    pub(super) fn shown_page_mut(&mut self) -> &mut Page {
        if self.inspected().is_some() {
            &mut self.inspect.page
        } else if let Some(held) = &mut self.preview.held {
            &mut held.page
        } else {
            &mut self.preview.page
        }
    }

    /// The badge that the commit of the page's file or its push left; `None` while git sees changes
    /// in it.
    pub fn committed(&self) -> Option<&FileBadge> {
        let path = self.shown_path()?;
        let file = self.store.shown()?.badges.get(path)?;
        let is_clean = self
            .tree
            .find(path)
            .is_some_and(|id| PreviewKind::opening(self.git_status_of(id)) == PreviewKind::File);

        (is_clean && matches!(file.badge, Badge::Committed | Badge::Pushed)).then_some(file)
    }

    /// The rows of the page that shows, as last laid out.
    pub fn page_rows(&self) -> &[PageRow] {
        self.page().rows()
    }

    /// The columns before the code of the page that shows, as last laid out.
    pub fn page_gutter(&self) -> Gutter {
        self.page().gutter()
    }

    /// The rows of the line under the page's cursor.
    #[cfg(test)]
    pub fn page_cursor_rows(&self) -> Range<usize> {
        self.page().cursor_rows()
    }

    /// The rows the frame being drawn lights for the page's cursor, which stays at the edge of what
    /// that frame shows while the wheel drags it there.
    pub fn drawn_page_cursor_rows(&self) -> Range<usize> {
        self.page().drawn_cursor_rows()
    }

    /// The first row of the page once it rests.
    #[cfg(test)]
    pub fn page_offset(&self) -> usize {
        self.page().view.offset()
    }

    /// The first row the frame being drawn shows of the page.
    pub fn drawn_page_offset(&self) -> usize {
        self.page().drawn_offset()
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
            Mode::Beside { .. } => preview.loader.line(),
            Mode::Page { .. } => preview.page.line_number().or(preview.loader.line()),
        }
    }

    /// The line the peek's change starts on.
    fn peek_line(&self) -> Option<NonZeroUsize> {
        self.change_line(self.preview.hunks.get(self.preview.change)?)
    }

    fn change_line(&self, hunk: &Range<usize>) -> Option<NonZeroUsize> {
        let patch = self.preview.patch()?;

        patch.lines[patch.first_change(hunk)].number
    }

    /// Where the file's page goes once it is next laid out.
    pub(super) fn page_landing(&self) -> Option<Landing> {
        self.preview.page.landing()
    }

    /// The line of the loaded file at [`Self::page_landing`].
    pub(super) fn landing_line(&self) -> Option<NonZeroUsize> {
        let hunks = &self.preview.hunks;
        match self.page_landing()? {
            Landing::Line(line) => Some(line),
            Landing::Change(change) => self.change_line(hunks.get(change)?),
            Landing::LastChange => self.change_line(hunks.last()?),
        }
    }

    /// Lays the page out in a body `width` columns wide and `height` rows tall, and asks again for
    /// a diff that is now wide enough for the user's pager to draw.
    pub fn lay_out_page(&mut self, width: u16, height: usize) {
        let shape = Shape {
            width,
            fields: 0,
            is_committed: self.committed().is_some(),
            has_next: self.has_next_file_to_visit(),
        };
        let preview = &mut self.preview;
        preview.loader.set_width(width);

        let (page, content) = match &mut preview.held {
            Some(held) => (&mut held.page, Some(&*held.content)),
            None => (&mut preview.page, preview.loader.content()),
        };
        page.lay_out(Body::of(content, width), shape, height);
    }

    /// Points inspect at the feed cursor's call while it is open, or else the peek or the page at
    /// its node, then hands over the job that view waits on, once; the loop calls it before each
    /// draw and after it, and submits the job to the `Previewer`. In a pane wide enough for the
    /// user's pager, a page's diff goes after the draw that gives the page its width.
    pub fn take_preview_request(&mut self) -> Option<PreviewJob> {
        let has_room_for_pager = self.frame_columns() >= PAGER_MIN_WIDTH;
        let loader = if self.follow_feed() {
            &mut self.inspect.diff
        } else {
            self.follow_cursor();
            if self.preview.mode == Mode::Peek {
                self.preview.loader.set_width(0);
            }
            self.lay_out_peek();
            &mut self.preview.loader
        };

        if has_room_for_pager && loader.awaits_width() {
            return None;
        }
        loader.take_request()
    }

    /// Shows `path` on its page, or on the one beside the tree, with the cursor on `line`, centred,
    /// once the file loads. The page follows the tree cursor at the next `take_preview_request`, so
    /// a caller such as `open_at` moves that onto `path` first (`Tree::reveal` gives its row).
    pub fn show_on_page(&mut self, path: PathBuf, line: Option<NonZeroUsize>) {
        if !self.is_page_shown() {
            self.enter_page();
        }

        let preview = &mut self.preview;
        let is_shown =
            preview.loader.kind() == PreviewKind::File && preview.loader.set_line(&path, line);
        if !is_shown {
            preview.clear_for_next(PreviewKind::File);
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
        let revealed = self.reveal(path, fs);
        if !matches!(revealed, Ok(Some(_))) {
            // A path the tree can't show may still have opened folders above it.
            self.refresh_rows(Cause::User(self.cursor_node()));
            return revealed.map(|_| false);
        }

        self.refresh_rows(Cause::User(self.tree.find(path)));
        self.show_folder();
        self.show_on_page(path.to_path_buf(), Some(line));

        Ok(true)
    }

    /// Opens the peek of the file `id` in place of any other.
    pub(super) fn open_peek(&mut self, id: NodeId) {
        self.preview.mode = Mode::Peek;
        self.show_node(id, None);
    }

    /// Opens the page of the cursor's node, or gives the keys to the one beside the tree.
    pub(super) fn enter_page(&mut self) {
        let (back, is_new) = match self.preview.mode {
            Mode::Page { .. } => return,
            Mode::Beside { back } => (back, false),
            Mode::Peek if self.is_peek_on_cursor() => (Back::Peek, true),
            Mode::Peek | Mode::Hidden => (Back::Tree, true),
        };

        self.leave_feed();

        self.show_in(Mode::Page { back });
        if is_new {
            self.land_on_peeks_change();
        }
    }

    /// Starts the page at the change its file's peek is at.
    pub(super) fn land_on_peeks_change(&mut self) {
        let preview = &mut self.preview;
        preview.page.land(Landing::Change(preview.change));
    }

    /// Shows the file in `mode`, keeping the cursor's row where it is on screen.
    pub(super) fn show_in(&mut self, mode: Mode) {
        self.reflow(|app| app.preview.mode = mode);
    }

    /// Shows the file as it did `before`, on the cursor's node, which may have moved since; a folder
    /// has no peek, and a file's is at the change nearest the page's line.
    pub(super) fn show_as_before(&mut self, before: Mode) {
        let line = self.shown_line();
        let is_on_folder = self
            .cursor_node()
            .is_none_or(|id| self.tree.node(id).kind() == &Kind::Dir);
        match before {
            Mode::Hidden => self.preview.hide(),
            Mode::Peek if is_on_folder => self.preview.hide(),
            Mode::Peek => {
                self.preview.drop_held();
                self.show_in(Mode::Peek);
            }
            mode => self.show_in(mode),
        }

        if self.preview.mode == Mode::Peek {
            self.peek_near(line);
        }
    }

    /// Goes from the page back to what was open before it; says whether a page was open.
    pub(super) fn leave_page(&mut self) -> bool {
        let Mode::Page { back } = self.preview.mode else {
            return false;
        };

        self.go_back(back);
        true
    }

    fn go_back(&mut self, back: Back) {
        match back {
            Back::Tree => self.show_as_before(Mode::Hidden),
            Back::Peek => self.show_as_before(Mode::Peek),
            Back::Look => self.show_as_before(Mode::Beside { back }),
            Back::BeforeLook => self.close_look(),
        }
    }

    /// The line under the cursor of the page on screen, when the page is of the open file.
    fn shown_line(&self) -> Option<NonZeroUsize> {
        self.page()
            .line_number()
            .filter(|_| self.is_page_shown() && self.shown_path() == self.preview_path())
    }

    /// Puts the peek in the view its file opens in, whichever a key picked on the page, and at the
    /// change nearest `line`.
    fn peek_near(&mut self, line: Option<NonZeroUsize>) {
        let node = self.peeked_row().map(|row| self.rows[row].id);
        let is_picked_by_key = self.preview.picked_by == PickedBy::Key;
        if let Some(id) =
            node.filter(|&id| is_picked_by_key && self.opening_kind(id) != self.preview_kind())
        {
            self.show_node(id, None);
            if let Some(line) = line {
                self.preview.page.land(Landing::Line(line));
            }
            return;
        }

        let nearest = line.and_then(|line| self.preview.patch()?.nearest_hunk(line));
        if let Some(change) = nearest {
            self.preview.change = change;
            self.lay_out_peek();
        }
    }

    /// Goes from a page over the pane to the tree, and returns the page that had the keys, for
    /// [`Self::return_to_page`]; `None` when none did, or a call's page.
    pub(super) fn set_page_aside(&mut self) -> Option<PageAside> {
        let is_covering = self.is_page_covering();
        if is_covering {
            self.close_inspect();
        }
        let Mode::Page { back } = self.preview.mode else {
            return None;
        };

        let shown = self.preview.shown();
        if is_covering {
            self.leave_page();
        }

        Some(PageAside { back, shown })
    }

    /// Opens the page that was set aside, at the line it was on.
    pub(super) fn return_to_page(&mut self, aside: PageAside) {
        let back = match aside.back {
            // The look has closed since.
            Back::Look | Back::BeforeLook if !self.is_look_open() => Back::Tree,
            back => back,
        };
        self.show_in(Mode::Page { back });
        if let Some(shown) = aside.shown {
            self.preview.restore(shown);
        }
    }

    /// Gives the page's keys to the tree: one beside it stays, and one over the pane goes back.
    pub(super) fn release_page(&mut self) {
        match self.preview.mode {
            Mode::Page { back } if !self.is_page_covering() => {
                self.preview.mode = Mode::Beside { back };
            }
            _ => {
                self.leave_page();
            }
        }
    }

    /// Closes a page beside the tree that no look opened; says whether there was one.
    pub(super) fn close_beside(&mut self) -> bool {
        match self.preview.mode {
            Mode::Beside {
                back: back @ (Back::Tree | Back::Peek),
            } => {
                self.go_back(back);
                true
            }
            _ => false,
        }
    }

    /// Closes the page or the peek that shows, or takes the keys back from the page of a look.
    pub(super) fn close_file(&mut self) {
        match self.preview.mode {
            Mode::Hidden | Mode::Beside { .. } => {}
            Mode::Page {
                back: Back::Look | Back::BeforeLook,
            } => self.release_page(),
            Mode::Peek | Mode::Page { .. } => self.reflow(|app| app.preview.hide()),
        }
    }

    /// Whether the cursor is on the row the peek is under.
    pub(super) fn is_peek_on_cursor(&self) -> bool {
        self.preview.mode == Mode::Peek && self.peeked_row() == Some(self.cursor())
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
    pub(super) fn toggle_diff(&mut self) {
        let is_open = match self.preview.mode {
            Mode::Hidden => false,
            Mode::Peek => self.is_peek_on_cursor(),
            Mode::Beside { .. } | Mode::Page { .. } => true,
        };
        let kind = match self.preview.loader.kind() {
            PreviewKind::Diff if is_open => PreviewKind::File,
            PreviewKind::Diff | PreviewKind::File => PreviewKind::Diff,
        };
        let line = self.shown_line();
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

    /// The row of the peek's file, which the tree can fold away.
    pub(super) fn peeked_row(&self) -> Option<usize> {
        let path = self
            .preview_path()
            .filter(|_| self.preview.mode.has_peek())?;
        self.row_of(path)
    }

    /// The row the peek shows under; `None` while its file's page beside the tree or its row's menu
    /// folds it.
    pub fn peek_row(&self) -> Option<usize> {
        self.peeked_row()
            .filter(|_| !self.is_page_framed() && !self.is_peek_under_menu())
    }

    /// Whether the page that has the keys shows beside the tree.
    fn is_page_framed(&self) -> bool {
        self.active_region() == Region::Page && !self.is_page_covering()
    }

    fn is_peek_under_menu(&self) -> bool {
        self.menu
            .as_ref()
            .is_some_and(|menu| Some(menu.path()) == self.preview_path())
    }

    /// The peek's parts, once its file is loaded.
    pub fn peek(&self) -> Option<&Peek> {
        self.preview.peek.as_ref()
    }

    /// The indent of each line the peek shows, drawn as deep as a narrow page draws it.
    pub fn peek_indents(&self) -> Vec<Indent> {
        let Some(Peek {
            body: PeekBody::Lines(shown),
            ..
        }) = &self.preview.peek
        else {
            return Vec::new();
        };
        let unit = self.preview.unit;

        match self.preview.loader.content() {
            Some(Content::Text { lines, .. }) => {
                Depths::of_file(unit).indents(&lines[shown.clone()])
            }
            Some(Content::Diff { patch, .. }) => {
                let Some(hunk) = self.preview.hunks.get(self.preview.change) else {
                    return Vec::new();
                };
                let depths = Depths::of_hunk(unit, &patch.lines[hunk.clone()]);
                let to_last = patch.lines[hunk.start..shown.end].iter();
                depths
                    .indents(to_last.map(|line| &line.text))
                    .split_off(shown.start - hunk.start)
            }
            _ => Vec::new(),
        }
    }

    /// The lines the tree's rows take, with the peek's under its own. While a menu folds the peek its
    /// lines are blank ones below the last row, so that no row has to move down to fill the tree.
    pub fn tree_lines(&self) -> RowLines {
        let height = self.preview.peek.as_ref().map_or(0, Peek::height);
        let block = self.peek_row().map(|row| Block { row, height });
        let blanks = if self.peeked_row().is_some() && self.is_peek_under_menu() {
            height
        } else {
            0
        };

        RowLines::new(self.rows.len(), block.filter(|_| height > 0)).with_blanks(blanks)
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
                    peek::Space {
                        tallest: peek::tallest(self.view.height().get()),
                        has_keys: self.is_key_hint_shown(),
                    },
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

        let has_jumped = self.has_jumped();
        change(self);

        if self.tree_lines() != before {
            let line = before.line_of(row).saturating_sub(offset);
            if self.hold_row(row, line) && !has_jumped {
                self.keep_rest();
            }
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
        self.page_mut().view_mut()
    }

    pub(super) fn page_mut(&mut self) -> &mut Page {
        if self.inspected().is_some() {
            &mut self.inspect.page
        } else {
            &mut self.preview.page
        }
    }

    /// Points a peek that stays under the cursor, or a page, at the cursor's node; the file keeps
    /// its view while it stays the same one, but a peek of a file git now sees otherwise opens in
    /// the view for that. Closes a peek whose row the tree no longer shows.
    pub(super) fn follow_cursor(&mut self) {
        match self.preview.mode {
            Mode::Hidden | Mode::Peek if self.preview.keeps_peek => self.follow_with_peek(),
            Mode::Hidden => return,
            Mode::Peek if self.peeked_row().is_none() => self.reflow(|app| app.preview.hide()),
            Mode::Peek => {}
            Mode::Beside { .. } | Mode::Page { .. } => {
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
            .peeked_row()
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

    /// The view node `id` opens in: the one for its git status, but the diff for a file the agent
    /// changed since the last git read, and for a folder, which has no lines of its own.
    fn opening_kind(&self, id: NodeId) -> PreviewKind {
        let is_folder = self.tree.node(id).kind() == &Kind::Dir;

        if is_folder || self.is_changed_by_agent(&self.tree.path(id)) {
            PreviewKind::Diff
        } else {
            PreviewKind::opening(self.git_status_of(id))
        }
    }

    /// Shows node `id` in `picked`, or else in the view it opens in, which is a folder's only one.
    /// The page on screen stays until that has loaded.
    fn show_node(&mut self, id: NodeId, picked: Option<PreviewKind>) {
        let path = self.tree.path(id);
        let kind = picked
            .filter(|_| self.tree.node(id).kind() != &Kind::Dir)
            .unwrap_or_else(|| self.opening_kind(id));

        self.reflow(|app| {
            if app.is_page_shown() {
                app.preview.clear_for_next(kind);
            } else {
                app.preview.clear(kind);
            }
        });
        let status = self.git_status_of(id);
        self.preview.picked_by = picked.map_or(PickedBy::Status(status), |_| PickedBy::Key);

        self.preview.loader.request(path, None);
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
            .follows_new_changes_with_peek()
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

    /// Takes in the content that just opened, in place of the page held for it. A file whose diff
    /// turned out empty shows its lines instead, unless a key asked for the diff.
    fn place_opened(&mut self) {
        self.preview.page.change(None);
        let is_unchanged = self
            .preview
            .patch()
            .is_some_and(|patch| patch.lines.is_empty());
        if is_unchanged
            && let PickedBy::Status(status) = self.preview.picked_by
            && let Some(path) = self.preview_path()
            && let Some(row) = self.row_of(path).map(|row| self.rows[row])
            && !row.is_ghost()
            && self.tree.node(row.id).kind() != &Kind::Dir
        {
            self.show_node(row.id, Some(PreviewKind::File));
            self.preview.picked_by = PickedBy::Status(status);
            return;
        }

        let preview = &mut self.preview;
        preview.held = None;
        preview.waits_since = None;
        preview.take_in_content();
        preview.change = match preview.page.landing() {
            Some(Landing::LastChange) => preview.hunks.len().saturating_sub(1),
            Some(Landing::Line(line)) => preview
                .patch()
                .and_then(|patch| patch.nearest_hunk(line))
                .unwrap_or(0),
            Some(Landing::Change(_)) | None => 0,
        };
        self.lay_out_peek();
    }

    /// Whether the kept peek goes to each new change in its file, which it does while the tree is
    /// the agent's.
    fn follows_new_changes_with_peek(&self) -> bool {
        self.preview.keeps_peek && !self.is_tree_users()
    }

    /// Takes in a newer diff, going to the first change that `older` lacks, when given, and else
    /// staying where it is.
    fn place_refreshed(&mut self, older: Option<&Patch>) {
        let preview = &mut self.preview;
        preview.find_changes();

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
    use agent_filetree::rex::{News, Request};
    use crossterm::event::Event;
    use image::DynamicImage;
    use ratatui::layout::Rect;
    use ratatui::text::Line;

    use super::*;
    use crate::app::shimmer::tests::{ended_edit_of, hear, touch};
    use crate::app::tests::{app, edited, feed};
    use crate::app::{AppEvent, LineAt, flow_for_event, flow_for_input};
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
        if !keys.is_empty() {
            feed(app, keys, &test_fs::fixture_fs());
        }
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

    /// An app 110 columns wide with the cursor on its first file, after `keys`.
    fn wide(keys: &str) -> App {
        let mut app = on_first_file("");
        app.lay_out_look(Rect::new(0, 0, 110, 41));
        press(&mut app, keys);
        app
    }

    #[test]
    fn tab_hands_the_keys_of_a_page_beside_the_tree_back_and_forth() {
        for (keys, back) in [("<CR>", Back::Tree), ("l<CR>", Back::Peek)] {
            let mut app = wide(keys);
            assert_eq!(app.preview.mode, Mode::Page { back }, "{keys}");

            press(&mut app, "<Tab>j");
            assert_eq!(app.preview.mode, Mode::Beside { back }, "{keys}");
            assert_eq!(app.cursor(), 8, "{keys}");
            let followed = app.take_preview_request().map(|job| job.path);
            assert_eq!(followed, Some(cursor_path(&app)), "{keys}");

            press(&mut app, "<Tab>");
            assert_eq!(app.preview.mode, Mode::Page { back }, "{keys}");
        }
    }

    #[test]
    fn a_page_beside_the_tree_closes_to_what_was_open_before_it() {
        for (open, shown) in [("<CR>", Mode::Hidden), ("l<CR>", Mode::Peek)] {
            for close in ["h", "<Esc>", "<Tab><Esc>", "<Tab><Tab>h"] {
                let mut app = wide(&format!("{open}{close}"));

                assert_eq!(app.preview.mode, shown, "{open}{close}");
                assert_eq!(app.peek_row(), (shown == Mode::Peek).then_some(7));

                app = wide(&format!("{open}<Tab>gg<Tab>h"));
                assert_eq!(app.preview.mode, Mode::Hidden, "a folder has no peek");
            }
        }
    }

    #[test]
    fn a_pane_that_narrows_closes_the_page_beside_its_tree() {
        let mut app = wide("<CR><Tab>");

        let narrower = Event::Resize(80, 41);
        flow_for_input(&mut app, &narrower, &test_fs::fixture_fs());

        assert_eq!(app.preview.mode, Mode::Hidden);
    }

    #[test]
    fn space_closes_the_page_beside_the_tree_when_no_window_has_more_room() {
        let mut app = wide("<CR><Tab><Space>");

        let nowhere = AppEvent::Rex(News::Place(None));
        flow_for_event(&mut app, nowhere, &test_fs::fixture_fs());

        assert_eq!(app.preview.mode, Mode::Hidden);
    }

    #[test]
    fn a_page_beside_the_tree_folds_its_peek() {
        let mut app = wide("l");
        answer(&mut app, lines(100));
        let peeked = app.tree_lines();
        assert_eq!(app.peek_row(), Some(7));

        press(&mut app, "l");
        assert_eq!(
            (app.peek_row(), app.tree_lines()),
            (None, app.rows().len().into())
        );

        press(&mut app, "h");
        assert_eq!((app.peek_row(), app.tree_lines()), (Some(7), peeked));
    }

    #[test]
    fn a_rows_menu_folds_its_peek_and_no_row_above_moves() {
        for keys in ["", "G"] {
            let mut app = on_first_file(keys);
            app.set_viewport(10);
            press(&mut app, "l");
            answer(&mut app, lines(100));
            let before = (app.peek_row(), app.tree_lines(), app.offset());

            press(&mut app, "m");
            app.set_viewport(10);
            assert_eq!((app.peek_row(), app.offset()), (None, before.2), "{keys}");
            let below = app.tree_lines().at(app.cursor() + 1);
            assert!(!matches!(below, Some(LineAt::Block(_))), "{keys}");

            press(&mut app, "<Esc>");
            app.set_viewport(10);
            let after = (app.peek_row(), app.tree_lines(), app.offset());
            assert_eq!(after, before, "{keys}");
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
            seen.push((app.page_cursor_rows().start, app.page_offset()));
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
        assert_eq!((app.page_cursor_rows().start, app.page_offset()), (49, 44));

        app.show_on_page(path, NonZeroUsize::new(80));
        assert!(app.take_preview_request().is_none());
        app.lay_out_page(34, 10);
        assert_eq!((app.page_cursor_rows().start, app.page_offset()), (79, 74));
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
    fn a_folder_on_a_page_always_shows_its_diff() {
        let mut beside = wide("<CR>");
        answer(&mut beside, lines(100));
        beside.lay_out_page(62, 10);
        press(&mut beside, "<Tab>ggj");
        assert_eq!(diff_request(&mut beside), cursor_path(&beside));

        let mut covering = on_first_file("ggjd");
        diff_request(&mut covering);
        press(&mut covering, "d");
        assert_eq!(diff_request(&mut covering), cursor_path(&covering));
    }

    #[test]
    fn a_broken_link_is_read_like_a_file_so_that_its_view_says_why_it_is_empty() {
        for open in ["l", "<CR>"] {
            let mut app = on_first_file(&format!("5j{open}"));

            let path = file_request(&mut app);

            assert_eq!(path.file_name(), Some("link-broken".as_ref()), "{open}");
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

    #[test]
    fn going_back_to_a_changed_files_peek_shows_the_change_nearest_the_pages_line() {
        let three = || diff_of(&["one", "two", "three"]);
        for (keys, change) in [("5j", 1), ("6j", 2), ("19j", 3)] {
            let mut app = on_first_file("");
            changed(&mut app, &["a-file-name-longer-than-thirty-cells.txt"]);
            press(&mut app, "l");
            answer(&mut app, three());
            press(&mut app, "<CR>d");
            answer(&mut app, lines(100));
            app.lay_out_page(34, 10);

            press(&mut app, keys);
            press(&mut app, "h");
            answer(&mut app, three());

            assert_eq!(app.preview.mode, Mode::Peek, "{keys}");
            assert_eq!(peeked_change(&app), (change, 3), "{keys}");
        }
    }

    #[test]
    fn going_back_from_a_diffs_page_keeps_its_change() {
        let mut app = on_first_file("");
        changed(&mut app, &["a-file-name-longer-than-thirty-cells.txt"]);
        press(&mut app, "l");
        answer(&mut app, diff_of(&["one", "two", "three"]));
        press(&mut app, "<CR>");
        app.lay_out_page(34, 10);

        press(&mut app, "]ch");

        assert!(app.take_preview_request().is_none());
        assert_eq!(peeked_change(&app), (2, 3));
    }

    #[test]
    fn a_page_keeps_its_place_while_a_palette_or_the_name_search_is_open() {
        for (open, close) in [
            ("m", "<Esc>"),
            ("m", "m"),
            ("?", "<Esc>"),
            ("g/", "<Esc>"),
            ("zi", "<Esc>"),
            ("/", "<Esc>"),
            ("/mod", "<C-c>"),
        ] {
            for (back, width) in [("", 34), ("l", 34), ("", 110)] {
                let mut app = on_first_file("");
                app.lay_out_look(Rect::new(0, 0, width, 41));
                press(&mut app, back);
                press(&mut app, "<CR>");
                answer(&mut app, lines(100));
                app.lay_out_page(34, 10);
                press(&mut app, "30j3k");
                let place = |app: &App| {
                    let path = app.preview_path().map(Path::to_path_buf);
                    let rows = (app.page_cursor_rows(), app.page_offset());
                    (app.preview.mode, path, app.preview_kind(), rows)
                };
                let before = place(&app);

                press(&mut app, open);
                app.take_preview_request();
                press(&mut app, close);
                app.take_preview_request();
                app.lay_out_page(34, 10);

                assert_eq!(place(&app), before, "{back}{open}{close} at {width}");
            }
        }
    }

    #[test]
    fn a_diffs_page_that_comes_back_from_a_name_search_asks_for_newer_changes() {
        let mut app = on_first_file("d");
        answer(&mut app, diff_of(&["one"]));
        app.lay_out_page(34, 10);

        press(&mut app, "/<Esc>");

        assert_eq!(app.preview_content().map(size), Some(1));
        answer(&mut app, diff_of(&["one", "two"]));
        assert_eq!(app.preview_content().map(size), Some(2));
    }

    #[test]
    fn a_name_search_from_a_page_shows_the_tree_and_keeping_it_stays_there() {
        let mut app = on_first_file("<CR>");
        answer(&mut app, lines(100));

        press(&mut app, "/mod");
        assert_eq!(app.active_region(), Region::Tree);

        press(&mut app, "<CR><Esc>");
        assert_eq!(app.active_region(), Region::Tree);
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
    fn a_diff_in_a_wide_pane_is_asked_for_once_a_frame_has_sized_its_page() {
        let mut app = wide("d");
        assert!(app.take_preview_request().is_none());
        app.lay_out_page(62, 10);
        answer(&mut app, diff_of(&["one"]));
        assert!(app.take_preview_request().is_none());

        // The next page is as wide as the last.
        press(&mut app, "dd");
        assert_eq!(diff_request(&mut app), cursor_path(&app));

        // One too narrow for the pager is sized too.
        app.lay_out_page(56, 10);
        press(&mut app, "dd");
        assert!(app.take_preview_request().is_none());
        app.lay_out_page(56, 10);
        assert_eq!(diff_request(&mut app), cursor_path(&app));
    }

    #[test]
    fn a_file_or_a_peek_in_a_wide_pane_is_asked_for_before_the_frame() {
        let mut app = wide("<CR>");
        assert_eq!(file_request(&mut app), cursor_path(&app));

        let mut app = wide("ld");
        assert_eq!(diff_request(&mut app), cursor_path(&app));
    }

    #[test]
    fn a_page_that_grows_wide_enough_for_the_pager_opens_its_diff_again() {
        let mut app = on_first_file("d");
        app.lay_out_page(40, 10);
        let path = diff_request(&mut app);
        app.apply_preview(diff_done(path.clone(), 3));
        app.lay_out_page(59, 10);
        assert!(app.take_preview_request().is_none());

        app.lay_out_page(60, 10);

        let job = app.take_preview_request().expect("a request");
        assert_eq!((job.path, job.reading), (path, Reading::Open));
    }

    #[test]
    fn a_page_that_grows_while_its_diff_loads_asks_for_it_again_once_it_lands() {
        let mut app = on_first_file("d");
        app.lay_out_page(40, 10);
        let path = diff_request(&mut app);

        app.lay_out_page(60, 10);
        assert!(app.take_preview_request().is_none());

        app.apply_preview(diff_done(path.clone(), 3));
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
        app.refresh_rows(Cause::User(app.tree.find(Path::new(path))));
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
        let before = app.page_cursor_rows().start;

        assert_eq!(app.apply_preview(diff_done(path, 50)), Flow::Redraw);
        app.lay_out_page(34, 10);

        assert_eq!(app.page_cursor_rows().start, before);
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
    fn a_kept_peek_goes_to_each_edit_until_the_user_takes_the_tree() {
        for (takes_cursor, change) in [(false, 2), (true, 1)] {
            let mut app = on_first_file("P");
            touch(&mut app, ended_edit_of("README.md", NOW_MS));
            press(&mut app, "f");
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
