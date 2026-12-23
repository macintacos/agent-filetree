//! Which line of a view each row takes: one line a row, and after one of them a block of lines
//! that belong to it, such as a file's peek under its row.

/// Lines that belong to the row above them, which no cursor enters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Block {
    /// The row it lies under.
    pub row: usize,
    pub height: usize,
}

/// A view's rows, and the block under one of them if any. A view without one converts from its
/// row count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowLines {
    rows: usize,
    block: Option<Block>,
    /// Lines below the last row that hold nothing.
    blanks: usize,
}

/// What a line holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineAt {
    Row(usize),
    /// The block's line at this index.
    Block(usize),
}

impl From<usize> for RowLines {
    fn from(rows: usize) -> Self {
        Self::new(rows, None)
    }
}

impl RowLines {
    /// `rows` rows with `block` under one of them; a block under no row is dropped.
    pub fn new(rows: usize, block: Option<Block>) -> Self {
        Self {
            rows,
            block: block.filter(|block| block.row < rows),
            blanks: 0,
        }
    }

    pub(super) fn with_blanks(self, blanks: usize) -> Self {
        Self { blanks, ..self }
    }

    pub(super) fn rows(self) -> usize {
        self.rows
    }

    /// How many lines there are.
    pub fn len(self) -> usize {
        self.end() + self.blanks
    }

    /// The line after the last row and any block under it.
    fn end(self) -> usize {
        self.rows + self.block.map_or(0, |block| block.height)
    }

    /// The line `row` is on.
    pub fn line_of(self, row: usize) -> usize {
        match self.block {
            Some(block) if row > block.row => row + block.height,
            _ => row,
        }
    }

    /// The line after `row` and the block under it.
    pub(super) fn end_of(self, row: usize) -> usize {
        self.line_of(row + 1)
    }

    /// What `line` holds; `None` when it holds nothing.
    pub fn at(self, line: usize) -> Option<LineAt> {
        let at = match self.block {
            Some(block) if line > block.row + block.height => LineAt::Row(line - block.height),
            Some(block) if line > block.row => LineAt::Block(line - block.row - 1),
            _ => LineAt::Row(line),
        };

        (line < self.end()).then_some(at)
    }

    /// The first row on `line` or after it, or the last row when there is none.
    pub(super) fn row_from(self, line: usize) -> usize {
        match (self.at(line), self.block) {
            (Some(LineAt::Row(row)), _) => row,
            (Some(LineAt::Block(_)), Some(block)) => self.last_row().min(block.row + 1),
            _ => self.last_row(),
        }
    }

    /// The last row on `line` or before it.
    pub(super) fn row_to(self, line: usize) -> usize {
        match (self.at(line), self.block) {
            (Some(LineAt::Row(row)), _) => row,
            (Some(LineAt::Block(_)), Some(block)) => block.row,
            _ => self.last_row(),
        }
    }

    fn last_row(self) -> usize {
        self.rows.saturating_sub(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Five rows with two lines under row 1.
    fn blocked() -> RowLines {
        RowLines::new(5, Some(Block { row: 1, height: 2 }))
    }

    #[test]
    fn a_block_moves_the_rows_after_it_down() {
        let lines = blocked();

        let held: Vec<_> = (0..8).map(|line| lines.at(line)).collect();
        assert_eq!(
            held,
            [
                Some(LineAt::Row(0)),
                Some(LineAt::Row(1)),
                Some(LineAt::Block(0)),
                Some(LineAt::Block(1)),
                Some(LineAt::Row(2)),
                Some(LineAt::Row(3)),
                Some(LineAt::Row(4)),
                None,
            ]
        );
        for row in 0..5 {
            assert_eq!(lines.at(lines.line_of(row)), Some(LineAt::Row(row)));
        }
        assert_eq!(
            (lines.end_of(0), lines.end_of(1), lines.end_of(4)),
            (1, 4, 7)
        );
    }

    #[test]
    fn a_line_inside_the_block_belongs_to_the_rows_around_it() {
        let lines = blocked();

        assert_eq!((lines.row_to(3), lines.row_from(3)), (1, 2));
        assert_eq!((lines.row_to(4), lines.row_from(4)), (2, 2));
        assert_eq!((lines.row_to(99), lines.row_from(99)), (4, 4));
    }

    #[test]
    fn a_block_under_the_last_row_has_no_row_after_it() {
        let lines = RowLines::new(2, Some(Block { row: 1, height: 3 }));

        assert_eq!(lines.len(), 5);
        assert_eq!(lines.row_from(2), 1);
    }

    #[test]
    fn without_a_block_every_line_is_its_row() {
        for lines in [
            RowLines::from(3),
            RowLines::new(3, Some(Block { row: 3, height: 9 })),
        ] {
            assert_eq!(lines.len(), 3);
            assert_eq!(lines.at(2), Some(LineAt::Row(2)));
        }
        assert_eq!(RowLines::from(0).row_from(0), 0);
    }
}
