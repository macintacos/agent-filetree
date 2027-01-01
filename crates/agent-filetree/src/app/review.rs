//! Review mode: every change of the branch in one diff beside a list of its files, with comments on
//! its lines that go to the agent together. This is its state and what its keys do.

mod actions;
mod arrival;
mod comments;
mod document;
mod files;
mod landing;
mod pointer;
mod search;
mod sidebar;
mod text_box;

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::num::NonZeroUsize;
use std::ops::Range;
use std::path::{Path, PathBuf};

use agent_filetree::keymap::Action;
use agent_filetree::review::{
    Base, Comment, Notes, Remark, ReviewError, ReviewFile, ReviewNews, ReviewOf, Section,
};

pub(super) use self::actions::{
    ACTIONS, COMMENT, DELETE_COMMENT, SUBMIT, SUGGEST, VIEWED, perform, perform_open, type_key,
};
pub use self::actions::{REVIEW, REVIEW_ONLY};
pub use self::comments::Editor;
pub(super) use self::comments::pasted;
pub use self::document::{Card, CardPart, DocRow, DocRowKind};
pub(super) use self::pointer::{Clicked, Reach};
pub use self::pointer::{EditorKey, ReviewTarget};
pub use self::sidebar::{Group, SideRow};

use self::arrival::{Arrival, AtHand};
use self::document::{Document, FileRows, PlacedCard, Spot, drawn_row, text_rows};
use self::files::Files;
use self::pointer::LastClick;
use self::search::Search;
use super::navigate::{BOTTOM, SCROLL_DOWN, SCROLL_UP, TOP};
use super::page::{Gutter, PageRow, patch_rows, shared_gutter};
use super::palette::{Lines, List};
use super::step::Direction;
use super::view::{self, View};
use super::{App, Flow, Notice};

/// How many rows above a change or a file's first change show, when there are as many.
const LEAD: usize = 3;
/// The widest a comment's text gets, which stays easy to read.
const MAX_TEXT: u16 = 70;

/// The two parts of a review.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewPart {
    /// The list of comments and files.
    Sidebar,
    Diff,
}

/// Whether there is a diff to show.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// Git has yet to answer.
    #[default]
    Reading,
    Read,
    Failed(ReviewError),
}

/// The room a frame has for a review.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ReviewRoom {
    /// Whether both parts show, side by side.
    pub is_split: bool,
    pub sidebar_height: usize,
    pub diff_width: u16,
    pub diff_height: usize,
}

/// Whether the user opened or closed a file, which wins over what its state does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fold {
    Open,
    Closed,
}

impl Fold {
    fn of(is_open: bool) -> Self {
        if is_open { Fold::Open } else { Fold::Closed }
    }

    fn flipped(self) -> Self {
        match self {
            Fold::Open => Fold::Closed,
            Fold::Closed => Fold::Open,
        }
    }
}

/// A file's rows, and what they were laid out for.
#[derive(Debug)]
struct Laid {
    digest: u64,
    gutter: Gutter,
    width: u16,
    rows: Vec<PageRow>,
    changes: Vec<usize>,
}

/// How much of the diff's rows a change left wrong.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stale {
    #[default]
    No,
    /// Which rows show, but not what any file's lines take.
    Rows,
    Files,
}

#[derive(Debug)]
struct Sidebar {
    view: View,
    rows: Vec<SideRow>,
    closed: BTreeSet<Group>,
    /// What the cursor is on.
    at: SideRow,
}

/// What review mode shows, which stays while it is closed so that it opens where it was left.
#[derive(Debug)]
pub struct Review {
    is_open: bool,
    /// Whether the look was opened for the review, which leaving it closes.
    has_look: bool,
    standing: Standing,
    /// Whose review it is, once git has answered.
    held: Option<ReviewOf>,
    base: Option<Base>,
    files: Files,
    notes: Notes,
    folds: HashMap<String, Fold>,

    room: ReviewRoom,
    gutter: Gutter,
    laid: HashMap<String, Laid>,
    /// The patch line each comment on lines stands under, which whatever changes the files or the
    /// comments keeps right.
    under: HashMap<u64, Option<usize>>,
    document: Document,
    stale: Stale,

    view: View,
    at: Spot,
    /// The line a selection started on, which goes to the cursor's.
    selected_from: Option<Spot>,
    sidebar: Sidebar,
    /// The part the user chose; until then the diff has the keys where both show.
    chosen: Option<ReviewPart>,
    /// What to open at, until a key, a click or the wheel says otherwise.
    landing: Option<Spot>,
    /// What the user last opened it on.
    opened_on: Option<AtHand>,
    /// What it is on its way to, until git's answer has that file.
    arrival: Option<Arrival>,
    editor: Option<Editor>,
    search: Search,
    last_click: Option<LastClick>,

    /// The comments on their way to the agent, and whose review they are of.
    sent: Option<(ReviewOf, Vec<u64>)>,
    wants_read: bool,
    /// The notes to write, the latest of each review.
    unkept: VecDeque<(ReviewOf, Notes)>,
}

impl Default for Review {
    fn default() -> Self {
        Self {
            is_open: false,
            has_look: false,
            standing: Standing::default(),
            held: None,
            base: None,
            files: Files::default(),
            notes: Notes::default(),
            folds: HashMap::new(),
            room: ReviewRoom::default(),
            gutter: Gutter::default(),
            laid: HashMap::new(),
            under: HashMap::new(),
            document: Document::default(),
            stale: Stale::No,
            view: View::new(),
            at: Spot::Name(0),
            selected_from: None,
            sidebar: Sidebar {
                view: View::new(),
                rows: Vec::new(),
                closed: BTreeSet::from([Group::Files(Section::Generated)]),
                at: SideRow::File(0),
            },
            chosen: None,
            landing: None,
            opened_on: None,
            arrival: None,
            editor: None,
            search: Search::default(),
            last_click: None,
            sent: None,
            wants_read: false,
            unkept: VecDeque::new(),
        }
    }
}

/// What the views read.
impl Review {
    pub fn standing(&self) -> Standing {
        self.standing
    }

    /// The ref the branch is compared with; `None` for its last commit.
    pub fn base_name(&self) -> Option<&str> {
        self.base.as_ref()?.name.as_deref()
    }

    /// The changed files.
    pub fn files(&self) -> &[ReviewFile] {
        self.files.changed()
    }

    /// The file at `index`, changed or only commented on.
    pub fn file(&self, index: usize) -> &ReviewFile {
        &self.files.all()[index]
    }

    /// Whether the file at `index` still differs from the base.
    pub fn is_changed(&self, index: usize) -> bool {
        self.files.is_changed(index)
    }

    pub fn is_viewed(&self, index: usize) -> bool {
        let file = self.file(index);
        self.is_changed(index) && self.notes.is_viewed(&file.path, file.digest)
    }

    /// Whether the file at `index` changed after the user marked it viewed.
    pub fn is_changed_since_viewed(&self, index: usize) -> bool {
        self.notes.viewed.contains_key(&self.file(index).path) && !self.is_viewed(index)
    }

    pub fn viewed_count(&self) -> usize {
        (0..self.files().len())
            .filter(|&file| self.is_viewed(file))
            .count()
    }

    /// Whether the diff of the file at `index` shows.
    pub fn is_file_open(&self, index: usize) -> bool {
        let file = self.file(index);
        match self.folds.get(&file.path) {
            Some(fold) => *fold == Fold::Open,
            None => !self.is_viewed(index) && file.section != Section::Generated,
        }
    }

    pub fn comment(&self, id: u64) -> Option<&Comment> {
        self.notes.comment(id)
    }

    pub fn comments(&self) -> &[Comment] {
        &self.notes.comments
    }

    pub fn saved_count(&self) -> usize {
        self.notes.saved().count()
    }

