//! What a page shows, row by row: a file's lines or its diff, wrapped to the page's width, or a
//! call's fields with its diff under them; and the view over those rows.

use std::iter;
use std::num::NonZeroUsize;
use std::ops::Range;

use agent_filetree::preview::{Content, LineKind, PAGER_MIN_WIDTH, PatchLine};
use ratatui::buffer::CellWidth;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::step::Direction;
use super::view::View;

/// The fewest columns the line numbers take, so short files keep a steady gutter.
const MIN_NUMBER_WIDTH: usize = 3;
/// A change's sign and the blank after it, which every line of a narrow page leaves room for.
const SIGN_WIDTH: u16 = 2;
/// How far a wrapped line's later rows hang past its own indent.
const HANG: usize = 4;
/// How many rows above a change show, when there are as many.
const LEAD: usize = 3;

/// What a page draws of its content.
#[derive(Debug, Clone, Copy)]
pub enum Body<'a> {
    /// A file's lines.
    Text(&'a [Line<'static>]),
    /// The companion's own diff.
    Patch(&'a [PatchLine]),
    /// The diff as the user's pager drew it, to the page's width.
    Paged(&'a [Line<'static>]),
    /// Nothing in rows: a picture, or a call that names no file.
    Empty,
    /// Nothing but a line that says why.
    Notice,
}

impl<'a> Body<'a> {
    /// What a page `width` columns wide draws of `content`; `None` stands for one still loading.
    pub fn of(content: Option<&'a Content>, width: u16) -> Self {
        match content {
            Some(Content::Text { lines, .. }) if !lines.is_empty() => Self::Text(lines),
            Some(Content::Diff {
                paged: Some(lines), ..
            }) if width >= PAGER_MIN_WIDTH && !lines.is_empty() => Self::Paged(lines),
            Some(Content::Diff { patch, .. }) if !patch.lines.is_empty() => {
                Self::Patch(&patch.lines)
            }
            Some(Content::Picture(_)) => Self::Empty,
            _ => Self::Notice,
        }
    }

    /// The columns its line numbers take on a page `width` columns wide; 0 under
    /// [`PAGER_MIN_WIDTH`], where the footer says the number of the cursor's line alone.
    pub fn number_width(self, width: u16) -> usize {
        let largest = match self {
            Self::Text(lines) => lines.len(),
            Self::Patch(lines) => {
                let numbers = lines.iter().filter_map(|line| line.number);
                numbers.max().map_or(0, NonZeroUsize::get)
            }
            Self::Paged(_) | Self::Empty | Self::Notice => return 0,
        };

        if width < PAGER_MIN_WIDTH {
            0
        } else {
            largest.to_string().len().max(MIN_NUMBER_WIDTH)
        }
    }

    /// The column its code starts at on a page `width` columns wide, past the numbers and signs.
    pub fn code_x(self, width: u16) -> u16 {
        let numbers = match self.number_width(width) {
            0 => 0,
            columns => u16::try_from(columns + 1).unwrap_or(u16::MAX),
        };

        match self {
            Self::Text(_) if numbers > 0 => numbers,
            Self::Text(_) | Self::Patch(_) => numbers.saturating_add(SIGN_WIDTH),
            Self::Paged(_) | Self::Empty | Self::Notice => 0,
        }
    }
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
    Line(Part),
    /// The next changed file, which a click goes to.
    Next,
}

/// The part of a body's line that one row shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// The line's index in the body.
    pub line: usize,
    /// The bytes of its text.
    pub text: Range<usize>,
    /// How far in the text starts; 0 on the line's first row.
    pub hang: u16,
    /// The line's number in the file.
    pub number: Option<NonZeroUsize>,
}

/// What a page's rows depend on besides its content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Shape {
    pub(super) width: u16,
    /// How many rows a call's fields take above the body.
    pub(super) fields: usize,
    /// Whether the last row offers the next changed file.
    pub(super) has_next: bool,
}

/// A page's rows, and which of them start a change.
#[derive(Debug, Default, PartialEq, Eq)]
struct Rows {
    rows: Vec<PageRow>,
    changes: Vec<usize>,
}

