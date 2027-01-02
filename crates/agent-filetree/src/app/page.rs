//! What a page shows, row by row: a file's lines or its diff, wrapped to the page's width, or a
//! call's fields with its diff under them; and the view over those rows.

use std::num::NonZeroUsize;
use std::ops::Range;

use agent_filetree::preview::{Content, LineKind, PatchLine};
use ratatui::text::{Line, Span};

use super::glide::Coast;
use super::indent::{Depths, Unit};
use super::step::Direction;
use super::view::{self, View};
use super::wrap::wrap;

/// The narrowest page with columns to spare for line numbers and the file's own indents.
const WIDE: u16 = 60;
/// The fewest columns the line numbers take, so short files keep a steady gutter.
const MIN_NUMBER_WIDTH: usize = 3;
/// A change's sign and the blank after it, which every line of a narrow page leaves room for.
const SIGN_WIDTH: u16 = 2;
/// How far a wrapped line's later rows hang past its first.
const HANG: usize = 2;
/// How many rows above a change show, when there are as many.
const LEAD: usize = 3;

/// What a page draws of its content.
#[derive(Debug, Clone, Copy)]
pub enum Body<'a> {
    /// A file's lines.
    Text(&'a [Line<'static>]),
    /// A diff.
    Patch(&'a [PatchLine]),
    /// Nothing in rows: a picture, or a call that names no file.
    Empty,
    /// Nothing but a line that says why.
    Notice,
    /// Nothing yet.
    Loading,
}

impl<'a> Body<'a> {
    /// What a page draws of `content`; `None` stands for one still loading.
    pub fn of(content: Option<&'a Content>) -> Self {
        match content {
            Some(Content::Text { lines, .. }) if !lines.is_empty() => Self::Text(lines),
            Some(Content::Diff { patch, .. }) if patch.is_of_empty_file() => Self::Notice,
            Some(Content::Diff { patch, .. }) if !patch.lines.is_empty() => {
                Self::Patch(&patch.lines)
            }
            Some(Content::Picture(_)) => Self::Empty,
            Some(_) => Self::Notice,
            None => Self::Loading,
        }
    }

    /// The columns its line numbers take on a page `width` columns wide, or would where a line says
    /// why it has none; 0 under [`WIDE`], where the footer says the number of the cursor's line
    /// alone, and in the diff of a file that is gone.
    fn number_width(self, width: u16) -> usize {
        if width < WIDE {
            return 0;
        }

        let largest = match self {
            Self::Text(lines) => lines.len(),
            Self::Patch(lines) => {
                let has_number =
                    |line: &&PatchLine| matches!(line.kind, LineKind::Added | LineKind::Context);
                let numbers = lines
                    .iter()
                    .filter(has_number)
                    .filter_map(|line| line.number);
                match numbers.max() {
                    Some(largest) => largest.get(),
                    None => return 0,
                }
            }
            Self::Notice | Self::Loading => 0,
            Self::Empty => return 0,
        };

        largest.to_string().len().max(MIN_NUMBER_WIDTH)
    }

    /// What comes before its code on a page `width` columns wide. Looks at every line of a diff.
    fn gutter(self, width: u16) -> Gutter {
        let numbers = self.number_width(width);
        let past_numbers = match numbers {
            0 => 0,
            columns => u16::try_from(columns + 1).unwrap_or(u16::MAX),
        };
        let code_x = match self {
            Self::Text(_) if numbers > 0 => past_numbers,
            Self::Text(_) | Self::Patch(_) | Self::Notice | Self::Loading => {
                past_numbers.saturating_add(SIGN_WIDTH)
            }
            Self::Empty => 0,
        };

        Gutter { numbers, code_x }
    }

    /// The column its code starts at on a page `width` columns wide, past the numbers and signs.
    /// Looks at every line of a diff, so a frame takes a laid out page's from its [`Gutter`].
    pub fn code_x(self, width: u16) -> u16 {
        self.gutter(width).code_x
    }
}

/// What comes before the code of `patches`, one after another on a page `width` columns wide. Looks
/// at every line of each.
pub(super) fn shared_gutter<'a>(
    patches: impl IntoIterator<Item = &'a [PatchLine]>,
    width: u16,
) -> Gutter {
    let gutters = patches
        .into_iter()
        .map(|lines| Body::Patch(lines).gutter(width));

    gutters.fold(Body::Loading.gutter(width), |widest, gutter| {
        if gutter.numbers > widest.numbers {
            gutter
        } else {
            widest
        }
    })
}

/// The rows of the diff of one file after `gutter`, on a page `width` columns wide, and which of
/// them start a change.
pub(super) fn patch_rows(
    lines: &[PatchLine],
    gutter: Gutter,
    width: u16,
) -> (Vec<PageRow>, Vec<usize>) {
    let mut rows = Rows::default();
    rows.push_patch(lines, Headers::Hidden, Setting::of(gutter, width));

    (rows.rows, rows.changes)
}

/// The columns before a page's code.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Gutter {
    /// How many the line numbers take, 0 where there are none.
    pub numbers: usize,
    /// The column the code starts at, past the numbers and signs.
    pub code_x: u16,
}