    /// What `card` draws on its row `part`, when that is one of its words or of the code it suggests.
    pub fn card_row(&self, card: Card, part: &CardPart) -> Option<String> {
        let (text, row) = match part {
            CardPart::Words(row) => (self.words(card)?, row),
            CardPart::Code(row) => (self.code(card)?, row),
            CardPart::Title | CardPart::Kinds | CardPart::Suggests | CardPart::Keys => return None,
        };

        Some(drawn_row(text, row))
    }

    fn words(&self, card: Card) -> Option<&str> {
        match card {
            Card::Editor => Some(self.editor()?.text()),
            Card::Comment(id) => Some(&self.comment(id)?.remark.body),
        }
    }

    /// The code `card` suggests; `None` when it suggests to delete the lines, or nothing.
    pub fn code(&self, card: Card) -> Option<&str> {
        match card {
            Card::Editor => self.editor()?.code(),
            Card::Comment(id) => self.comment(id)?.remark.suggestion.as_ref()?.code(),
        }
    }

    pub fn gutter(&self) -> Gutter {
        self.gutter
    }

    pub fn rows(&self) -> &[DocRow] {
        self.document.rows()
    }

    pub fn offset(&self) -> usize {
        self.view.offset()
    }

    /// The rows of the line or comment under the diff's cursor.
    pub fn cursor_rows(&self) -> Range<usize> {
        let row = self.document.row_of(self.at);
        row.map_or(0..0, |row| self.document.block_at(row))
    }

    /// Whether the line that `row` shows is one of several selected.
    pub fn is_selected(&self, row: usize) -> bool {
        let (Some((file, lines)), Some(Spot::Line { file: of, line })) =
            (self.selection(), self.document.spot_at(row))
        else {
            return false;
        };
        file == of && lines.contains(&line)
    }

    /// Whether lines are being selected, or were for the comment being typed.
    pub fn is_selecting(&self) -> bool {
        self.selected_from.is_some()
    }

    /// The number of the line under the cursor, for the lines the file has now.
    pub fn line_number(&self) -> Option<NonZeroUsize> {
        let Spot::Line { file, line } = self.at else {
            return None;
        };
        let file = self.files.all().get(file)?;
        file.patch.lines.get(line)?.number
    }

    pub fn is_on_comment(&self) -> bool {
        matches!(self.at, Spot::Comment(_))
    }

    /// The index of the file the cursor is in; `None` with nothing to review.
    pub fn current_file(&self) -> Option<usize> {
        let file = match self.at {
            Spot::Name(file) | Spot::Line { file, .. } => file,
            Spot::Comment(id) => self.file_of(id)?,
        };

        (file < self.files.all().len()).then_some(file)
    }

    /// Whether a change starts below the cursor.
    pub fn has_change_below(&self) -> bool {
        let cursor = self.cursor_rows().start;
        self.document
            .changes()
            .last()
            .is_some_and(|&row| row > cursor)
    }

    pub fn has_file_below(&self) -> bool {
        self.current_file()
            .is_some_and(|file| file + 1 < self.files.all().len())
    }

    pub fn sidebar_rows(&self) -> &[SideRow] {
        &self.sidebar.rows
    }

    pub fn sidebar_offset(&self) -> usize {
        self.sidebar.view.offset()
    }

    pub fn sidebar_cursor(&self) -> usize {
        self.sidebar.view.cursor()
    }

    pub fn is_group_open(&self, group: Group) -> bool {
        !self.sidebar.closed.contains(&group)
    }

    /// The part that has the keys.
    pub fn part(&self) -> ReviewPart {
        self.chosen.unwrap_or(if self.room.is_split {
            ReviewPart::Diff
        } else {
            ReviewPart::Sidebar
        })
    }

    pub fn is_split(&self) -> bool {
        self.room.is_split
    }
}

/// The rows, and the cursor over them.
impl Review {
    /// Fits the rows to `room`, keeping what shows in place.
    pub fn lay_out(&mut self, room: ReviewRoom) {
        let is_new = room != self.room;
        if room.diff_width != self.room.diff_width {
            self.stale = Stale::Files;
        }
        self.room = room;
        self.settle();

        self.view
            .set_height(room.diff_height, self.document.rows().len());
        self.sidebar
            .view
            .set_height(room.sidebar_height, self.sidebar.rows.len());
        if self.editor.is_some() {
            self.show_editor();
        } else if is_new && let Some(spot) = self.landing {
            self.land_on(spot);
        }
    }

    /// Builds again what a change left wrong.
    fn settle(&mut self) {
        if self.stale > Stale::No {
            self.compose();
        }
        self.list();
    }

    fn mark_stale(&mut self, stale: Stale) {
        self.stale = self.stale.max(stale);
    }

    fn compose(&mut self) {
        let pin = self.pin();
        if self.stale == Stale::Files {
            let files = self.files.all().iter();
            let patches = files.map(|file| &file.patch.lines[..]);
            self.gutter = shared_gutter(patches, self.room.diff_width);
            self.lay_files();
        }
        self.stale = Stale::No;

        let mut cards = self.place_cards();
        let files = self.files.all().iter().enumerate();
        let files = files.map(|(index, file)| {
            // One not laid out yet stands in for a file without changes, so it has no rows.
            let laid = self.laid.get(&file.path);
            FileRows {
                rows: laid.map_or(&[], |laid| &laid.rows),
                changes: laid.map_or(&[], |laid| &laid.changes),
                is_open: self.is_file_open(index),
                cards: std::mem::take(&mut cards[index]),
            }
        });
        self.document = Document::new(files);
        // The box moves only the rows below it, and nothing goes to a match while it is typed in.
        if self.editor.is_none() {
            self.find_matches();
        }

        let len = self.document.rows().len();
        let row = self.document.row_of(self.at).or_else(|| {
            let name = self.current_file().map(Spot::Name);
            name.and_then(|name| self.document.row_of(name))
        });
        self.view.keep(row.unwrap_or_default(), len);
        // The comment being edited shows as the box, and is where the cursor goes back to.
        if self.editor.is_none()
            && let Some(spot) = self.document.spot_at(self.view.cursor())
        {
            self.at = spot;
        }
        if let Some((spot, line)) = pin
            && let Some(row) = self.document.row_of(spot)
        {
            self.view.hold(row, line, len);
        }
        if self.editor.is_some() {
            self.show_editor();
        }
    }

    /// Lays out the files whose rows were for another width or diff, and forgets those of files that
    /// are gone.
    fn lay_files(&mut self) {
        let (gutter, width) = (self.gutter, self.room.diff_width);
        let mut before = std::mem::take(&mut self.laid);
        for file in self.files.all() {
            let kept = before.remove(&file.path).filter(|laid| {
                (laid.digest, laid.gutter, laid.width) == (file.digest, gutter, width)
            });
            let laid = kept.unwrap_or_else(|| {
                let (rows, changes) = patch_rows(&file.patch.lines, gutter, width);
                Laid {
                    digest: file.digest,
                    gutter,
                    width,
                    rows,
                    changes,
                }
            });
            self.laid.insert(file.path.clone(), laid);
        }
    }

    /// What holds its place on screen while the rows change, and the line of the screen it is on: the
    /// cursor's spot, or the first that shows once the wheel left that off screen.
    fn pin(&self) -> Option<(Spot, usize)> {
        let offset = self.view.offset();
        let shown = offset..offset + self.view.height().get();
        let cursor = self
            .document
            .row_of(self.at)
            .filter(|row| shown.contains(row));
        let row = cursor.or_else(|| {
            let stops = self.document.stops();
            stops
                .get(stops.partition_point(|&row| row < offset))
                .copied()
        })?;

        Some((self.document.spot_at(row)?, row.saturating_sub(offset)))
    }

    /// The columns a comment's text wraps at, past the gutter.
    pub fn text_width(&self) -> usize {
        // The blank at the right end of its ground.
        let room = self.room.diff_width.saturating_sub(self.gutter.code_x + 1);
        usize::from(room.min(MAX_TEXT))
    }