impl Rows {
    // ponytail: lays out all of the body at once, 15 ms for a 1 MiB diff; lay out only what shows
    // if longer ones turn up.
    fn new(body: Body<'_>, shape: Shape) -> Self {
        let mut rows = Self {
            rows: (0..shape.fields).map(PageRow::Field).collect(),
            changes: Vec::new(),
        };
        if shape.fields > 0 && !matches!(body, Body::Empty) {
            rows.rows.push(PageRow::Blank);
        }
        if shape.fields > 0 && matches!(body, Body::Patch(_) | Body::Paged(_)) {
            rows.rows.push(PageRow::DiffNow);
        }

        let code_width = usize::from(shape.width.saturating_sub(body.code_x(shape.width)));
        match body {
            Body::Text(lines) => {
                for (line, text) in lines.iter().enumerate() {
                    rows.push_wrapped(line, text, NonZeroUsize::new(line + 1), code_width);
                }
            }
            Body::Patch(lines) => rows.push_patch(lines, code_width),
            Body::Paged(lines) => {
                for (line, text) in lines.iter().enumerate() {
                    rows.push_whole(line, text, None);
                }
            }
            Body::Notice => rows.rows.push(PageRow::Notice),
            Body::Empty => {}
        }

        if shape.has_next && !matches!(body, Body::Empty) {
            rows.rows.extend([PageRow::Blank, PageRow::Next]);
        }

        rows
    }

    /// Pushes a diff's lines, with a blank row above each hunk and file but the first. A lone file
    /// has no header, because the page names it, and a hunk at the file's start none either.
    fn push_patch(&mut self, lines: &[PatchLine], code_width: usize) {
        let files = lines.iter().filter(|line| line.kind == LineKind::File);
        let has_one_file = files.count() == 1;
        let start = self.rows.len();
        let mut waits_for_change = false;

        for (index, line) in lines.iter().enumerate() {
            match line.kind {
                LineKind::File if has_one_file => {}
                LineKind::Hunk if has_one_file && self.rows.len() == start && is_at_start(line) => {
                    waits_for_change = true;
                }
                LineKind::File | LineKind::Hunk => {
                    let follows_header = index > 0 && lines[index - 1].kind == LineKind::File;
                    if self.rows.len() > start && !follows_header {
                        self.rows.push(PageRow::Blank);
                    }
                    waits_for_change = line.kind == LineKind::Hunk;
                    self.push_whole(index, &line.text, line.number);
                }
                LineKind::Note => self.push_whole(index, &line.text, None),
                LineKind::Context | LineKind::Added | LineKind::Removed => {
                    if line.kind.is_change() && std::mem::take(&mut waits_for_change) {
                        self.changes.push(self.rows.len());
                    }
                    self.push_wrapped(index, &line.text, line.number, code_width);
                }
            }
        }
    }

    fn push_whole(&mut self, line: usize, text: &Line<'_>, number: Option<NonZeroUsize>) {
        self.rows.push(PageRow::Line(Part {
            line,
            text: 0..text.spans.iter().map(|span| span.content.len()).sum(),
            hang: 0,
            number,
        }));
    }