/// One row of a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageRow {
    Blank,
    /// The row at this index of a call's fields.
    Field(usize),
    /// Says that the lines under it are the file's diff now, whatever the call did.
    DiffNow,
    /// Why there is no body.
    Notice,
    /// Says when the agent committed the file, above its lines or its diff.
    Committed,
    Line(Part),
    /// The next changed file, which a click goes to.
    Next,
}

/// The part of a body's line that one row shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// The line's index in the body.
    pub line: usize,
    /// What the line is: a file's are all context.
    pub kind: LineKind,
    /// The bytes of its text.
    pub text: Range<usize>,
    /// The blank columns before the text.
    pub indent: u16,
    /// Whether the row is the line's first.
    pub is_first: bool,
    /// The line's number in the file.
    pub number: Option<NonZeroUsize>,
}

/// What a page's rows depend on besides its content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Shape {
    pub(super) width: u16,
    /// How many rows a call's fields take above the body.
    pub(super) fields: usize,
    /// Whether the agent's changes to the file are committed.
    pub(super) is_committed: bool,
    /// Whether the last row offers the next changed file.
    pub(super) has_next: bool,
}

/// How a page sets its lines of code.
struct Setting {
    /// The columns the code has.
    width: usize,
    /// Whether the page has no columns to spare for the file's own indents.
    is_narrow: bool,
    /// Whether each line has its number beside it.
    is_numbered: bool,
    depths: Depths,
}

impl Setting {
    /// For code after `gutter` on a page `width` columns wide, each line at its own indent.
    fn of(gutter: Gutter, width: u16) -> Self {
        Self {
            width: usize::from(width.saturating_sub(gutter.code_x)),
            is_narrow: width < WIDE,
            is_numbered: gutter.numbers > 0,
            depths: Depths::of_file(Unit::KEPT),
        }
    }
}

/// A line of a body.
#[derive(Clone, Copy)]
struct Source<'a> {
    /// Its index in the body.
    index: usize,
    kind: LineKind,
    /// Its number in the file.
    number: Option<NonZeroUsize>,
    text: &'a Line<'a>,
}

/// Whether a diff names its files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Headers {
    Shown,
    /// Something else names the one file, so a hunk at its start has no header either.
    Hidden,
}

/// A page's rows, and which of them start a change.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Rows {
    rows: Vec<PageRow>,
    changes: Vec<usize>,
}

impl Rows {
    // ponytail: lays out all of the body at once, 35 ms for 1 MiB; lay out only what shows if
    // longer ones turn up.
    fn new(body: Body<'_>, shape: Shape) -> Self {
        let gutter = body.gutter(shape.width);
        let mut rows = Self {
            rows: (0..shape.fields).map(PageRow::Field).collect(),
            changes: Vec::new(),
        };
        if shape.fields > 0 && !matches!(body, Body::Empty) {
            rows.rows.push(PageRow::Blank);
        }
        if shape.fields > 0 && matches!(body, Body::Patch(_)) {
            rows.rows.push(PageRow::DiffNow);
        }
        if shape.is_committed && matches!(body, Body::Text(_) | Body::Patch(_)) {
            rows.rows.extend([PageRow::Committed, PageRow::Blank]);
        }

        match body {
            Body::Text(lines) => rows.push_file(lines, Setting::of(gutter, shape.width)),
            Body::Patch(lines) => {
                let files = lines.iter().filter(|line| line.kind == LineKind::File);
                let headers = if files.count() == 1 {
                    Headers::Hidden
                } else {
                    Headers::Shown
                };
                rows.push_patch(lines, headers, Setting::of(gutter, shape.width));
            }
            Body::Notice => rows.rows.push(PageRow::Notice),
            Body::Empty | Body::Loading => {}
        }

        if shape.has_next && !matches!(body, Body::Empty | Body::Loading) {
            rows.rows.extend([PageRow::Blank, PageRow::Next]);
        }

        rows
    }

