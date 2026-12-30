//! The rows of a review's diff: every changed file under a row that names it, one after another,
//! with each comment under the lines it is about.

use std::iter::Peekable;
use std::ops::Range;

use agent_filetree::preview::LineKind;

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
    /// These bytes of its text.
    Text(Range<usize>),
    /// The editor's keys.
    Keys,
}

/// A card and where it goes in its file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PlacedCard {
    /// The patch's line it goes under; `None` for the row that names the file.
    pub(super) under: Option<usize>,
    pub(super) card: Card,
    /// The byte ranges of its text's rows.
    pub(super) text: Vec<Range<usize>>,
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
        while let Some(PlacedCard { card, text, .. }) =
            cards.next_if(|placed| placed.under <= under)
        {
            let keys = (card == Card::Editor).then_some(CardPart::Keys);
            let parts = [CardPart::Title]
                .into_iter()
                .chain(text.into_iter().map(CardPart::Text))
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

/// The byte ranges of the rows `text` takes in `width` columns, at least one.
pub(super) fn text_rows(text: &str, width: usize) -> Vec<Range<usize>> {
    let mut start = 0;
    let mut rows = Vec::new();
    for paragraph in text.split('\n') {
        let wrapped = wrap(paragraph, width, width).into_iter();
        rows.extend(wrapped.map(|row| start + row.start..start + row.end));
        start += paragraph.len() + 1;
    }

    rows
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
            text: vec![0..4, 5..9],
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
                CardPart::Text(_) => 't',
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
}