    /// The cards of each file, in the order they stand in.
    fn place_cards(&self) -> Vec<Vec<PlacedCard>> {
        let width = self.text_width();
        let code_rows = |code: Option<&str>| code.map_or_default(|code| text_rows(code, width));
        let mut cards = vec![Vec::new(); self.files.all().len()];

        let edited = self.editor.as_ref().and_then(|editor| editor.id);
        for comment in self.comments() {
            if edited != Some(comment.id)
                && let Some(file) = self.files.index_of(&comment.path)
            {
                let Remark {
                    body, suggestion, ..
                } = &comment.remark;
                let words = match body.as_str() {
                    "" => Vec::new(),
                    body => text_rows(body, width),
                };
                cards[file].push(PlacedCard {
                    under: self.line_above(comment.id),
                    card: Card::Comment(comment.id),
                    words,
                    code: suggestion.as_ref().map(|it| code_rows(it.code())),
                });
            }
        }

        if let Some(editor) = &self.editor
            && let Some(file) = self.files.index_of(&editor.path)
        {
            cards[file].push(PlacedCard {
                under: editor.under,
                card: Card::Editor,
                words: text_rows(editor.text(), width),
                code: editor.is_suggesting().then(|| code_rows(editor.code())),
            });
        }
        for file_cards in &mut cards {
            file_cards.sort_by_key(|card| card.under);
        }

        cards
    }

    /// The line of its file's patch that the comment stands under; `None` for the file's name.
    fn line_above(&self, id: u64) -> Option<usize> {
        self.under.get(&id).copied().flatten()
    }

    /// The index of the file the comment is about.
    fn file_of(&self, id: u64) -> Option<usize> {
        self.files.index_of(&self.notes.comment(id)?.path)
    }

    /// Every comment with where it stands, from the top of the diff.
    fn placed_comments(&self) -> Vec<((usize, Option<usize>), u64)> {
        let comments = self.comments().iter();
        let mut placed: Vec<_> = comments
            .filter_map(|comment| {
                let file = self.files.index_of(&comment.path)?;
                Some(((file, self.line_above(comment.id)), comment.id))
            })
            .collect();
        placed.sort();

        placed
    }

    /// Lists the sidebar's rows, with its cursor on what the diff shows unless it has the keys.
    fn list(&mut self) {
        let comments: Vec<u64> = self
            .placed_comments()
            .into_iter()
            .map(|(_, id)| id)
            .collect();
        self.sidebar.rows = sidebar::rows(&comments, self.files(), &self.sidebar.closed);

        if self.part() == ReviewPart::Diff
            && let Some(file) = self.current_file()
        {
            self.sidebar.at = SideRow::File(file);
        }
        let row_of = |at| self.sidebar.rows.iter().position(|row| *row == at);
        let heading = self
            .sidebar
            .at
            .group(self.files.all())
            .map(SideRow::Heading);
        let row = row_of(self.sidebar.at).or_else(|| row_of(heading?));
        let cursor = self.sidebar.view.cursor();
        self.sidebar
            .view
            .keep(row.unwrap_or(cursor), self.sidebar.rows.len());
    }

    /// Moves the diff's cursor when `action` is a Move action, and says whether it was one. While
    /// lines are selected it stays among the lines of their file.
    fn move_in_diff(&mut self, action: &Action, count: Option<NonZeroUsize>) -> bool {
        if [&TOP, &BOTTOM].contains(&action)
            && let (Some(number), Some(file)) = (count, self.current_file())
        {
            if let Some(row) = self.document.row_numbered(file, number.get()) {
                self.rest_on(row);
            }
            return true;
        }

        let len = self.document.rows().len();
        let lines = self
            .selected_file()
            .map(|file| self.document.code_stops(file));
        let stops = lines.as_deref().unwrap_or(self.document.stops());
        if !List::new(&mut self.view, Lines::At(stops, len)).go(action, count) {
            return false;
        }
        if let Some(spot) = self.document.spot_at(self.view.cursor()) {
            self.at = spot;
        }
        // A scroll by rows moves on through what is taller than one.
        if ![&SCROLL_DOWN, &SCROLL_UP].contains(&action) {
            self.show_block();
        }

        true
    }

    /// Scrolls the least needed to show all of what the cursor is on, or as much as fits.
    fn show_block(&mut self) {
        let (block, len) = (self.cursor_rows(), self.document.rows().len());
        if block.len() > 1 {
            self.view.move_to(block.end - 1, len);
            self.view.move_to(block.start, len);
        }
    }

    /// Puts the diff's cursor on what is at `row`, scrolling so that rows above and below it show.
    fn rest_on(&mut self, row: usize) {
        let Some(spot) = self.document.spot_at(row) else {
            return;
        };
        self.at = spot;
        self.view.move_near(row, LEAD, self.document.rows().len());
        self.show_block();
    }

    /// Puts the cursor on `row`, a change's first, with the change and a few rows above it on
    /// screen.
    fn rest_on_change(&mut self, row: usize) {
        let height = self.view.height().get();
        let run = self.document.rows()[row..]
            .iter()
            .take_while(|row| matches!(&row.kind, DocRowKind::Line(part) if part.kind.is_change()));
        let end = row + run.count().min(height);
        let first = row.saturating_sub(LEAD);
        let is_shown = self.view.offset() <= first && end <= self.view.offset() + height;

        self.rest_on(row);
        if !is_shown {
            let len = self.document.rows().len();
            self.view.hold(row, LEAD.min((height - 1) / 2), len);
        }
    }

    /// Goes `count` changes on or back, staying among the lines of a selection's file.
    fn go_to_change(&mut self, direction: Direction, count: usize) {
        let within = match self.selected_file() {
            Some(file) => self.document.rows_of(file),
            None => 0..self.document.rows().len(),
        };
        let cursor = self.cursor_rows().start;
        let changes = self.document.changes().iter().copied();
        let changes = changes.filter(|row| within.contains(row));
        let row = match direction {
            Direction::Next => changes.filter(|&row| row > cursor).take(count).last(),
            Direction::Prev => {
                let before = changes.rev().filter(|&row| row < cursor);
                before.take(count).last()
            }
        };

        if let Some(row) = row {
            self.rest_on_change(row);
        }
    }

    /// Goes `count` files on or back.
    fn step_file(&mut self, direction: Direction, count: usize) {
        let Some(file) = self.current_file() else {
            return;
        };
        let last = self.files.all().len() - 1;
        self.go_to_file(match direction {
            Direction::Next => file.saturating_add(count).min(last),
            Direction::Prev => file.saturating_sub(count),
        });
    }

    /// Puts the cursor on the first change of the file at `index`, or on its name while it is closed,
    /// with its lines from the top of the view.
    fn go_to_file(&mut self, index: usize) {
        self.selected_from = None;
        let rows = self.document.rows_of(index);
        let Some(name) = self.document.names().get(index).copied() else {
            return;
        };
        let mut changes = self.document.changes().iter().copied();
        let change = changes.find(|row| rows.contains(row));
        let first_line = || self.document.code_stops(index).first().copied();
        let row = change.or_else(first_line).unwrap_or(name);

        // Its name is on the frame, so the rows start below it, unless a comment on the file is there.
        let has_card = matches!(
            self.document.rows().get(name + 1).map(|row| &row.kind),
            Some(DocRowKind::Card { .. })
        );
        let top = if row == name || has_card {
            name
        } else {
            name + 2
        };
        let len = self.document.rows().len();
        self.rest_on(row);
        self.view.hold(top, 0, len);
        if self.view.is_wheeled() {
            self.rest_on_change(row);
        }
    }

    /// Opens the file at `index`, or closes it, with the cursor on its name when it is in it.
    fn fold(&mut self, index: usize, fold: Fold) {
        let path = self.file(index).path.clone();
        self.folds.insert(path, fold);
        if fold == Fold::Closed && self.current_file() == Some(index) {
            self.selected_from = None;
            self.at = Spot::Name(index);
        }
        self.mark_stale(Stale::Rows);
    }