    fn push_file(&mut self, lines: &[Line<'_>], mut setting: Setting) {
        if setting.is_narrow {
            setting.depths = Depths::of_file(Unit::of_file(lines));
        }

        for (index, text) in lines.iter().enumerate() {
            let line = Source {
                index,
                kind: LineKind::Context,
                number: NonZeroUsize::new(index + 1),
                text,
            };
            self.push_code(line, &mut setting);
        }
    }

    /// Pushes the lines of a diff, with a blank row above each hunk and file but the first. A hunk
    /// that could say only the number beside its first line has no header.
    fn push_patch(&mut self, lines: &[PatchLine], headers: Headers, mut setting: Setting) {
        let hides_headers = headers == Headers::Hidden;
        let start = self.rows.len();
        let mut waits_for_change = false;
        // A diff that names its file sets the unit at the name.
        let mut unit = if setting.is_narrow {
            Unit::of_diff(lines)
        } else {
            Unit::KEPT
        };

        for (index, line) in lines.iter().enumerate() {
            if setting.is_narrow && line.kind == LineKind::File {
                unit = Unit::of_diff(run(lines, index, |kind| kind == LineKind::File));
            }
            if setting.is_narrow && line.kind == LineKind::Hunk {
                let hunk = run(lines, index, |kind| {
                    matches!(kind, LineKind::File | LineKind::Hunk)
                });
                setting.depths = Depths::of_hunk(unit, hunk);
            }

            let source = Source {
                index,
                kind: line.kind,
                number: line.number,
                text: &line.text,
            };
            match line.kind {
                LineKind::File if hides_headers => {}
                LineKind::Hunk
                    if hides_headers && self.rows.len() == start && is_at_start(line) =>
                {
                    waits_for_change = true;
                }
                LineKind::File | LineKind::Hunk => {
                    let follows_header = index > 0 && lines[index - 1].kind == LineKind::File;
                    if self.rows.len() > start && !follows_header {
                        self.rows.push(PageRow::Blank);
                    }
                    waits_for_change = line.kind == LineKind::Hunk;
                    let says_nothing = line.kind == LineKind::Hunk
                        && setting.is_numbered
                        && line.text.spans.is_empty();
                    if !says_nothing {
                        self.push_whole(source);
                    }
                }
                LineKind::Note => self.push_whole(source),
                LineKind::Context | LineKind::Added | LineKind::Removed => {
                    if line.kind.is_change() && std::mem::take(&mut waits_for_change) {
                        self.changes.push(self.rows.len());
                    }
                    self.push_code(source, &mut setting);
                }
            }
        }
    }

    fn push_whole(&mut self, line: Source<'_>) {
        let spans = line.text.spans.iter();
        self.rows.push(PageRow::Line(Part {
            line: line.index,
            kind: line.kind,
            text: 0..spans.map(|span| span.content.len()).sum(),
            indent: 0,
            is_first: true,
            number: line.number,
        }));
    }

    /// Pushes the rows of a line of code. One that has to wrap keeps half the page's columns for its
    /// code, however deep it is.
    fn push_code(&mut self, line: Source<'_>, setting: &mut Setting) {
        let spans = line.text.spans.iter();
        let text: String = spans.map(|span| &*span.content).collect();
        let code = text.trim_start_matches(' ');
        let start = text.len() - code.len();
        let width = setting.width;

        let mut indent = match code {
            "" => 0,
            _ => setting.depths.draw(start),
        };
        if indent + Span::raw(code).width() > width {
            indent = indent.min(width / 2);
        }
        let hang = (indent + HANG).min(width / 2);

        let rows = wrap(code, width - indent, width - hang);
        for (index, row) in rows.into_iter().enumerate() {
            let is_first = index == 0;
            let indent = if is_first { indent } else { hang };
            self.rows.push(PageRow::Line(Part {
                line: line.index,
                kind: line.kind,
                text: start + row.start..start + row.end,
                indent: u16::try_from(indent).unwrap_or(u16::MAX),
                is_first,
                number: line.number,
            }));
        }
    }

    /// The rows of the line that `row` shows a part of, or `row` alone when it shows none.
    fn line_around(&self, row: usize) -> Range<usize> {
        let line_at = |row: &PageRow| match row {
            PageRow::Line(part) => Some(part.line),
            _ => None,
        };
        let Some(line) = self.rows.get(row).and_then(line_at) else {
            return row..row + 1;
        };

        let is_same = |row: &&PageRow| line_at(row) == Some(line);
        let above = self.rows[..row].iter().rev().take_while(is_same).count();
        let from_row = self.rows[row..].iter().take_while(is_same).count();
        row - above..row + from_row
    }

    /// The number of the line at `row`, or of the nearest one above it that has one.
    fn number_at(&self, row: usize) -> Option<NonZeroUsize> {
        let above = self.rows.iter().take(row + 1).rev();

        above
            .map(|row| match row {
                PageRow::Line(part) => part.number,
                _ => None,
            })
            .find(Option::is_some)?
    }

    /// The first row of the line numbered `number`, or of the first one past it.
    fn row_numbered(&self, number: NonZeroUsize) -> Option<usize> {
        self.rows.iter().position(|row| match row {
            PageRow::Line(part) => part.number.is_some_and(|it| it >= number),
            _ => false,
        })
    }

    /// The first row of line `number` of the file that `row` is in, or of the nearest of its lines
    /// that shows; above every file, that of the first. A deleted line stands only for a file with no
    /// other, because it has the number of the line that took its place.
    fn row_nearest(&self, number: NonZeroUsize, row: usize) -> Option<usize> {
        let rows = self.rows.iter();
        let above = rows.clone().take(row + 1).rposition(is_file_name);
        let name = above.or_else(|| rows.clone().position(is_file_name));
        let start = name.map_or(0, |name| name + 1);
        let file = rows.enumerate().skip(start);

        file.take_while(|(_, row)| !is_file_name(row))
            .filter_map(|(index, row)| match row {
                PageRow::Line(part) if part.kind != LineKind::Hunk => {
                    let distance = part.number?.get().abs_diff(number.get());
                    Some((index, (part.kind == LineKind::Removed, distance)))
                }
                _ => None,
            })
            .min_by_key(|&(_, rank)| rank)
            .map(|(index, _)| index)
    }
}

/// Whether `row` names the file whose lines follow.
fn is_file_name(row: &PageRow) -> bool {
    matches!(row, PageRow::Line(part) if part.kind == LineKind::File)
}

/// Whether a hunk's header says nothing but that it starts the file.
fn is_at_start(header: &PatchLine) -> bool {
    header.number == Some(NonZeroUsize::MIN) && header.text.spans.is_empty()
}

/// The lines after the one at `index`, up to the next of a kind that `ends` them.
fn run(lines: &[PatchLine], index: usize, ends: fn(LineKind) -> bool) -> &[PatchLine] {
    let after = &lines[index + 1..];
    let len = after.iter().position(|line| ends(line.kind));

    &after[..len.unwrap_or(after.len())]
}

/// Where a page opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Landing {
    /// The change at this index, or the top of a page without any.
    Change(usize),
    LastChange,
    Line(NonZeroUsize),
}

