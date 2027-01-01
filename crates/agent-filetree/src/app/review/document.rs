//! The rows of a review's diff: every changed file under a row that names it, one after another,
//! with each comment under the lines it is about.

use std::iter::Peekable;
use std::ops::Range;

use agent_filetree::preview::{LineKind, TAB_WIDTH};
use ratatui::style::Style;
use ratatui::text::Span;

use crate::app::page::{PageRow, Part};
use crate::app::wrap::wrap;

/// One row of the diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocRow {
    /// The index of its file.
    pub file: usize,
    pub kind: DocRowKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocRowKind {
    Blank,
    /// Names the file. Its diff follows while the file is open.
    Name,
    /// Says that an open file has no lines to show.
    Bare,
    /// A part of a line of the file's patch.
    Line(Part),
    Card {
        card: Card,
        part: CardPart,
    },
}

/// What stands on a ground of its own between the lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Card {
    /// The comment of this ID.
    Comment(u64),
    /// The box a comment is typed in.
    Editor,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardPart {
    /// Says which lines it is about.
    Title,
    /// The types the editor's comment can have.
    Kinds,
    /// These bytes of its words.
    Words(Range<usize>),
    /// Says that it suggests the code below.
    Suggests,
    /// These bytes of the code it suggests.
    Code(Range<usize>),
    /// The editor's keys.
    Keys,
}

/// A text of the box a comment is typed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BoxPart {
    Words,
    /// The code it suggests.
    Code,
}

/// A card and where it goes in its file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PlacedCard {
    /// The patch's line it goes under; `None` for the row that names the file.
    pub(super) under: Option<usize>,
    pub(super) card: Card,
    /// The byte ranges of its words' rows.
    pub(super) words: Vec<Range<usize>>,
    /// Those of the code it suggests, if it does; none to delete the lines.
    pub(super) code: Option<Vec<Range<usize>>>,
}

/// What the diff shows of one file.
#[derive(Debug)]
pub(super) struct FileRows<'a> {
    pub(super) rows: &'a [PageRow],
    /// Which of `rows` start a change.
    pub(super) changes: &'a [usize],
    pub(super) is_open: bool,
    /// Ordered by where they go.
    pub(super) cards: Vec<PlacedCard>,
}

/// What the cursor can be on, which holds while the rows change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Spot {
    /// The row that names the file at this index.
    Name(usize),
    /// A line of code, by its file's index and its own in that file's patch.
    Line {
        file: usize,
        line: usize,
    },
    Comment(u64),
}

#[derive(Debug, Default)]
pub(super) struct Document {
    rows: Vec<DocRow>,
    /// The rows the cursor can be on: the first of each spot.
    stops: Vec<usize>,
    /// The row that names each file.
    names: Vec<usize>,
    /// The rows that start a change.
    changes: Vec<usize>,
}