    fn push_wrapped(
        &mut self,
        line: usize,
        text: &Line<'_>,
        number: Option<NonZeroUsize>,
        width: usize,
    ) {
        let text: String = text.spans.iter().map(|span| &*span.content).collect();
        let hang = hang(&text, width);

        for text in wrap(&text, width, hang) {
            let hang = if text.start == 0 { 0 } else { hang };
            self.rows.push(PageRow::Line(Part {
                line,
                text,
                hang: u16::try_from(hang).unwrap_or(u16::MAX),
                number,
            }));
        }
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
}

/// Whether a hunk's header says nothing but that it starts the file.
fn is_at_start(header: &PatchLine) -> bool {
    header.number == Some(NonZeroUsize::MIN) && header.text.spans.is_empty()
}

/// How far the later rows of `text` hang: past its own indent, but never past half of `width`.
fn hang(text: &str, width: usize) -> usize {
    let indent = text.len() - text.trim_start_matches(' ').len();
    (indent + HANG).min(width / 2)
}

/// The byte ranges of `text`'s rows: the first at most `width` columns wide and the rest `hang`
/// fewer, broken after the last space that fits, or inside a word longer than a row. The spaces at
/// a break belong to neither row. Measured with `cell_width`, as ratatui places text.
fn wrap(text: &str, width: usize, hang: usize) -> Vec<Range<usize>> {
    // No text takes more columns than bytes.
    if text.len() <= width || width == 0 {
        return iter::once(0..text.len()).collect();
    }

    let line = Span::raw(text);
    let graphemes = line
        .styled_graphemes(Style::new())
        .scan(0, |end, grapheme| {
            let start = *end;
            *end += grapheme.symbol.len();
            Some((start..*end, usize::from(grapheme.symbol.cell_width())))
        });
    let mut rows = Vec::new();
    let mut start = 0;
    let mut used = 0;
    // Where the row can end, the start of what follows, and the columns up to there.
    let mut space: Option<(usize, usize, usize)> = None;

    for (at, columns) in graphemes {
        let is_space = &text[at.clone()] == " ";
        let room = if rows.is_empty() { width } else { width - hang };

        if used + columns > room && !is_space && at.start > start {
            let (end, next, taken) = space.take().unwrap_or((at.start, at.start, used));
            rows.push(start..end);
            start = next;
            used -= taken;
        }

        let is_indent = text[start..at.start].trim_start_matches(' ').is_empty();
        if is_space && !is_indent {
            let end = space.filter(|&(_, next, _)| next == at.start);
            let end = end.map_or(at.start, |(end, ..)| end);
            space = Some((end, at.end, used + columns));
        }
        used += columns;
    }
    rows.push(start..text.len());

    rows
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
#[derive(Debug)]
pub(super) struct Page {
    pub(super) view: View,
    rows: Rows,
    /// What `rows` were laid out for; `None` once the content changed.
    laid_for: Option<Shape>,
    /// Where the cursor goes once the content is laid out; `None` keeps it on its line.
    landing: Option<Landing>,
}

impl Page {
    pub(super) fn new() -> Self {
        Self {
            view: View::new(),
            rows: Rows::default(),
            laid_for: None,
            landing: None,
        }
    }

    pub(super) fn rows(&self) -> &[PageRow] {
        &self.rows.rows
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
        self.laid_for = Some(shape);
        let len = self.rows.rows.len();
        self.view.set_height(height, len);

        // A page still loading keeps where it lands.
        let is_loaded = !matches!(body, Body::Notice);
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

        let row = change.copied().unwrap_or(0);
        self.view.move_to(0, len);
        self.view.move_near(row, LEAD, len);
    }

    /// The number of the cursor's line in the file, or of the nearest one above it that has one.
    pub(super) fn line_number(&self) -> Option<NonZeroUsize> {
        self.rows.number_at(self.view.cursor())
    }

    /// Moves the cursor to the next change after it, or the last one before it; says whether there
    /// was one.
    pub(super) fn step_change(&mut self, direction: Direction) -> bool {
        let cursor = self.view.cursor();
        let changes = &self.rows.changes;
        let index = match direction {
            Direction::Next => changes.iter().position(|&row| row > cursor),
            Direction::Prev => changes.iter().rposition(|&row| row < cursor),
        };
        let Some(&row) = index.and_then(|index| changes.get(index)) else {
            return false;
        };

        self.view.move_near(row, LEAD, self.rows.rows.len());
        true
    }
}

#[cfg(test)]
mod tests {
    use agent_filetree::preview::Patch;

    use super::*;

    fn line(kind: LineKind, number: usize, text: &str) -> PatchLine {
        PatchLine {
            kind,
            number: NonZeroUsize::new(number),
            text: Line::raw(text.to_owned()),
        }
    }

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
            has_next: false,
        }
    }

    /// The lines `text` wraps to in `width` columns, each row past the first behind its hang.
    fn wrapped(text: &str, width: usize) -> Vec<String> {
        let hang = hang(text, width);

        wrap(text, width, hang)
            .into_iter()
            .map(|part| {
                let hang = if part.start == 0 { 0 } else { hang };
                format!("{}{}", " ".repeat(hang), &text[part])
            })
            .collect()
    }

    #[test]
    fn long_lines_wrap_between_words_and_hang_past_their_indent() {
        assert_eq!(
            wrapped(
                "  pub async fn load(&self, id: Id) -> Result<Session> {",
                32
            ),
            [
                "  pub async fn load(&self, id:",
                "      Id) -> Result<Session> {"
            ]
        );
        assert_eq!(wrapped("abcdefghij", 4), ["abcd", "  ef", "  gh", "  ij"]);
        assert_eq!(wrapped("a b", 3), ["a b"]);
        assert_eq!(wrapped("", 0), [""]);
    }

    #[test]
    fn wide_characters_wrap_by_the_columns_they_take() {
        assert_eq!(wrapped("日本語日本語", 8), ["日本語日", "    本語"]);
    }

    #[test]
    fn a_rows_text_is_never_wider_than_the_page() {
        let source = "    let value = some.call(with, several, arguments)?.and_then(more);";
        for width in 1..80 {
            for row in wrapped(source, width) {
                assert!(row.trim_end().len() <= width, "{width}: {row:?}");
            }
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
    fn a_wide_page_numbers_its_lines_beside_them() {
        let text = [Line::raw("one")];
        let lines = patch();

        assert_eq!(Body::Text(&text).code_x(59), 2);
        assert_eq!(Body::Text(&text).code_x(60), 4);
        assert_eq!(Body::Patch(&lines).code_x(60), 6);
    }

    #[test]
    fn a_wide_page_shows_what_the_pager_drew() {
        let content = Content::Diff {
            patch: Patch { lines: patch() },
            paged: Some(vec![Line::raw("from delta")]),
            truncated: false,
            pager_failed: None,
        };

        assert!(matches!(Body::of(Some(&content), 60), Body::Paged(_)));
        assert!(matches!(Body::of(Some(&content), 59), Body::Patch(_)));
    }
}