/// A page's rows, and the view over them.
#[derive(Debug, Clone)]
pub(super) struct Page {
    pub(super) view: View,
    /// The wheel's way to where `view` rests.
    pub(super) coast: Coast,
    rows: Rows,
    /// What comes before the code in `rows`, kept because working it out reads a whole diff.
    gutter: Gutter,
    /// What `rows` were laid out for; `None` once the content changed.
    laid_for: Option<Shape>,
    /// Where the cursor goes once the content is laid out; `None` keeps it on its line.
    landing: Option<Landing>,
}

impl Page {
    pub(super) fn new() -> Self {
        Self {
            view: View::new(),
            coast: Coast::default(),
            rows: Rows::default(),
            gutter: Gutter::default(),
            laid_for: None,
            landing: None,
        }
    }

    pub(super) fn rows(&self) -> &[PageRow] {
        &self.rows.rows
    }

    pub(super) fn gutter(&self) -> Gutter {
        self.gutter
    }

    /// The view and its row count, for the Move keys.
    pub(super) fn view_mut(&mut self) -> (&mut View, usize) {
        (&mut self.view, self.rows.rows.len())
    }

    /// Lays the content out again at the next draw, and goes to `landing` then, or stays on the
    /// cursor's line.
    pub(super) fn change(&mut self, landing: Option<Landing>) {
        self.laid_for = None;
        self.landing = landing.or(self.landing);
    }

    /// Whether its rows are those of its content.
    pub(super) fn is_laid_out(&self) -> bool {
        self.laid_for.is_some()
    }

    /// Where the page opens, until it does.
    pub(super) fn landing(&self) -> Option<Landing> {
        self.landing
    }

    /// Goes to `landing` at the next draw.
    pub(super) fn land(&mut self, landing: Landing) {
        self.change(Some(landing));
    }

    /// Lays `body` out for `shape`, unless it already is, in a view `height` rows tall, and puts
    /// the cursor where the page opens, or back on its line.
    pub(super) fn lay_out(&mut self, body: Body<'_>, shape: Shape, height: usize) {
        if self.laid_for == Some(shape) {
            self.view.set_height(height, self.rows.rows.len());
            return;
        }

        let cursor = self.view.cursor();
        let number = self.rows.number_at(cursor);
        let line = cursor.saturating_sub(self.view.offset());

        self.rows = Rows::new(body, shape);
        self.gutter = body.gutter(shape.width);
        self.laid_for = Some(shape);
        let len = self.rows.rows.len();
        self.view.set_height(height, len);

        // A page still loading keeps where it lands.
        let is_loaded = !matches!(body, Body::Notice | Body::Loading);
        if let Some(landing) = self.landing.take_if(|_| is_loaded) {
            self.go_to(landing);
        } else if let Some(row) = number.and_then(|number| self.rows.row_numbered(number)) {
            self.view.move_to(row, len);
            self.view.hold(row, line, len);
        }
    }

    /// Puts the cursor on `landing`.
    fn go_to(&mut self, landing: Landing) {
        let len = self.rows.rows.len();
        let change = match landing {
            Landing::Change(index) => self.rows.changes.get(index),
            Landing::LastChange => self.rows.changes.last(),
            Landing::Line(number) => {
                let last = len.saturating_sub(1);
                self.view
                    .move_to(self.rows.row_numbered(number).unwrap_or(last), len);
                self.view.center(len);
                return;
            }
        };

        let is_above = |row: &PageRow| matches!(row, PageRow::Committed | PageRow::Blank);
        let top = self.rows.rows.iter().position(|row| !is_above(row));
        let row = change.copied().or(top).unwrap_or(0);
        self.view.move_to(0, len);
        self.view.move_near(row, LEAD, len);
    }

    /// The number of the cursor's line in the file, or of the nearest one above it that has one.
    pub(super) fn line_number(&self) -> Option<NonZeroUsize> {
        self.rows.number_at(self.view.cursor())
    }

    /// The index, in what the page is of, of the line under the cursor or the nearest above it.
    pub(super) fn line_at_cursor(&self) -> Option<usize> {
        let above = self.rows.rows.iter().take(self.view.cursor() + 1).rev();
        let mut lines = above.filter_map(|row| match row {
            PageRow::Line(part) => Some(part.line),
            _ => None,
        });

        lines.next()
    }

    /// The rows of the line under the cursor.
    pub(super) fn cursor_rows(&self) -> Range<usize> {
        self.rows.line_around(self.view.cursor())
    }