impl Document {
    // shortcut: every file's rows are built again whenever one card changes, about 5 ms for 100,000
    // rows; keep them by file if larger branches turn up.
    pub(super) fn new<'a>(files: impl IntoIterator<Item = FileRows<'a>>) -> Self {
        let mut document = Self::default();
        for (index, file) in files.into_iter().enumerate() {
            document.push_file(index, file);
        }
        document.stops = (0..document.rows.len())
            .filter(|&row| document.spot_starting(row).is_some())
            .collect();

        document
    }

    fn push_file(&mut self, file: usize, shown: FileRows<'_>) {
        if file > 0 {
            self.push(file, DocRowKind::Blank);
        }
        self.names.push(self.rows.len());
        self.push(file, DocRowKind::Name);

        let mut cards = shown.cards.into_iter().peekable();
        self.push_cards(file, &mut cards, None);
        if !shown.is_open {
            return;
        }
        if shown.rows.is_empty() {
            self.push(file, DocRowKind::Bare);
            return;
        }

        self.push(file, DocRowKind::Blank);
        let mut changes = shown.changes.iter().peekable();
        for (index, row) in shown.rows.iter().enumerate() {
            if changes.next_if_eq(&&index).is_some() {
                self.changes.push(self.rows.len());
            }
            let PageRow::Line(part) = row else {
                self.push(file, DocRowKind::Blank);
                continue;
            };
            self.push(file, DocRowKind::Line(part.clone()));
            let runs_on = matches!(
                shown.rows.get(index + 1),
                Some(PageRow::Line(next)) if next.line == part.line
            );
            if !runs_on {
                self.push_cards(file, &mut cards, Some(part.line));
            }
        }
    }

    /// Pushes the next of `cards` for as long as they go `under` this line.
    fn push_cards(
        &mut self,
        file: usize,
        cards: &mut Peekable<impl Iterator<Item = PlacedCard>>,
        under: Option<usize>,
    ) {
        while let Some(PlacedCard {
            card, words, code, ..
        }) = cards.next_if(|placed| placed.under <= under)
        {
            let of_editor = |part| (card == Card::Editor).then_some(part);
            let [kinds, keys] = [CardPart::Kinds, CardPart::Keys].map(of_editor);
            let suggests = code.is_some().then_some(CardPart::Suggests);
            let parts = [CardPart::Title]
                .into_iter()
                .chain(kinds)
                .chain(words.into_iter().map(CardPart::Words))
                .chain(suggests)
                .chain(code.into_iter().flatten().map(CardPart::Code))
                .chain(keys);
            for part in parts {
                self.push(file, DocRowKind::Card { card, part });
            }
        }
    }

    fn push(&mut self, file: usize, kind: DocRowKind) {
        self.rows.push(DocRow { file, kind });
    }

    pub(super) fn rows(&self) -> &[DocRow] {
        &self.rows
    }

    pub(super) fn stops(&self) -> &[usize] {
        &self.stops
    }

    pub(super) fn names(&self) -> &[usize] {
        &self.names
    }

    pub(super) fn changes(&self) -> &[usize] {
        &self.changes
    }

    /// The stops of `file` that are lines of code.
    pub(super) fn code_stops(&self, file: usize) -> Vec<usize> {
        let stops = self.stops.iter().copied();
        stops
            .filter(
                |&row| matches!(self.spot_at(row), Some(Spot::Line { file: of, .. }) if of == file),
            )
            .collect()
    }

    /// The rows of `file`, from the one that names it.
    pub(super) fn rows_of(&self, file: usize) -> Range<usize> {
        let start = self.names.get(file).copied().unwrap_or(self.rows.len());
        let end = self.names.get(file + 1).map_or(self.rows.len(), |next| {
            // The blank row above the next name.
            next - 1
        });

        start..end
    }

    /// What is on `row`, whichever of its rows that is.
    pub(super) fn spot_at(&self, row: usize) -> Option<Spot> {
        let DocRow { file, kind } = self.rows.get(row)?;
        match kind {
            DocRowKind::Name => Some(Spot::Name(*file)),
            DocRowKind::Line(part) if is_code(part.kind) => Some(Spot::Line {
                file: *file,
                line: part.line,
            }),
            DocRowKind::Card {
                card: Card::Comment(id),
                ..
            } => Some(Spot::Comment(*id)),
            _ => None,
        }
    }

    /// What starts on `row`.
    fn spot_starting(&self, row: usize) -> Option<Spot> {
        let is_first = match &self.rows.get(row)?.kind {
            DocRowKind::Name => true,
            DocRowKind::Line(part) => part.is_first,
            DocRowKind::Card { part, .. } => *part == CardPart::Title,
            DocRowKind::Blank | DocRowKind::Bare => false,
        };

        self.spot_at(row).filter(|_| is_first)
    }

    /// The first row of `spot`; `None` when it doesn't show.
    pub(super) fn row_of(&self, spot: Spot) -> Option<usize> {
        let within = match spot {
            Spot::Name(file) => return self.names.get(file).copied(),
            Spot::Line { file, .. } => self.rows_of(file),
            Spot::Comment(_) => 0..self.rows.len(),
        };

        within
            .into_iter()
            .find(|&row| self.spot_starting(row) == Some(spot))
    }

    /// The rows of whatever `row` is a part of.
    pub(super) fn block_at(&self, row: usize) -> Range<usize> {
        let Some(spot) = self.spot_at(row) else {
            return row..row + 1;
        };
        let is_same = |at: &usize| self.spot_at(*at) == Some(spot);
        let above = (0..row).rev().take_while(is_same).count();
        let from_row = (row..self.rows.len()).take_while(is_same).count();

        row - above..row + from_row
    }

    /// The rows of the box a comment is typed in, while it shows.
    pub(super) fn editor_rows(&self) -> Option<Range<usize>> {
        let is_editor = |row: &DocRow| {
            matches!(
                row.kind,
                DocRowKind::Card {
                    card: Card::Editor,
                    ..
                }
            )
        };
        let start = self.rows.iter().position(is_editor)?;
        let len = self.rows[start..]
            .iter()
            .take_while(|row| is_editor(row))
            .count();

        Some(start..start + len)
    }

    /// The first row of `part` of the box a comment is typed in, while it shows. Code that deletes the
    /// lines has no row of its own, so it gets the one that says so.
    pub(super) fn editor_row(&self, part: BoxPart) -> Option<usize> {
        let first = |is_wanted: fn(&CardPart) -> bool| {
            self.editor_rows()?.find(|&row| {
                matches!(&self.rows[row].kind, DocRowKind::Card { part, .. } if is_wanted(part))
            })
        };

        match part {
            BoxPart::Words => first(|it| matches!(it, CardPart::Words(_))),
            BoxPart::Code => first(|it| matches!(it, CardPart::Code(_)))
                .or_else(|| first(|it| *it == CardPart::Suggests)),
        }
    }

    /// The first row of the line of `file` numbered `number`, or of the one nearest it.
    pub(super) fn row_numbered(&self, file: usize, number: usize) -> Option<usize> {
        self.rows_of(file)
            .filter_map(|row| match &self.rows[row].kind {
                DocRowKind::Line(part) if part.is_first && is_code(part.kind) => {
                    let distance = part.number?.get().abs_diff(number);
                    Some((row, (distance, part.kind == LineKind::Removed)))
                }
                _ => None,
            })
            .min_by_key(|&(_, rank)| rank)
            .map(|(row, _)| row)
    }
}