    fn fold_all(&mut self, fold: Fold) {
        for index in 0..self.files.all().len() {
            self.fold(index, fold);
        }
    }

    /// The file whose lines are being selected.
    fn selected_file(&self) -> Option<usize> {
        match self.selected_from? {
            Spot::Line { file, .. } => Some(file),
            Spot::Name(_) | Spot::Comment(_) => None,
        }
    }

    /// The lines the next comment is about: those selected, or the cursor's; `None` off the lines of
    /// code.
    fn selection(&self) -> Option<(usize, Range<usize>)> {
        let Spot::Line { file, line } = self.at else {
            return None;
        };
        let from = match self.selected_from {
            Some(Spot::Line { file: of, line }) if of == file => line,
            _ => line,
        };

        Some((file, from.min(line)..from.max(line) + 1))
    }

    /// Starts a selection on the cursor's line, or ends the one there is.
    fn toggle_selection(&mut self) {
        self.selected_from = match self.selected_from {
            Some(_) => None,
            None => matches!(self.at, Spot::Line { .. }).then_some(self.at),
        };
    }

    /// Selects from the cursor's line, or on from the selection there is, `count` lines further.
    fn extend_selection(&mut self, action: &Action, count: Option<NonZeroUsize>) {
        if self.selected_from.is_none() {
            self.toggle_selection();
        }
        if self.selected_from.is_some() {
            self.move_in_diff(action, count);
        }
    }

    /// Scrolls either part, leaving its cursor where it is.
    pub(super) fn wheel(&mut self, part: ReviewPart, direction: view::Direction, rows: usize) {
        self.stay();
        match part {
            ReviewPart::Sidebar => {
                let len = self.sidebar.rows.len();
                self.sidebar.view.wheel(direction, rows, len);
            }
            ReviewPart::Diff => {
                let len = self.document.rows().len();
                self.view.wheel(direction, rows, len);
            }
        }
    }
}

impl Review {
    /// Queues the notes to be written, in place of the same review's that still wait.
    fn keep_notes(&mut self) {
        let Some(of) = self.held.clone() else {
            return;
        };
        let notes = self.notes.clone();

        match self.unkept.iter_mut().find(|(it, _)| *it == of) {
            Some((_, waiting)) => *waiting = notes,
            None => self.unkept.push_back((of, notes)),
        }
    }
}

/// Takes in what the review worker answered.
pub(super) fn heard(app: &mut App, news: ReviewNews) -> Flow {
    let review = &mut app.review;
    let is_shown = match news {
        ReviewNews::Read(snapshot) => {
            if let Some(notice) = review.land(snapshot) {
                app.notice = Some(notice);
            }
            true
        }
        ReviewNews::Coloured {
            path,
            digest,
            patch,
        } => review.colour(&path, digest, patch),
        ReviewNews::Failed(error) => {
            review.standing = Standing::Failed(error);
            review.call_off_untyped();
            // With no files, the screen itself says why.
            if review.is_open && review.current_file().is_some() {
                app.notice = Some(Notice::ReviewNotRead);
            }
            true
        }
        ReviewNews::NotKept => {
            app.notice = Some(Notice::ReviewNotKept);
            return Flow::Redraw;
        }
    };

    if is_shown && review.is_open {
        Flow::Redraw
    } else {
        Flow::Continue
    }
}

impl App {
    /// The review, open or not.
    pub fn review(&self) -> &Review {
        &self.review
    }

    pub fn is_reviewing(&self) -> bool {
        self.review.is_open
    }

    /// Fits the review to `room`, once for each frame that shows it.
    pub fn lay_out_review(&mut self, room: ReviewRoom) {
        self.review.lay_out(room);
    }

    /// The folder whose changes to read next, and the review whose notes are here already, handed
    /// over once.
    pub fn take_review_read(&mut self) -> Option<(PathBuf, Option<ReviewOf>)> {
        std::mem::take(&mut self.review.wants_read)
            .then(|| (self.project.clone(), self.review.held.clone()))
    }

    /// The notes to write next, handed over once: those of the review that waits longest.
    pub fn take_review_notes(&mut self) -> Option<(ReviewOf, Notes)> {
        self.review.unkept.pop_front()
    }

    /// Asks for the changes again while they are under review, and says whether it did.
    pub(super) fn reread_review(&mut self) -> bool {
        self.review.wants_read |= self.review.is_open;
        self.review.wants_read
    }

    /// Opens the review where it was left, across the window where there is room for that.
    fn open_review(&mut self) {
        self.close_inspect();
        self.leave_feed();
        self.marks.drop_range();
        let is_of_project = |held: &ReviewOf| held.root == self.project;
        if !self.review.held.as_ref().is_some_and(is_of_project) {
            let unkept = std::mem::take(&mut self.review.unkept);
            let sent = self.review.sent.take();
            *self.review = Review {
                sent,
                unkept,
                ..Review::default()
            };
        }

        self.review.is_open = true;
        self.review.wants_read = true;
        self.review.has_look = self.ask_for_review_look();
    }

    /// Leaves the review, keeping a comment still being typed as a draft, and closes the look it
    /// opened.
    pub(super) fn close_review(&mut self) {
        self.keep_review();
        self.review.is_open = false;
        self.review.arrival = None;
        self.review.selected_from = None;
        if std::mem::take(&mut self.review.has_look) {
            self.close_look();
        }
    }

    /// Keeps a comment still being typed as a draft, for when the companion may end.
    pub fn keep_review(&mut self) {
        self.review.leave_editor();
    }