    /// The first row the frame being drawn shows.
    pub(super) fn drawn_offset(&self) -> usize {
        self.view
            .offset()
            .saturating_add_signed(self.coast.rows_to_go())
    }

    /// The rows that frame lights for the cursor, which stays at the edge of what it shows while
    /// the wheel drags it there.
    pub(super) fn drawn_cursor_rows(&self) -> Range<usize> {
        let to_go = self.coast.rows_to_go();
        let first = self.view.offset();
        let last = first + self.view.height().get() - 1;
        let edge = if to_go < 0 { first } else { last };

        let cursor = self.view.cursor();
        if to_go == 0 || cursor != edge {
            return self.cursor_rows();
        }
        self.rows.line_around(cursor.saturating_add_signed(to_go))
    }

    /// Moves the cursor to line `number` of the file it is in, or to the nearest that shows, centred
    /// when it was off screen; says whether there was one.
    pub(super) fn go_to_line(&mut self, number: NonZeroUsize) -> bool {
        let Some(row) = self.rows.row_nearest(number, self.view.cursor()) else {
            return false;
        };
        let shown = self.view.offset()..self.view.offset() + self.view.height().get();
        let len = self.rows.rows.len();

        self.view.move_to(row, len);
        if !shown.contains(&row) {
            self.view.center(len);
        }
        self.show_line(self.cursor_rows());

        true
    }

    /// Puts the cursor on the first row of `line`, with as many of the others on screen as fit.
    fn show_line(&mut self, line: Range<usize>) {
        let len = self.rows.rows.len();
        self.view.move_to(line.end - 1, len);
        self.view.move_to(line.start, len);
    }

    /// Moves the cursor `count` lines, showing all of the one it gets to; a line taller than the
    /// view first scrolls by a row until its end shows.
    pub(super) fn step_lines(&mut self, direction: Direction, count: usize) {
        let len = self.rows.rows.len();
        for _ in 0..count.min(len) {
            let height = self.view.height().get();
            let shown = self.view.offset()..self.view.offset() + height;
            let line = self.cursor_rows();
            let is_taller = line.len() > height;

            match direction {
                Direction::Next if is_taller && line.end > shown.end => {
                    self.view.scroll(view::Direction::Down, 1, len);
                }
                Direction::Prev if is_taller && line.start < shown.start => {
                    self.view.scroll(view::Direction::Up, 1, len);
                }
                Direction::Next if line.end < len => {
                    self.show_line(self.rows.line_around(line.end));
                }
                Direction::Prev if line.start > 0 => {
                    let before = self.rows.line_around(line.start - 1);
                    self.view.move_to(before.end - 1, len);
                    if before.len() <= height {
                        self.view.move_to(before.start, len);
                    }
                }
                Direction::Next | Direction::Prev => self.view.move_to(line.start, len),
            }
        }
    }

    /// Moves the cursor to the next change after it, or the last one before it; says whether there
    /// was one.
    pub(super) fn step_change(&mut self, direction: Direction) -> bool {
        let Some(row) = self.change_from_cursor(direction) else {
            return false;
        };

        self.view.move_near(row, LEAD, self.rows.rows.len());
        true
    }

    /// Whether a change starts below the cursor.
    pub(super) fn has_change_below(&self) -> bool {
        self.change_from_cursor(Direction::Next).is_some()
    }

    /// The row of the next change after the cursor, or of the last one before it.
    fn change_from_cursor(&self, direction: Direction) -> Option<usize> {
        let cursor = self.view.cursor();
        let mut changes = self.rows.changes.iter().copied();

        match direction {
            Direction::Next => changes.find(|&row| row > cursor),
            Direction::Prev => changes.rfind(|&row| row < cursor),
        }
    }
}

#[cfg(test)]
mod tests {
    use agent_filetree::preview::Highlighter;

    use super::*;
    use crate::test_fs::patch_line as line;

    /// Two changes of a file: one after two lines of context, the other a lone added line.
    fn patch() -> Vec<PatchLine> {
        vec![
            line(LineKind::File, 0, "M a.rs"),
            line(LineKind::Hunk, 41, "impl Store"),
            line(LineKind::Context, 41, "a"),
            line(LineKind::Context, 42, "b"),
            line(LineKind::Removed, 43, "old"),
            line(LineKind::Added, 43, "new"),
            line(LineKind::Hunk, 90, ""),
            line(LineKind::Added, 90, "more"),
        ]
    }

    fn shape(width: u16) -> Shape {
        Shape {
            width,
            fields: 0,
            is_committed: false,
            has_next: false,
        }
    }

    /// The rows of code of a page `width` columns wide, each as it draws past the column of the
    /// signs.
    fn drawn(body: Body<'_>, width: u16) -> Vec<String> {
        let text_of = |line: usize| match body {
            Body::Text(lines) => lines[line].to_string(),
            Body::Patch(lines) => lines[line].text.to_string(),
            _ => panic!("{body:?} has no code"),
        };

        Rows::new(body, shape(width))
            .rows
            .into_iter()
            .filter_map(|row| match row {
                PageRow::Line(part) => Some(part),
                _ => None,
            })
            .map(|part| {
                let indent = " ".repeat(usize::from(part.indent));
                format!("{indent}{}", &text_of(part.line)[part.text])
            })
            .collect()
    }