/// Whether a line of a patch is one of the file's, now or before the change.
pub(super) fn is_code(kind: LineKind) -> bool {
    matches!(
        kind,
        LineKind::Context | LineKind::Added | LineKind::Removed
    )
}

/// A line of a text as it is drawn: a tab as spaces to its next stop, as the diff draws one, and any
/// other control character as a sign.
#[derive(Debug)]
struct DrawnLine {
    text: String,
    /// For each byte of `text`, where in the line the character it draws starts; then the line's end.
    sources: Vec<usize>,
}

impl DrawnLine {
    fn new(line: &str) -> Self {
        let mut text = String::with_capacity(line.len());
        let mut sources = Vec::with_capacity(line.len() + 1);
        let mut column = 0;

        for (at, c) in line.char_indices() {
            let width = match c {
                '\t' => TAB_WIDTH - column % TAB_WIDTH,
                _ => 1,
            };
            match c {
                '\t' => text.extend(std::iter::repeat_n(' ', width)),
                _ if c.is_control() => text.push(char::REPLACEMENT_CHARACTER),
                _ => text.push(c),
            }
            column += width;
            sources.resize(text.len(), at);
        }
        sources.push(line.len());

        Self { text, sources }
    }

    /// Where `text` draws the character that starts at the byte `at` of the line.
    fn drawn_at(&self, at: usize) -> usize {
        self.sources.partition_point(|source| *source < at)
    }
}

/// The byte ranges of the rows `text` takes in `width` columns, at least one.
pub(super) fn text_rows(text: &str, width: usize) -> Vec<Range<usize>> {
    let mut start = 0;
    let mut rows = Vec::new();
    for paragraph in text.split('\n') {
        let line = DrawnLine::new(paragraph);
        let wrapped = wrap(&line.text, width, width).into_iter();
        rows.extend(
            wrapped.map(|row| start + line.sources[row.start]..start + line.sources[row.end]),
        );
        start += paragraph.len() + 1;
    }

    rows
}

