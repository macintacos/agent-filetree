//! What a page shows, row by row: a file's lines or its diff, wrapped to the page's width, or a
//! call's fields with its diff under them; and the view over those rows.

use std::num::NonZeroUsize;
use std::ops::Range;

use agent_filetree::preview::{Content, LineKind, PAGER_MIN_WIDTH, PatchLine};
use ratatui::text::{Line, Span};

use super::indent::{Depths, Unit, shared_indent};
use super::step::Direction;
use super::view::View;
use super::wrap::wrap;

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
    /// Whether the last row offers the next changed file.
    pub(super) has_next: bool,
}

/// How a page sets its lines of code.
struct Setting {
    /// The columns the code has.
    width: usize,
    /// Whether the page has no columns to spare for the file's own indents.
    is_narrow: bool,
    depths: Depths,
}

impl Setting {
    /// For `body` on a page `width` columns wide, each line at its own indent.
    fn of(body: Body<'_>, width: u16) -> Self {
        Self {
            width: usize::from(width.saturating_sub(body.code_x(width))),
            is_narrow: width < PAGER_MIN_WIDTH,
            depths: Depths::new(Unit::KEPT, 0),
        }
    }
}

/// A page's rows, and which of them start a change.
#[derive(Debug, Default, PartialEq, Eq)]
struct Rows {
    rows: Vec<PageRow>,
    changes: Vec<usize>,
}

impl Rows {
    // ponytail: lays out all of the body at once, 35 ms for 1 MiB; lay out only what shows if
    // longer ones turn up.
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

        match body {
            Body::Text(lines) => rows.push_file(lines, Setting::of(body, shape.width)),
            Body::Patch(lines) => rows.push_patch(lines, Setting::of(body, shape.width)),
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

    fn push_file(&mut self, lines: &[Line<'_>], mut setting: Setting) {
        if setting.is_narrow {
            setting.depths = Depths::new(Unit::of_file(lines), 0);
        }

        for (line, text) in lines.iter().enumerate() {
            self.push_code(line, text, NonZeroUsize::new(line + 1), &mut setting);
        }
    }

    /// Pushes a diff's lines, with a blank row above each hunk and file but the first. A lone file
    /// has no header, because the page names it, and a hunk at the file's start none either.
    fn push_patch(&mut self, lines: &[PatchLine], mut setting: Setting) {
        let files = lines.iter().filter(|line| line.kind == LineKind::File);
        let has_one_file = files.count() == 1;
        let start = self.rows.len();
        let mut waits_for_change = false;
        let mut unit = Unit::KEPT;

        for (index, line) in lines.iter().enumerate() {
            if setting.is_narrow && line.kind == LineKind::File {
                unit = Unit::of_diff(run(lines, index, |kind| kind == LineKind::File));
            }
            if setting.is_narrow && line.kind == LineKind::Hunk {
                let hunk = run(lines, index, |kind| {
                    matches!(kind, LineKind::File | LineKind::Hunk)
                });
                setting.depths = Depths::new(unit, shared_indent(hunk));
            }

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
                    self.push_code(index, &line.text, line.number, &mut setting);
                }
            }
        }
    }

    fn push_whole(&mut self, line: usize, text: &Line<'_>, number: Option<NonZeroUsize>) {
        self.rows.push(PageRow::Line(Part {
            line,
            text: 0..text.spans.iter().map(|span| span.content.len()).sum(),
            indent: 0,
            is_first: true,
            number,
        }));
    }

    /// Pushes the rows of a line of code. One that has to wrap keeps half the page's columns for its
    /// code, however deep it is.
    fn push_code(
        &mut self,
        line: usize,
        text: &Line<'_>,
        number: Option<NonZeroUsize>,
        setting: &mut Setting,
    ) {
        let text: String = text.spans.iter().map(|span| &*span.content).collect();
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
                line,
                text: start + row.start..start + row.end,
                indent: u16::try_from(indent).unwrap_or(u16::MAX),
                is_first,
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
    use agent_filetree::preview::{Highlighter, Patch};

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