    /// The rows `source` takes as the whole file `name`.
    fn drawn_file(name: &str, source: &str, width: u16) -> Vec<String> {
        let lines = Highlighter::load()
            .highlight(name, source, &|| false)
            .expect("never stopped");

        drawn(Body::Text(&lines), width)
    }

    /// The rows of a diff of `hunks`, each a header and its lines.
    fn drawn_diff(hunks: &[(&str, &[(LineKind, &str)])], width: u16) -> Vec<String> {
        let mut lines = vec![line(LineKind::File, 0, "M a.rs")];
        for (number, (scope, body)) in (10..).step_by(100).zip(hunks) {
            lines.push(line(LineKind::Hunk, number, scope));
            lines.extend(body.iter().map(|(kind, text)| line(*kind, number, text)));
        }

        drawn(Body::Patch(&lines), width)
    }

    #[test]
    fn a_hunk_drops_the_indent_its_lines_share_and_draws_levels_at_two_columns() {
        let method: &[(LineKind, &str)] = &[
            (
                LineKind::Context,
                "        let row = self.store.session(id).await?;",
            ),
            (
                LineKind::Context,
                "        let session = Session::from(row.ok_or(AuthError::NoSession)?);",
            ),
            (LineKind::Context, ""),
            (LineKind::Context, "        if session.is_expired(now) {"),
            (
                LineKind::Removed,
                "            let pair = token::rotate(&self.store, session.id).await?;",
            ),
            (
                LineKind::Removed,
                "            self.store.touch(session.id, now).await?;",
            ),
            (LineKind::Added, "            return Err(Expired);"),
            (LineKind::Context, "        }"),
        ];

        assert_eq!(
            drawn_diff(&[("impl Sessions {", method)], 34),
            [
                "impl Sessions {",
                "let row =",
                "  self.store.session(id).await?;",
                "let session =",
                "  Session::from(row.ok_or(",
                "  AuthError::NoSession)?);",
                "",
                "if session.is_expired(now) {",
                "  let pair =",
                "    token::rotate(&self.store,",
                "    session.id).await?;",
                "  self.store.touch(session.id,",
                "    now).await?;",
                "  return Err(Expired);",
                "}",
            ]
        );
    }

    #[test]
    fn a_hunk_takes_its_levels_from_the_rest_of_its_file() {
        let deep: &[(LineKind, &str)] = &[
            (LineKind::Context, "    fn load() {"),
            (LineKind::Added, "            .await"),
        ];
        let method: &[(LineKind, &str)] = &[
            (LineKind::Context, "    fn end() {"),
            (LineKind::Added, "        Ok(())"),
            (LineKind::Context, "    }"),
        ];

        assert_eq!(
            drawn_diff(&[("a", deep), ("b", method)], 34),
            [
                "a",
                "fn load() {",
                "    .await",
                "b",
                "fn end() {",
                "  Ok(())",
                "}"
            ]
        );
    }

    #[test]
    fn a_tab_draws_as_one_level() {
        let source = "\
func (s *Store) Load(id string) (*Session, error) {
\trow, err := s.db.Query(id)
\tif err != nil {
\t\treturn nil, err
\t}
}
";