/// What the bytes of `text` in `row`, all of one line, draw.
pub(super) fn drawn_row(text: &str, row: &Range<usize>) -> String {
    let start = line_start(text, row.start);
    let line = DrawnLine::new(&text[start..row.end]);

    line.text[line.drawn_at(row.start - start)..].to_owned()
}

/// The byte of `text` that is drawn at `column` of `row`, or the row's end.
pub(super) fn byte_at(text: &str, row: &Range<usize>, column: usize) -> usize {
    let start = line_start(text, row.start);
    let line = DrawnLine::new(&text[start..row.end]);
    let drawn = line.drawn_at(row.start - start);

    start + line.sources[drawn + bytes_before(&line.text[drawn..], column)]
}

/// Where the line of `text` that the byte `at` is in starts.
pub(super) fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |newline| newline + 1)
}

/// How many bytes of `row` come before its `column`, or all of them.
fn bytes_before(row: &str, column: usize) -> usize {
    let mut len = 0;
    for grapheme in graphemes(row) {
        if Span::raw(&row[..len + grapheme]).width() > column {
            break;
        }
        len += grapheme;
    }

    len
}

/// The lengths of the graphemes of `text`, less those that are control characters.
pub(super) fn graphemes(text: &str) -> impl Iterator<Item = usize> {
    let span = Span::raw(text);
    let lengths: Vec<usize> = span
        .styled_graphemes(Style::new())
        .map(|grapheme| grapheme.symbol.len())
        .collect();

    lengths.into_iter()
}

#[cfg(test)]
mod tests {
    use agent_filetree::preview::PatchLine;

    use super::*;
    use crate::app::page::{patch_rows, shared_gutter};
    use crate::test_fs::patch_line;

    /// Two hunks: a line at 1 stays, 2 is new, and 40 lost the line above it.
    fn patch() -> Vec<PatchLine> {
        vec![
            patch_line(LineKind::Hunk, 1, ""),
            patch_line(LineKind::Context, 1, "one"),
            patch_line(LineKind::Added, 2, "two"),
            patch_line(LineKind::Hunk, 40, "fn main"),
            patch_line(LineKind::Removed, 40, "gone"),
            patch_line(LineKind::Context, 40, "forty"),
        ]
    }

    fn comment(id: u64, under: Option<usize>) -> PlacedCard {
        PlacedCard {
            under,
            card: Card::Comment(id),
            words: vec![0..4, 5..9],
            code: None,
        }
    }

    /// Two files with the same patch, the first with `cards`, the second open or not.
    fn document(cards: Vec<PlacedCard>, is_second_open: bool) -> Document {
        let patch = patch();
        let gutter = shared_gutter([&patch[..]], 80);
        let (rows, changes) = patch_rows(&patch, gutter, 80);
        let file = |cards, is_open| FileRows {
            rows: &rows,
            changes: &changes,
            is_open,
            cards,
        };

        Document::new([file(cards, true), file(Vec::new(), is_second_open)])
    }

    /// One letter for each row.
    fn drawn(document: &Document) -> String {
        let letter = |row: &DocRow| match &row.kind {
            DocRowKind::Blank => '.',
            DocRowKind::Name => 'N',
            DocRowKind::Bare => '0',
            DocRowKind::Line(part) => match part.kind {
                LineKind::Hunk => '@',
                LineKind::Added => '+',
                LineKind::Removed => '-',
                _ => ' ',
            },
            DocRowKind::Card { part, .. } => match part {
                CardPart::Title => 'T',
                CardPart::Kinds => 'K',
                CardPart::Words(_) => 't',
                CardPart::Suggests => 's',
                CardPart::Code(_) => 'c',
                CardPart::Keys => 'k',
            },
        };

        document.rows.iter().map(letter).collect()
    }

    #[test]
    fn each_file_is_named_and_a_closed_one_only_named() {
        assert_eq!(drawn(&document(Vec::new(), true)), "N. +.@- .N. +.@- ");
        assert_eq!(drawn(&document(Vec::new(), false)), "N. +.@- .N");
    }