    /// The absolute path of the review's file at `index`; `None` before git answers.
    fn reviewed_path(&self, index: usize) -> Option<PathBuf> {
        let root: &Path = &self.review.held.as_ref()?.root;
        Some(root.join(&self.review.files.all().get(index)?.path))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::assert_matches;
    use std::hash::{DefaultHasher, Hash, Hasher};
    use std::sync::Arc;

    use agent_filetree::git_diff::Change;
    use agent_filetree::pane_paste::{PasteError, PasteKind, Pasted};
    use agent_filetree::preview::{LineKind, Patch, PatchLine};
    use agent_filetree::review::{Anchor, CommentKind, Snapshot, Stage, Suggestion};
    use agent_filetree::rex::Request;

    use super::*;
    use crate::app::tests::{app, feed};
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs::{self, patch_line};

    /// The lines of a file's `diff`: each starts with its sign, and `@40 fn main` starts a hunk at
    /// line 40.
    fn patch(diff: &str) -> Patch {
        let mut number = 1;
        let lines = diff.lines().map(|line| -> PatchLine {
            let (sign, text) = line.split_at(1);
            let kind = match sign {
                "@" => {
                    let (at, scope) = text.split_once(' ').unwrap_or((text, ""));
                    number = at.parse().unwrap();
                    return patch_line(LineKind::Hunk, number, scope);
                }
                "+" => LineKind::Added,
                "-" => LineKind::Removed,
                _ => LineKind::Context,
            };
            let line = patch_line(kind, number, text);
            number += usize::from(kind != LineKind::Removed);
            line
        });

        Patch {
            lines: lines.collect(),
            ..Patch::default()
        }
    }

    pub(crate) fn file(path: &str, diff: &str) -> ReviewFile {
        let mut digest = DefaultHasher::new();
        diff.hash(&mut digest);
        let count = |sign| diff.lines().filter(|line| line.starts_with(sign)).count();

        ReviewFile {
            path: path.to_owned(),
            change: Change::Modified,
            section: Section::of(path),
            added: count('+'),
            removed: count('-'),
            digest: digest.finish(),
            patch: Arc::new(patch(diff)),
        }
    }

    const A: &str = "@1 \n one\n+two\n three\n@40 fn main\n-gone\n+forty\n end";
    const B: &str = "@7 \n+seven\n eight";

    fn files() -> Vec<ReviewFile> {
        vec![
            file("src/a.rs", A),
            file("src/b.rs", B),
            file("tests/c.rs", "@1 \n+test"),
        ]
    }

    pub(crate) const SPLIT: ReviewRoom = ReviewRoom {
        is_split: true,
        sidebar_height: 30,
        diff_width: 80,
        diff_height: 40,
    };
    const NARROW: ReviewRoom = ReviewRoom {
        is_split: false,
        ..SPLIT
    };

    pub(super) fn snapshot(files: Vec<ReviewFile>, notes: Option<Notes>) -> AppEvent {
        snapshot_of("topic", files, notes)
    }

    fn snapshot_of(branch: &str, files: Vec<ReviewFile>, notes: Option<Notes>) -> AppEvent {
        AppEvent::Review(ReviewNews::Read(Snapshot {
            of: ReviewOf {
                root: test_fs::ROOT.into(),
                branch: Some(branch.into()),
            },
            base: Base {
                commit: "c0ffee".into(),
                name: Some("main".into()),
            },
            files,
            notes,
        }))
    }

    /// Takes in that the branch now changes `files`.
    fn reread(app: &mut App, files: Vec<ReviewFile>) {
        flow_for_event(app, snapshot(files, None), &test_fs::fixture_fs());
        app.lay_out_review(app.review.room);
    }

    pub(crate) fn reviewing(files: Vec<ReviewFile>, room: ReviewRoom) -> App {
        let mut app = app();
        type_in(&mut app, "r");
        app.lay_out_review(room);
        flow_for_event(
            &mut app,
            snapshot(files, Some(Notes::default())),
            &test_fs::fixture_fs(),
        );
        app.lay_out_review(room);

        app
    }

    pub(super) fn type_in(app: &mut App, keys: &str) -> Flow {
        let flow = feed(app, keys, &test_fs::fixture_fs());
        if app.is_reviewing() {
            app.lay_out_review(app.review.room);
        }

        flow
    }

    /// What the diff's cursor is on: a file's path, a line with its sign, or a comment's words.
    pub(super) fn on(app: &App) -> String {
        let review = app.review();
        match review.at {
            Spot::Name(file) => review.file(file).path.clone(),
            Spot::Comment(id) => format!("# {}", review.comment(id).unwrap().remark.body),
            Spot::Line { file, line } => {
                let line = &review.file(file).patch.lines[line];
                let sign = match line.kind {
                    LineKind::Added => '+',
                    LineKind::Removed => '-',
                    _ => ' ',
                };
                format!("{sign}{}", line.text)
            }
        }
    }

    /// Each comment: its file, the numbers of its lines, its words, and whether it is a draft or
    /// outdated.
    pub(super) fn comments(app: &App) -> Vec<String> {
        let comments = app.review().comments().iter();
        comments
            .map(|comment| {
                let place =
                    agent_filetree::review::reference(&comment.path, comment.anchor.as_ref());
                let draft = if comment.stage == Stage::Draft {
                    " draft"
                } else {
                    ""
                };
                let outdated = if comment.anchor.as_ref().is_some_and(|it| it.is_outdated) {
                    " outdated"
                } else {
                    ""
                };
                format!("{place} {}{draft}{outdated}", comment.remark.body)
            })
            .collect()
    }

    #[test]
    fn opens_on_the_first_change_and_leaves_with_the_same_key_or_quit() {
        for leave in ["r", "q", "<C-c>"] {
            let mut app = reviewing(files(), SPLIT);
            assert!(app.is_reviewing());
            assert_eq!(on(&app), "+two");

            assert_eq!(type_in(&mut app, leave), Flow::Redraw, "{leave}");
            assert!(!app.is_reviewing(), "{leave}");
        }
    }

    #[test]
    fn asks_for_the_changes_on_opening_and_after_git_changed() {
        let mut app = app();
        assert!(!app.reread_review());

        type_in(&mut app, "r");
        assert!(app.take_review_read().is_some());
        assert!(app.take_review_read().is_none());

        assert!(app.reread_review());
        assert!(app.take_review_read().is_some());
    }

    #[test]
    fn moves_go_by_line_change_file_and_number_across_the_files() {
        for (keys, expected) in [
            ("j", " three"),
            ("k", " one"),
            ("kk", "src/a.rs"),
            ("2j", "-gone"),
            ("]c", "-gone"),
            ("]c]c", "+seven"),
            ("2]c[c", "-gone"),
            ("}", "-gone"),
            ("w", "+seven"),
            ("ww", "+test"),
            ("www", "+test"),
            ("wwb", "+seven"),
            ("gg", "src/a.rs"),
            ("G", "+test"),
            ("40G", "+forty"),
            ("w8G", " eight"),
            ("Gk", "tests/c.rs"),
        ] {
            let mut app = reviewing(files(), SPLIT);
            type_in(&mut app, keys);
            assert_eq!(on(&app), expected, "{keys}");
        }
    }

    #[test]
    fn a_comment_is_on_the_line_or_on_the_selected_ones() {
        for (keys, expected) in [
            ("chi<C-s>", "src/a.rs:L2 hi"),
            ("vjchi<C-s>", "src/a.rs:L2-L3 hi"),
            ("Vkchi<C-s>", "src/a.rs:L1-L2 hi"),
            ("Jchi<C-s>", "src/a.rs:L2-L3 hi"),
            ("Kchi<C-s>", "src/a.rs:L1-L2 hi"),
            // A selection stays in its file.
            ("vGchi<C-s>", "src/a.rs:L2-L41 hi"),
            ("vv<Esc>chi<C-s>", "src/a.rs:L2 hi"),
            ("Chi<C-s>", "src/a.rs hi"),
            ("ggchi<C-s>", "src/a.rs hi"),
        ] {
            let mut app = reviewing(files(), SPLIT);
            type_in(&mut app, keys);
            assert_eq!(comments(&app), [expected], "{keys}");
            assert_eq!(on(&app), "# hi", "{keys}");
            assert!(!app.review().is_selecting(), "{keys}");
        }
    }

    #[test]
    fn the_box_takes_every_key_until_it_is_saved_or_left() {
        let mut app = reviewing(files(), SPLIT);

        type_in(&mut app, "cq? /<CR>jx");
        assert_eq!(app.review().editor().unwrap().text(), "q? /\njx");

        type_in(&mut app, "<Esc>");
        assert_eq!(comments(&app), ["src/a.rs:L2 q? /\njx draft"]);
    }

    #[test]
    fn a_comment_is_edited_where_it_is_and_goes_when_emptied() {
        for reopen in ["c", "l", "<CR>", "kc"] {
            let mut app = reviewing(files(), SPLIT);
            type_in(&mut app, "chi<C-s>");

            type_in(&mut app, reopen);
            assert_eq!(app.review().editor().unwrap().text(), "hi", "{reopen}");
            type_in(&mut app, "<Esc>");
            assert_eq!(comments(&app), ["src/a.rs:L2 hi"], "{reopen}: unchanged");

            type_in(&mut app, reopen);
            type_in(&mut app, "!<Esc>");
            assert_eq!(comments(&app), ["src/a.rs:L2 hi! draft"], "{reopen}");

            type_in(&mut app, "c<C-u><C-s>");
            assert_eq!(comments(&app), Vec::<String>::new(), "{reopen}: emptied");
            assert_eq!(on(&app), "+two", "{reopen}");
        }

        let mut app = reviewing(files(), SPLIT);
        type_in(&mut app, "c <C-s>");
        assert_eq!(comments(&app), Vec::<String>::new());
    }

    /// Each comment's type and words.
    fn said(app: &App) -> Vec<(CommentKind, &str)> {
        let remarks = app.review().comments().iter().map(|it| &it.remark);
        remarks.map(|it| (it.kind, it.body.as_str())).collect()
    }

    #[test]
    fn tab_picks_the_type_a_comment_has() {
        use CommentKind::{Feedback, Issue, Nit, Question};

        for (keys, expected) in [
            ("", Feedback),
            ("<Tab>", Issue),
            ("<Tab><Tab>", Question),
            ("<Tab><Tab><Tab><Tab>", Feedback),
            ("<S-Tab>", Nit),
        ] {
            let mut app = reviewing(files(), SPLIT);
            type_in(&mut app, &format!("chi{keys}<C-s>"));
            assert_eq!(said(&app), [(expected, "hi")], "{keys}");

            type_in(&mut app, "c<Esc>");
            assert_eq!(comments(&app), ["src/a.rs:L2 hi"], "{keys}: unchanged");
            type_in(&mut app, "c<Tab><Esc>");
            assert_eq!(said(&app), [(expected.next(), "hi")], "{keys}");
            assert_eq!(comments(&app), ["src/a.rs:L2 hi draft"], "{keys}");
        }
    }

    /// Each comment's words and the code it suggests.
    fn suggested(app: &App) -> Vec<(&str, Option<&str>)> {
        let remarks = app.review().comments().iter().map(|it| &it.remark);
        remarks
            .map(|it| {
                let code = it.suggestion.as_ref().and_then(Suggestion::code);
                (it.body.as_str(), code)
            })
            .collect()
    }

    #[test]
    fn a_suggestion_starts_as_the_lines_it_replaces() {
        for (keys, words, code) in [
            ("s!", "", "two!"),
            ("cWhy?<C-g>!", "Why?", "two!"),
            ("Ks!", "", "one!\ntwo"),
            ("s<CR>```", "", "two\n```"),
            ("s<C-u>", "", ""),
            ("s<Home><Tab>", "", "    two"),
        ] {
            let mut app = reviewing(files(), SPLIT);
            type_in(&mut app, &format!("{keys}<C-s>"));
            assert_eq!(suggested(&app), [(words, Some(code))], "{keys}");
        }
    }

    #[test]
    fn a_tab_in_suggested_code_indents_as_the_lines_it_replaces() {
        let mut app = reviewing(vec![file("a.go", "@1 \n+\tx")], SPLIT);
        type_in(&mut app, "s<Home><Tab><C-s>");
        assert_eq!(suggested(&app), [("", Some("\t\tx"))]);
    }

    #[test]
    fn the_caret_goes_between_the_words_and_the_code_but_nothing_joins_them() {
        for (keys, words, code) in [
            ("s!<Up>Why?", "Why?", "two!"),
            ("s!<Home><Left>Why?", "Why?", "two!"),
            ("s!<Up>Why?<Right>a", "Why?", "atwo!"),
            // In the column it left.
            ("cWhy?<C-g>!<Left><Left><Up>_", "Wh_y?", "two!"),
            ("cWhy?<C-g>!<Up><Left><Down>_", "Why?", "two_!"),
            ("cWhy?<C-g>!<Home><BS><C-w><C-u>", "Why?", "two!"),
            ("cWhy?<C-g>!<Up><Del><C-k>", "Why?", "two!"),
        ] {
            let mut app = reviewing(files(), SPLIT);
            type_in(&mut app, &format!("{keys}<C-s>"));
            assert_eq!(suggested(&app), [(words, Some(code))], "{keys}");
        }
    }

    #[test]
    fn backspace_takes_away_a_suggestion_with_no_code() {
        let mut app = reviewing(files(), SPLIT);
        type_in(&mut app, "cWhy<C-g><C-u><BS><BS>?<C-s>");
        assert_eq!(suggested(&app), [("Why?", None)]);
    }

    #[test]
    fn a_suggestion_that_changes_nothing_goes() {
        let mut app = reviewing(files(), SPLIT);
        type_in(&mut app, "s<Esc>");
        assert_eq!(comments(&app), Vec::<String>::new());

        type_in(&mut app, "s<Up>Why?<C-s>");
        assert_eq!(suggested(&app), [("Why?", None)]);
    }

    #[test]
    fn a_blank_line_can_be_suggested_or_suggested_to_go() {
        for (diff, keys, says) in [
            ("+", "s<BS><C-s>", Some("Delete these lines.")),
            ("+", "sx<BS><BS><Esc>c<C-s>", Some("Delete these lines.")),
            ("+", "s<BS>x<C-s>", Some("```suggestion\nx\n```")),
            ("+", "s<C-s>", None),
            ("+", "s<BS><BS><C-s>", None),
            ("+two", "s<C-u><C-s>", Some("```suggestion\n\n```")),
            ("+two", "s<C-u><BS><C-s>", Some("Delete these lines.")),
        ] {
            let mut app = reviewing(vec![file("a.rs", &format!("@1 \n{diff}"))], SPLIT);
            type_in(&mut app, &format!("{keys}Y"));

            let text = app.take_clipboard();
            let text = text.map(|text| String::from_utf8(text).unwrap());
            let said = text
                .as_deref()
                .and_then(|text| text.split_once("Feedback:"));
            assert_eq!(said.map(|(_, said)| said.trim()), says, "{diff} {keys}");
        }
    }

    #[test]
    fn the_caret_shows_while_the_box_suggests_no_lines() {
        let mut app = reviewing(files(), SPLIT);
        type_in(&mut app, "s<C-u><BS>");

        let (row, column) = app.review().caret().unwrap();

        assert_matches!(
            app.review().rows()[row].kind,
            DocRowKind::Card {
                part: CardPart::Suggests,
                ..
            }
        );
        assert_eq!(column, 0);
    }

    #[test]
    fn a_suggestion_is_edited_where_it_is() {
        let mut app = reviewing(files(), SPLIT);
        type_in(&mut app, "s!<C-s>");

        type_in(&mut app, "cWhy?<C-s>");
        assert_eq!(suggested(&app), [("Why?", Some("two!"))]);
        type_in(&mut app, "s?<Esc>");
        assert_eq!(suggested(&app), [("Why?", Some("two!?"))]);
        assert_eq!(comments(&app), ["src/a.rs:L2 Why? draft"]);
    }

    #[test]
    fn there_is_nothing_to_suggest_for_a_file_or_lines_that_are_gone_or_left_out() {
        for keys in ["ggs", "vGs", "}s"] {
            let mut app = reviewing(files(), SPLIT);
            type_in(&mut app, keys);
            assert_eq!(app.notice(), Some(Notice::NothingToReplace), "{keys}");
            assert!(app.review().editor().is_none(), "{keys}");
        }

        let mut app = reviewing(files(), SPLIT);
        type_in(&mut app, "ggchi<C-g><C-s>");
        assert_eq!(comments(&app), ["src/a.rs hi"]);
    }

    #[test]
    fn a_deleted_comment_comes_back() {
        let mut app = reviewing(files(), SPLIT);
        type_in(&mut app, "chi<C-s>d");
        assert_eq!(comments(&app), Vec::<String>::new());
        assert_eq!(on(&app), "+two");

        type_in(&mut app, "Gu");
        assert_eq!(comments(&app), ["src/a.rs:L2 hi"]);
        assert_eq!(on(&app), "# hi");
        assert_eq!(app.notice(), Some(Notice::Restored(1)));

        type_in(&mut app, "u");
        assert_eq!(app.notice(), Some(Notice::NothingToRestore));
    }

    #[test]
    fn steps_through_the_comments_and_around() {
        let mut app = reviewing(files(), SPLIT);
        type_in(&mut app, "ca<C-s>wcb<C-s>wcd<C-s>gg");

        for (keys, expected) in [
            ("]r", "# a"),
            ("]r", "# b"),
            ("2]r", "# a"),
            ("[r", "# d"),
            ("[r", "# b"),
            ("k[r", "# a"),
        ] {
            type_in(&mut app, keys);
            assert_eq!(on(&app), expected, "{keys}");
        }
    }

    #[test]
    fn a_viewed_file_closes_and_the_next_unviewed_one_shows() {
        let mut app = reviewing(files(), SPLIT);

        type_in(&mut app, "x");
        assert_eq!(on(&app), "+seven");
        assert!(app.review().is_viewed(0));
        assert!(!app.review().is_file_open(0));

        type_in(&mut app, "xx");
        assert_eq!(app.review().viewed_count(), 3);
        assert_eq!(on(&app), "tests/c.rs");

        type_in(&mut app, "x");
        assert_eq!(app.review().viewed_count(), 2);
        assert_eq!(on(&app), "+test");

        let mut changed = files();
        changed[0] = file("src/a.rs", "@1 \n+other");
        reread(&mut app, changed);
        assert!(!app.review().is_viewed(0));
        assert!(app.review().is_changed_since_viewed(0));
        assert!(app.review().is_file_open(0));
    }

    #[test]
    fn folds_close_files_and_what_tools_wrote_starts_closed() {
        let mut with_lock = files();
        with_lock.push(file("Cargo.lock", "@1 \n+lock"));
        let mut app = reviewing(with_lock, SPLIT);
        assert!(!app.review().is_file_open(3));

        type_in(&mut app, "za");
        assert_eq!(on(&app), "src/a.rs");
        assert!(!app.review().is_file_open(0));

        type_in(&mut app, "l");
        assert!(app.review().is_file_open(0));

        type_in(&mut app, "zM");
        assert!((0..4).all(|file| !app.review().is_file_open(file)));
        type_in(&mut app, "zR");
        assert!((0..4).all(|file| app.review().is_file_open(file)));
    }

    #[test]
    fn a_search_goes_to_lines_names_and_comments() {
        let mut app = reviewing(files(), SPLIT);
        type_in(&mut app, "wceight times<C-s>gg");

        type_in(&mut app, "/eight");
        assert_eq!(on(&app), "# eight times");
        assert_eq!(app.review().match_count(), Some((1, 2)));
        type_in(&mut app, "<CR>n");
        assert_eq!(on(&app), " eight");
        type_in(&mut app, "n");
        assert_eq!(on(&app), "# eight times");
        type_in(&mut app, "N");
        assert_eq!(on(&app), " eight");

        type_in(&mut app, "/c.rs<CR>");
        assert_eq!(on(&app), "tests/c.rs");
        type_in(&mut app, "<Esc>");
        assert_eq!(app.review().match_count(), None);
        assert!(app.is_reviewing());
    }

    #[test]
    fn a_search_reads_the_code_a_comment_suggests() {
        let mut app = reviewing(files(), SPLIT);
        type_in(&mut app, "s_guarded<C-s>gg/guarded<CR>");

        assert_eq!(app.review().match_count(), Some((1, 1)));
    }

    #[test]
    fn giving_up_a_search_goes_back_to_where_it_started() {
        let mut app = reviewing(files(), SPLIT);
        type_in(&mut app, "j/seven");
        assert_eq!(on(&app), "+seven");

        type_in(&mut app, "<Esc>");
        assert_eq!(on(&app), " three");
        assert_eq!(app.review().match_count(), None);
    }

    #[test]
    fn the_sidebar_takes_the_diff_along() {
        let mut app = reviewing(files(), SPLIT);
        assert_eq!(app.review().part(), ReviewPart::Diff);

        type_in(&mut app, "h");
        assert_eq!(app.review().part(), ReviewPart::Sidebar);
        type_in(&mut app, "j");
        assert_eq!(on(&app), "+seven");
        // Past the next heading.
        type_in(&mut app, "jj");
        assert_eq!(on(&app), "+test");

        type_in(&mut app, "l");
        assert_eq!(app.review().part(), ReviewPart::Diff);
        assert_eq!(on(&app), "+test");
    }

    #[test]
    fn going_back_in_the_sidebar_closes_the_section() {
        let mut app = reviewing(files(), SPLIT);
        let rows = |app: &App| app.review().sidebar_rows().len();
        let all = rows(&app);

        type_in(&mut app, "hh");
        assert_eq!(rows(&app), all);
        type_in(&mut app, "h");
        assert_eq!(rows(&app), all - 2);
        assert!(app.is_reviewing());
        type_in(&mut app, "l");
        assert_eq!(rows(&app), all);
    }

    #[test]
    fn a_narrow_pane_starts_with_the_list() {
        let mut app = reviewing(files(), NARROW);
        assert_eq!(app.review().part(), ReviewPart::Sidebar);

        type_in(&mut app, "j<CR>");
        assert_eq!(app.review().part(), ReviewPart::Diff);
        assert_eq!(on(&app), "+seven");
        type_in(&mut app, "h");
        assert_eq!(app.review().part(), ReviewPart::Sidebar);

        type_in(&mut app, "]c");
        assert_eq!(app.review().part(), ReviewPart::Diff);
    }

    fn pasted(outcome: Result<(), PasteError>) -> AppEvent {
        AppEvent::Pasted(Pasted {
            kind: PasteKind::Review,
            outcome,
        })
    }

    #[test]
    fn submitting_hands_over_the_saved_comments_and_keeps_the_drafts() {
        let fs = test_fs::fixture_fs();
        let mut app = reviewing(files(), SPLIT);
        type_in(&mut app, "cfix it<C-s>wclater<Esc>S");

        let paste = app.take_paste().unwrap();
        assert_eq!(paste.kind, PasteKind::Review);
        assert!(paste.text.contains("src/a.rs:L2`\nFeedback: fix it"));
        assert!(!paste.text.contains("later"));
        assert_eq!(comments(&app).len(), 2, "until the paste arrives");

        flow_for_event(&mut app, pasted(Ok(())), &fs);
        assert_eq!(comments(&app), ["src/b.rs:L7 later draft"]);
        assert_eq!(app.notice(), Some(Notice::Submitted(1)));
        assert!(!app.is_reviewing());
        assert_eq!(app.rex_requests.last(), Some(&Request::GoToAgent));
    }

    #[test]
    fn a_submitted_comment_leaves_the_cursor_on_its_line() {
        let mut app = reviewing(files(), SPLIT);
        type_in(&mut app, "jcfix it<C-s>S");
        assert_matches!(app.review().at, Spot::Comment(_));

        flow_for_event(&mut app, pasted(Ok(())), &test_fs::fixture_fs());

        assert_matches!(app.review().at, Spot::Line { file: 0, .. });
    }

    #[test]
    fn a_submission_that_does_not_arrive_keeps_the_comments() {
        let mut app = reviewing(files(), SPLIT);
        type_in(&mut app, "cfix it<C-s>S");

        flow_for_event(
            &mut app,
            pasted(Err(PasteError::NotSent)),
            &test_fs::fixture_fs(),
        );

        assert_eq!(comments(&app), ["src/a.rs:L2 fix it"]);
        assert_eq!(
            app.notice(),
            Some(Notice::NotSubmitted(PasteError::NotSent))
        );
        assert!(app.is_reviewing());
    }

    #[test]
    fn nothing_saved_is_nothing_to_submit() {
        for (keys, has_drafts) in [("S", false), ("cx<Esc>S", true), ("Y", false)] {
            let mut app = reviewing(files(), SPLIT);
            type_in(&mut app, keys);
            assert_eq!(app.notice(), Some(Notice::NothingToSubmit { has_drafts }));
            assert!(app.take_paste().is_none());
            assert!(app.take_clipboard().is_none());
        }
    }

    #[test]
    fn copies_a_place_and_the_saved_comments() {
        let mut app = reviewing(files(), SPLIT);

        type_in(&mut app, "vjy");
        assert_eq!(app.take_clipboard().unwrap(), b"src/a.rs:L2-L3");

        type_in(&mut app, "<Esc>cfix it<C-s>Y");
        let text = String::from_utf8(app.take_clipboard().unwrap()).unwrap();
        assert!(text.ends_with("Feedback: fix it"), "{text}");
        assert_eq!(comments(&app).len(), 1);
    }

    #[test]
    fn comments_and_the_cursor_follow_their_lines() {
        let mut app = reviewing(files(), SPLIT);
        type_in(&mut app, "chi<C-s>j");
        assert_eq!(on(&app), " three");

        let mut moved = files();
        let earlier = file("src/_.rs", "@1 \n+new");
        moved[0] = file("src/a.rs", "@1 \n+zero\n one\n+two\n three");
        moved.insert(0, earlier);
        reread(&mut app, moved);

        assert_eq!(comments(&app), ["src/a.rs:L3 hi"]);
        assert_eq!(on(&app), " three");
    }

    #[test]
    fn a_comment_stays_when_its_lines_or_its_file_are_gone() {
        let mut app = reviewing(files(), SPLIT);
        type_in(&mut app, "chi<C-s>");

        let mut changed = files();
        changed[0] = file("src/a.rs", "@1 \n one\n+other");
        reread(&mut app, changed.clone());
        assert_eq!(comments(&app), ["src/a.rs:L2 hi outdated"]);

        changed.remove(0);
        reread(&mut app, changed);
        assert_eq!(comments(&app), ["src/a.rs:L2 hi outdated"]);
        assert_eq!(app.review().files().len(), 2);
        assert_eq!(on(&app), "# hi");
    }

    #[test]
    fn typing_goes_on_while_the_files_change() {
        let mut app = reviewing(files(), SPLIT);
        type_in(&mut app, "ch");

        let mut moved = files();
        moved[0] = file("src/a.rs", "@1 \n+zero\n one\n+two\n three");
        reread(&mut app, moved);
        type_in(&mut app, "i<C-s>");

        assert_eq!(comments(&app), ["src/a.rs:L3 hi"]);
    }

    #[test]
    fn leaving_keeps_the_place_and_what_is_being_typed() {
        let mut app = reviewing(files(), SPLIT);
        type_in(&mut app, "wjq");
        type_in(&mut app, "r");
        assert_eq!(on(&app), " eight");
        reread(&mut app, files());
        assert_eq!(on(&app), " eight");

        type_in(&mut app, "chalf");
        app.keep_review();
        let (_, notes) = app.take_review_notes().unwrap();
        assert_eq!(notes.comments[0].remark.body, "half");
        assert_eq!(notes.comments[0].stage, Stage::Draft);
    }

    #[test]
    fn another_branchs_notes_take_the_place_of_these() {
        let mut app = reviewing(files(), SPLIT);
        type_in(&mut app, "chi<C-s>");

        flow_for_event(
            &mut app,
            snapshot_of("other", files(), Some(Notes::default())),
            &test_fs::fixture_fs(),
        );

        assert_eq!(comments(&app), Vec::<String>::new());
    }

    #[test]
    fn a_comment_outlives_a_read_asked_for_before_the_notes_landed() {
        let mut app = reviewing(files(), SPLIT);
        type_in(&mut app, "chi<C-s>wchalf");

        flow_for_event(
            &mut app,
            snapshot(files(), Some(Notes::default())),
            &test_fs::fixture_fs(),
        );

        assert_eq!(app.review().editor().unwrap().text(), "half");
        assert_eq!(comments(&app), ["src/a.rs:L2 hi"]);
    }

    #[test]
    fn another_branch_without_its_notes_is_read_again() {
        let mut app = reviewing(files(), SPLIT);
        type_in(&mut app, "chi<C-s>");
        app.take_review_read();

        flow_for_event(
            &mut app,
            snapshot_of("other", files(), None),
            &test_fs::fixture_fs(),
        );

        let (_, held) = app.take_review_read().unwrap();
        assert_eq!(held.unwrap().branch.as_deref(), Some("topic"));
        assert_eq!(comments(&app), ["src/a.rs:L2 hi"]);
    }

    /// Notes with a comment on the line `text`, which `files` has as its second line.
    fn notes_on_the_second_line() -> Notes {
        let mut notes = Notes::default();
        let anchor = Anchor::new(&patch(A), 2..3);
        let remark = Remark {
            body: "theirs".into(),
            ..Remark::default()
        };
        notes.add("src/a.rs".into(), anchor, remark, Stage::Saved);

        notes
    }

    #[test]
    fn a_draft_is_kept_when_another_branch_with_moved_comments_lands() {
        let mut app = reviewing(files(), SPLIT);
        type_in(&mut app, "chalf");

        let mut moved = files();
        moved[0] = file("src/a.rs", "@1 \n+zero\n one\n+two\n three");
        flow_for_event(
            &mut app,
            snapshot_of("other", moved, Some(notes_on_the_second_line())),
            &test_fs::fixture_fs(),
        );

        let kept: Vec<_> = std::iter::from_fn(|| app.take_review_notes())
            .map(|(of, notes)| (of.branch.unwrap(), notes.comments[0].remark.body.clone()))
            .collect();
        let expected = [("topic", "half"), ("other", "theirs")];
        assert_eq!(kept, expected.map(|(of, body)| (of.into(), body.into())));
    }

    #[test]
    fn the_box_opens_the_file_its_comment_is_in() {
        let mut app = reviewing(files(), SPLIT);
        type_in(&mut app, "chi<C-s>hggjzc");
        assert!(!app.review().is_file_open(0));
        assert!(app.review().editor().is_none());

        type_in(&mut app, "c");

        assert!(app.review().is_file_open(0));
        assert!(app.review().caret().is_some());
    }

    fn fail(app: &mut App) {
        let failed = AppEvent::Review(ReviewNews::Failed(ReviewError::Unread));
        flow_for_event(app, failed, &test_fs::fixture_fs());
    }

    #[test]
    fn a_failed_read_says_so_over_the_files_and_the_next_keeps_the_place() {
        let mut app = reviewing(files(), SPLIT);
        type_in(&mut app, "wj");

        fail(&mut app);
        assert_eq!(app.notice(), Some(Notice::ReviewNotRead));

        let mut changed = files();
        changed[0] = file("src/a.rs", "@1 \n+other");
        reread(&mut app, changed);
        assert_eq!(on(&app), " eight");
    }

    #[test]
    fn a_first_read_that_fails_leaves_the_words_to_the_screen() {
        let mut app = app();
        type_in(&mut app, "r");

        fail(&mut app);

        assert_eq!(app.notice(), None);
        assert_eq!(
            app.review().standing(),
            Standing::Failed(ReviewError::Unread)
        );
    }

    #[test]
    fn a_submission_leaves_another_branchs_comments_alone() {
        let mut app = reviewing(files(), SPLIT);
        type_in(&mut app, "cfix it<C-s>S");

        let fs = test_fs::fixture_fs();
        let theirs = Some(notes_on_the_second_line());
        flow_for_event(&mut app, snapshot_of("other", files(), theirs), &fs);
        flow_for_event(&mut app, pasted(Ok(())), &fs);

        assert_eq!(comments(&app), ["src/a.rs:L2 theirs"]);
    }

    #[test]
    fn what_is_typed_over_a_comment_being_submitted_stays() {
        for (typed, expected) in [
            (" now", &["src/a.rs:L2 fix it now draft"][..]),
            // As it was sent.
            ("!<BS>", &[]),
        ] {
            let mut app = reviewing(files(), SPLIT);
            type_in(&mut app, "cfix it<C-s>Sc");
            type_in(&mut app, typed);

            flow_for_event(&mut app, pasted(Ok(())), &test_fs::fixture_fs());

            assert_eq!(comments(&app), expected, "{typed:?}");
        }
    }

    #[test]
    fn a_review_with_nothing_changed_takes_every_key() {
        let fs = test_fs::fixture_fs();
        for action in crate::app::actions() {
            let mut app = reviewing(Vec::new(), SPLIT);
            let fired = agent_filetree::keymap::Fired {
                action,
                count: None,
            };
            crate::app::dispatch(&mut app, &fired, &fs);
            app.lay_out_review(SPLIT);
        }
    }

    #[test]
    fn the_help_sheet_lists_the_reviews_keys_and_runs_them() {
        let mut app = reviewing(files(), SPLIT);

        type_in(&mut app, "?");
        assert!(app.is_help_open());
        type_in(&mut app, "c");
        assert!(!app.is_help_open());
        assert!(app.review().editor().is_some());

        type_in(&mut app, "<Esc>?/whole file<CR>");
        assert_eq!(app.review().editor().unwrap().anchor(), None);
    }
}