        assert_eq!(
            drawn_file("store.go", source, 34),
            [
                "func (s *Store) Load(id string)",
                "  (*Session, error) {",
                "  row, err := s.db.Query(id)",
                "  if err != nil {",
                "    return nil, err",
                "  }",
                "}",
            ]
        );
    }

    #[test]
    fn a_file_that_indents_by_two_keeps_its_indents() {
        let source = "\
export function useSession() {
  useEffect(() => {
    if (!session) return;
    return () => clearTimeout(timer);
  }, [session]);
}
";

        assert_eq!(
            drawn_file("use-session.ts", source, 34),
            [
                "export function useSession() {",
                "  useEffect(() => {",
                "    if (!session) return;",
                "    return () =>",
                "      clearTimeout(timer);",
                "  }, [session]);",
                "}",
            ]
        );
    }

    #[test]
    fn a_line_between_levels_keeps_its_offset_from_the_line_it_is_in() {
        let source = "\
class Store {
    /**
     * Loads one.
     */
    load() {
        return `
          a:
            b: 1
        `;
    }
}
";

        assert_eq!(
            drawn_file("store.js", source, 34),
            [
                "class Store {",
                "  /**",
                "   * Loads one.",
                "   */",
                "  load() {",
                "    return `",
                "      a:",
                "        b: 1",
                "    `;",
                "  }",
                "}",
            ]
        );
    }

    #[test]
    fn a_wide_page_keeps_the_files_indents_and_hangs_two_columns_past_them() {
        let source = "\
impl Sessions {
        let session = Session::from(row.ok_or(AuthError::NoSession)?);
}
";

        assert_eq!(
            drawn_file("session.rs", source, 64),
            [
                "impl Sessions {",
                "        let session =",
                "          Session::from(row.ok_or(AuthError::NoSession)?);",
                "}",
            ]
        );
    }

    #[test]
    fn a_long_lines_rows_keep_half_the_page() {
        let source = format!("{}one two three four", " ".repeat(30));

        assert_eq!(
            drawn(Body::Text(&[Line::raw(source)]), 22),
            ["          one two", "          three four"]
        );
    }

    #[test]
    fn wide_characters_wrap_by_the_columns_they_take() {
        assert_eq!(
            drawn(Body::Text(&[Line::raw("日本語日本語")]), 10),
            ["日本語日", "  本語"]
        );
    }

    #[test]
    fn real_code_fits_the_page_and_loses_nothing() {
        let source = include_str!("page.rs");
        let lines: Vec<Line> = source.lines().map(Line::raw).collect();
        let bare = |text: &str| -> String { text.split(' ').collect() };

        for width in 6..90 {
            let body = Body::Text(&lines);
            let room = usize::from(width - body.code_x(width));
            let rows = drawn(body, width);

            for row in &rows {
                assert!(Span::raw(row).width() <= room, "{width}: {row:?}");
            }
            assert_eq!(
                bare(&rows.concat()),
                bare(&source.replace('\n', "")),
                "{width}"
            );
        }
    }

    #[test]
    fn a_diffs_changes_stand_apart_under_their_hunk_lines() {
        let lines = patch();

        let rows = Rows::new(Body::Patch(&lines), shape(34));

        let shown: Vec<Option<usize>> = rows
            .rows
            .iter()
            .map(|row| match row {
                PageRow::Line(part) => Some(part.line),
                _ => None,
            })
            .collect();
        assert_eq!(
            shown,
            [
                Some(1),
                Some(2),
                Some(3),
                Some(4),
                Some(5),
                None,
                Some(6),
                Some(7)
            ]
        );
        assert_eq!(rows.changes, [3, 7]);
    }

    #[test]
    fn a_numbered_page_has_a_hunk_line_only_for_its_scope() {
        let mut lines = patch();
        lines[6].text = Line::default();

        let rows = Rows::new(Body::Patch(&lines), shape(60));

        let headers = |rows: &Rows| -> Vec<usize> {
            let lines_of = rows.rows.iter().filter_map(|row| match row {
                PageRow::Line(part) => Some(part.line),
                _ => None,
            });
            lines_of
                .filter(|&line| lines[line].kind == LineKind::Hunk)
                .collect()
        };
        assert_eq!(headers(&rows), [1]);
        assert_eq!(rows.rows[5], PageRow::Blank);
        assert_eq!(headers(&Rows::new(Body::Patch(&lines), shape(34))), [1, 6]);
    }

    #[test]
    fn a_deleted_line_has_no_number_and_a_deleted_file_no_room_for_them() {
        let gone = [
            line(LineKind::Hunk, 1, ""),
            line(LineKind::Removed, 1, "a"),
            line(LineKind::Removed, 2, "b"),
        ];

        assert_eq!(Body::Patch(&gone).number_width(80), 0);
        assert_eq!(Body::Patch(&patch()).number_width(80), 3);
    }

    #[test]
    fn a_new_files_only_hunk_needs_no_header() {
        let lines = [
            line(LineKind::File, 0, "A a.rs"),
            PatchLine {
                text: Line::default(),
                ..line(LineKind::Hunk, 1, "")
            },
            line(LineKind::Added, 1, "new"),
        ];

        let rows = Rows::new(Body::Patch(&lines), shape(34));

        assert_eq!((rows.rows.len(), &rows.changes[..]), (1, &[0][..]));
    }

    #[test]
    fn a_calls_fields_come_first_and_the_next_file_last() {
        let shape = Shape {
            fields: 2,
            has_next: true,
            ..shape(34)
        };

        let rows = Rows::new(Body::Notice, shape);

        assert_eq!(
            rows.rows,
            [
                PageRow::Field(0),
                PageRow::Field(1),
                PageRow::Blank,
                PageRow::Notice,
                PageRow::Blank,
                PageRow::Next
            ]
        );
    }

    #[test]
    fn a_page_opens_on_its_change_and_steps_between_them() {
        let lines = patch();
        let mut page = Page::new();
        page.land(Landing::Change(0));
        page.lay_out(Body::Notice, shape(34), 5);

        page.change(None);
        page.lay_out(Body::Patch(&lines), shape(34), 5);
        assert_eq!((page.view.offset(), page.view.cursor()), (1, 3));
        assert_eq!(page.line_number(), NonZeroUsize::new(43));

        assert!(page.step_change(Direction::Next));
        assert_eq!(page.view.cursor(), 7);
        assert!(!page.step_change(Direction::Next));
        assert!(page.step_change(Direction::Prev));
        assert!(!page.step_change(Direction::Prev));
    }

    #[test]
    fn a_new_width_keeps_the_cursor_on_its_line() {
        let text = [Line::raw("one two three four"), Line::raw("five")];
        let mut page = Page::new();
        page.lay_out(Body::Text(&text), shape(34), 2);
        page.view.move_to(1, 2);

        page.lay_out(Body::Text(&text), shape(18), 2);

        assert_eq!(page.line_number(), NonZeroUsize::new(2));
        assert_eq!(page.view.cursor(), 2);
    }

    #[test]
    fn a_step_goes_from_line_to_line_and_shows_all_of_each() {
        let text = [
            "one two three four five six",
            "seven",
            "eight nine ten eleven twelve",
        ];
        let mut page = Page::new();
        page.lay_out(Body::Text(&text.map(Line::raw)), shape(14), 3);
        assert_eq!(page.rows().len(), 7);
        assert_eq!(page.cursor_rows(), 0..3);

        let mut steps = |direction, count| {
            page.step_lines(direction, count);
            (page.cursor_rows(), page.view.offset())
        };

        assert_eq!(steps(Direction::Next, 1), (3..4, 1));
        assert_eq!(steps(Direction::Next, 1), (4..7, 4));
        assert_eq!(steps(Direction::Next, 1), (4..7, 4));
        assert_eq!(steps(Direction::Prev, 2), (0..3, 0));
    }

    #[test]
    fn a_line_taller_than_the_page_scrolls_by_a_row_until_its_end_shows() {
        let text = ["one two three four five six", "seven"];
        let mut page = Page::new();
        page.lay_out(Body::Text(&text.map(Line::raw)), shape(14), 2);

        let mut steps = |direction| {
            page.step_lines(direction, 1);
            (page.cursor_rows(), page.view.offset())
        };

        assert_eq!(steps(Direction::Next), (0..3, 1));
        assert_eq!(steps(Direction::Next), (3..4, 2));
        assert_eq!(steps(Direction::Prev), (0..3, 2));
        assert_eq!(steps(Direction::Prev), (0..3, 1));
        assert_eq!(steps(Direction::Prev), (0..3, 0));
    }

    /// The row a count of `number` goes to from the row `from` of a narrow page of `body`.
    fn row_of_line(body: Body<'_>, shape: Shape, from: usize, number: usize) -> Option<usize> {
        let mut page = Page::new();
        page.lay_out(body, shape, 5);
        page.view.move_to(from, page.rows.rows.len());

        let went = page.go_to_line(NonZeroUsize::new(number).unwrap());
        went.then(|| page.view.cursor())
    }

    #[test]
    fn a_diffs_line_is_the_one_the_file_has_now_or_the_nearest_that_shows() {
        let lines = patch();

        for (number, row) in [
            (1, 1),
            (41, 1),
            (43, 4),
            (60, 4),
            (80, 7),
            (90, 7),
            (999, 7),
        ] {
            let went = row_of_line(Body::Patch(&lines), shape(34), 0, number);
            assert_eq!(went, Some(row), "line {number}");
        }
    }

    #[test]
    fn a_deleted_files_lines_are_those_it_had() {
        let lines = [
            line(LineKind::File, 0, "D a.rs"),
            line(LineKind::Hunk, 1, ""),
            line(LineKind::Removed, 1, "a"),
            line(LineKind::Removed, 2, "b"),
        ];
        let first = row_of_line(Body::Patch(&lines), shape(34), 0, 1).unwrap();

        assert_eq!(
            row_of_line(Body::Patch(&lines), shape(34), 0, 2),
            Some(first + 1)
        );
    }

    #[test]
    fn a_folders_diff_goes_by_the_lines_of_the_file_the_cursor_is_in() {
        let file = |name, first| {
            [
                line(LineKind::File, 0, name),
                line(LineKind::Hunk, first, "impl Store"),
                line(LineKind::Added, first, "new"),
                line(LineKind::Context, first + 1, "old"),
            ]
        };
        let lines = [file("M a.rs", 5), file("M b.rs", 40)].concat();
        let body = Body::Patch(&lines);
        // A blank row comes before the second file.
        for (from, number, row) in [(0, 41, 3), (3, 5, 2), (5, 41, 8), (8, 5, 7)] {
            let went = row_of_line(body, shape(34), from, number);
            assert_eq!(went, Some(row), "line {number} from {from}");
        }

        let under_fields = Shape {
            fields: 2,
            ..shape(34)
        };
        // Two fields, a blank row and the diff's heading come before the first.
        assert_eq!(row_of_line(body, under_fields, 0, 41), Some(7));
    }

    #[test]
    fn going_to_a_line_shows_all_of_it_and_centres_one_off_screen() {
        let long = "one two three four five six";
        let text: Vec<Line> = (1..=20)
            .map(|number| Line::raw(if number == 6 { long } else { "short" }))
            .collect();
        let mut page = Page::new();
        page.lay_out(Body::Text(&text), shape(14), 6);
        let mut goes = |number| {
            page.go_to_line(NonZeroUsize::new(number).unwrap());
            (page.cursor_rows(), page.view.offset())
        };

        assert_eq!(goes(5), (4..5, 0));
        assert_eq!(goes(6), (5..8, 2));
        assert_eq!(goes(14), (15..16, 12));
        assert_eq!(goes(99), (21..22, 16));
    }

    #[test]
    fn a_wide_page_numbers_its_lines_beside_them() {
        let text = [Line::raw("one")];
        let lines = patch();

        assert_eq!(Body::Text(&text).code_x(59), 2);
        assert_eq!(Body::Text(&text).code_x(60), 4);
        assert_eq!(Body::Patch(&lines).code_x(60), 6);
    }
}