    #[test]
    fn a_comment_stands_under_its_last_line_or_the_files_name() {
        let cards = vec![comment(1, None), comment(2, Some(2)), comment(3, Some(5))];
        assert_eq!(drawn(&document(cards, false)), "NTtt. +Ttt.@- Ttt.N");
    }

    #[test]
    fn a_card_has_its_words_above_the_code_it_suggests() {
        let suggesting = |card| PlacedCard {
            under: Some(2),
            card,
            words: text_rows("Why?", 8),
            code: Some(text_rows("a;\nb;", 8)),
        };
        let at_rest = document(vec![suggesting(Card::Comment(7))], false);
        assert_eq!(drawn(&at_rest), "N. +Ttscc.@- .N");

        let typed = document(vec![suggesting(Card::Editor)], false);
        assert_eq!(drawn(&typed), "N. +TKtscck.@- .N");
        assert_eq!(typed.editor_row(BoxPart::Words), Some(6));
        assert_eq!(typed.editor_row(BoxPart::Code), Some(8));
    }

    #[test]
    fn a_file_without_lines_says_so() {
        let bare = FileRows {
            rows: &[],
            changes: &[],
            is_open: true,
            cards: Vec::new(),
        };
        assert_eq!(drawn(&Document::new([bare])), "N0");
    }

    #[test]
    fn the_cursor_stops_on_names_lines_and_comments() {
        let document = document(vec![comment(7, Some(2))], false);
        let spots: Vec<_> = document
            .stops()
            .iter()
            .filter_map(|&row| document.spot_at(row))
            .collect();

        let line = |line| Spot::Line { file: 0, line };
        assert_eq!(
            spots,
            [
                Spot::Name(0),
                line(1),
                line(2),
                Spot::Comment(7),
                line(4),
                line(5),
                Spot::Name(1),
            ]
        );
        for spot in spots {
            let row = document.row_of(spot).unwrap();
            assert_eq!(document.spot_at(row), Some(spot));
        }
    }

    #[test]
    fn a_change_starts_where_its_hunks_first_changed_line_is() {
        let document = document(vec![comment(7, Some(2))], true);
        let spots: Vec<_> = document
            .changes()
            .iter()
            .filter_map(|&row| document.spot_at(row))
            .collect();

        let line = |file, line| Spot::Line { file, line };
        assert_eq!(spots, [line(0, 2), line(0, 4), line(1, 2), line(1, 4)]);
    }

    #[test]
    fn a_comments_rows_are_one_block() {
        let document = document(vec![comment(7, Some(2))], false);
        let title = document.row_of(Spot::Comment(7)).unwrap();
        for row in title..title + 3 {
            assert_eq!(document.block_at(row), title..title + 3);
        }
    }

    #[test]
    fn a_number_finds_the_line_the_file_has_now() {
        let document = document(Vec::new(), true);
        for (file, number, line) in [(0, 2, 2), (0, 40, 5), (1, 1, 1), (1, 900, 5)] {
            let row = document.row_numbered(file, number).unwrap();
            assert_eq!(document.spot_at(row), Some(Spot::Line { file, line }));
        }
    }

    #[test]
    fn text_wraps_by_paragraph() {
        let text = "keep the lock out\n\nof here";
        let rows: Vec<&str> = text_rows(text, 8)
            .into_iter()
            .map(|row| &text[row])
            .collect();
        assert_eq!(rows, ["keep the", "lock out", "", "of here"]);
    }

    #[test]
    fn a_tab_takes_the_columns_to_its_next_stop() {
        let text = "x\n\tab\tc\x1b\td";
        let drawn: Vec<_> = text_rows(text, 10)
            .iter()
            .map(|row| drawn_row(text, row))
            .collect();
        assert_eq!(drawn, ["x", "    ab  c\u{fffd}", "d"]);

        let row = 2..6;
        for (column, at) in [(0, 2), (3, 2), (4, 3), (6, 5), (7, 5), (8, 6), (99, 6)] {
            assert_eq!(byte_at(text, &row, column), at, "column {column}");
        }
    }
}
