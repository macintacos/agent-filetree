//! A scrolling region's or list's cursor and scroll position, which keep the cursor on screen
//! except after the wheel.

use std::num::NonZeroUsize;

use super::row_lines::RowLines;

/// Which way a scroll or page moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
}

/// The cursor's row, the first line shown, and how many lines show; every mutator takes the
/// rows' [`RowLines`] and leaves the cursor on a row, and all but `wheel` and `keep` leave it on
/// screen, with the block under it.
#[derive(Debug, Clone)]
pub(super) struct View {
    cursor: usize,
    offset: usize,
    height: NonZeroUsize,
    /// Whether the wheel scrolled since the cursor last moved, so the cursor may be off screen.
    is_wheeled: bool,
}

impl View {
    pub(super) fn new() -> Self {
        Self {
            cursor: 0,
            offset: 0,
            height: NonZeroUsize::MIN,
            is_wheeled: false,
        }
    }

    pub(super) fn cursor(&self) -> usize {
        self.cursor
    }

    pub(super) fn offset(&self) -> usize {
        self.offset
    }

    pub(super) fn height(&self) -> NonZeroUsize {
        self.height
    }

    pub(super) fn is_wheeled(&self) -> bool {
        self.is_wheeled
    }

    /// Records how many lines show, at least 1.
    pub(super) fn set_height(&mut self, height: usize, lines: impl Into<RowLines>) {
        self.height = NonZeroUsize::new(height).unwrap_or(NonZeroUsize::MIN);
        self.clamp(lines.into());
    }

    /// Puts the cursor on `row`, or the last row when `row` is past it.
    pub(super) fn move_to(&mut self, row: usize, lines: impl Into<RowLines>) {
        self.is_wheeled = false;
        self.keep(row, lines);
    }

    /// Records that the cursor's row is now `row` because the rows changed, scrolling to it
    /// unless the wheel left it off screen.
    pub(super) fn keep(&mut self, row: usize, lines: impl Into<RowLines>) {
        self.cursor = row;
        self.clamp(lines.into());
    }

    /// Puts the cursor on `row` with `context` rows shown above and below it, or as many as the
    /// rows and the height allow.
    pub(super) fn move_near(&mut self, row: usize, context: usize, lines: impl Into<RowLines>) {
        let lines = lines.into();
        let context = context.min((self.height.get() - 1) / 2);
        self.move_to(row.saturating_sub(context), lines);
        self.move_to(row.saturating_add(context), lines);
        self.move_to(row, lines);
    }

    /// Scrolls up so that `row` shows too, as far as the cursor's row stays on screen, unless the
    /// wheel scrolled last.
    pub(super) fn lead_with(&mut self, row: usize, lines: impl Into<RowLines>) {
        if !self.is_wheeled {
            let lines = lines.into();
            let least = lines.end_of(self.cursor).saturating_sub(self.height.get());
            self.offset = self.offset.min(lines.line_of(row)).max(least);
        }
    }

    /// Scrolls `count` lines, leaving the cursor where it is, on screen or not.
    pub(super) fn wheel(&mut self, direction: Direction, count: usize, lines: impl Into<RowLines>) {
        self.is_wheeled = true;
        self.offset = match direction {
            Direction::Down => self.offset.saturating_add(count),
            Direction::Up => self.offset.saturating_sub(count),
        };
        self.clamp(lines.into());
    }

    /// Scrolls so that `row` shows on the view's line `line`, as far as the lines allow, leaving
    /// the cursor where it is.
    pub(super) fn hold(&mut self, row: usize, line: usize, lines: impl Into<RowLines>) {
        let lines = lines.into();
        self.offset = lines
            .line_of(row)
            .saturating_sub(line)
            .min(max_offset(lines, self.height));
        let shown = self.offset..self.offset + self.height.get();
        self.is_wheeled = !shown.contains(&lines.line_of(self.cursor));
        self.clamp(lines);
    }

    /// Scrolls `count` lines, dragging the cursor only as far as it must to stay on screen.
    pub(super) fn scroll(
        &mut self,
        direction: Direction,
        count: usize,
        lines: impl Into<RowLines>,
    ) {
        let lines = lines.into();
        self.is_wheeled = false;
        match direction {
            Direction::Down => {
                self.offset = self
                    .offset
                    .saturating_add(count)
                    .min(max_offset(lines, self.height));
                self.cursor = self.cursor.max(lines.row_from(self.offset));
            }
            Direction::Up => {
                self.offset = self.offset.saturating_sub(count);
                let end = self.offset + self.height.get();
                if lines.end_of(self.cursor) > end {
                    self.cursor = last_whole_row(lines, end);
                }
            }
        }
        self.clamp(lines);
    }

    /// Moves both the cursor and the scroll position `count` lines.
    pub(super) fn page(&mut self, direction: Direction, count: usize, lines: impl Into<RowLines>) {
        let lines = lines.into();
        let line = lines.line_of(self.cursor);
        self.is_wheeled = false;
        match direction {
            Direction::Down => {
                self.offset = self
                    .offset
                    .saturating_add(count)
                    .min(max_offset(lines, self.height));
                self.cursor = lines.row_from(line.saturating_add(count));
            }
            Direction::Up => {
                self.offset = self.offset.saturating_sub(count);
                self.cursor = lines.row_to(line.saturating_sub(count));
            }
        }
        self.clamp(lines);
    }

    /// Scrolls so the cursor sits in the middle line, as far as the lines allow.
    pub(super) fn center(&mut self, lines: impl Into<RowLines>) {
        let lines = lines.into();
        self.is_wheeled = false;
        self.offset = lines
            .line_of(self.cursor)
            .saturating_sub(self.height.get() / 2);
        self.clamp(lines);
    }

    /// Clamps the cursor to the rows, then scrolls the least needed to show it and the block under
    /// it, unless the wheel left it off screen.
    fn clamp(&mut self, lines: RowLines) {
        self.cursor = self.cursor.min(lines.rows().saturating_sub(1));
        if !self.is_wheeled {
            let least = lines.end_of(self.cursor).saturating_sub(self.height.get());
            // The row wins in a view too short for both.
            self.offset = self.offset.max(least).min(lines.line_of(self.cursor));
        }
        self.offset = self.offset.min(max_offset(lines, self.height));
    }
}

/// The largest offset that leaves no blank space below the last line.
fn max_offset(lines: RowLines, height: NonZeroUsize) -> usize {
    lines.len().saturating_sub(height.get())
}

/// The last row that ends by the line `end` with the block under it, or the first row.
fn last_whole_row(lines: RowLines, end: usize) -> usize {
    let row = lines.row_to(end.saturating_sub(1));

    if lines.end_of(row) > end {
        row.saturating_sub(1)
    } else {
        row
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::row_lines::Block;

    #[test]
    fn scrolling_up_drags_the_cursor_onto_the_last_shown_row() {
        let mut view = View::new();
        view.set_height(3, 10);
        view.move_to(9, 10);

        view.scroll(Direction::Up, 4, 10);

        assert_eq!((view.offset(), view.cursor()), (3, 5));
    }

    #[test]
    fn the_wheel_leaves_the_cursor_until_it_moves() {
        let mut view = View::new();
        view.set_height(3, 10);
        view.move_to(1, 10);

        view.wheel(Direction::Down, 4, 10);
        view.set_height(3, 10);
        assert_eq!((view.offset(), view.cursor()), (4, 1));

        view.move_to(2, 10);
        assert_eq!((view.offset(), view.cursor()), (2, 2));
    }

    #[test]
    fn the_wheel_stops_at_either_end() {
        let mut view = View::new();
        view.set_height(3, 10);

        view.wheel(Direction::Down, 99, 10);
        assert_eq!(view.offset(), 7);

        view.wheel(Direction::Up, 99, 10);
        assert_eq!(view.offset(), 0);
    }

    #[test]
    fn rows_that_change_leave_a_wheeled_view_where_it_is() {
        let mut view = View::new();
        view.set_height(3, 10);
        view.wheel(Direction::Down, 5, 10);

        view.keep(1, 12);

        assert_eq!((view.offset(), view.cursor()), (5, 1));
    }

    #[test]
    fn holding_a_row_on_its_line_scrolls_and_leaves_the_cursor() {
        let mut view = View::new();
        view.set_height(3, 20);
        view.move_to(4, 20);

        view.hold(6, 1, 20);
        assert_eq!((view.offset(), view.cursor()), (5, 4));

        view.hold(5, 1, 20);
        view.set_height(2, 20);
        assert_eq!((view.offset(), view.cursor()), (4, 4));
    }

    #[test]
    fn moving_near_a_row_leaves_context_on_both_sides() {
        for (from, row, offset) in [(0, 12, 5), (15, 4, 2), (15, 0, 0), (0, 19, 10), (5, 7, 0)] {
            let mut view = View::new();
            view.set_height(10, 20);
            view.move_to(from, 20);

            view.move_near(row, 2, 20);

            assert_eq!(
                (view.offset(), view.cursor()),
                (offset, row),
                "{from} to {row}"
            );
        }
    }

    #[test]
    fn context_gives_way_in_a_view_too_short_for_it() {
        let mut view = View::new();
        view.set_height(3, 20);

        view.move_near(10, 2, 20);

        assert_eq!((view.offset(), view.cursor()), (9, 10));
    }

    #[test]
    fn centering_puts_the_cursor_mid_view() {
        let mut view = View::new();
        view.set_height(10, 100);

        for (cursor, offset) in [(49, 44), (2, 0), (98, 90)] {
            view.move_to(cursor, 100);
            view.center(100);

            assert_eq!(view.offset(), offset, "cursor {cursor}");
        }
    }

    #[test]
    fn an_empty_view_keeps_the_cursor_and_offset_at_zero() {
        let mut view = View::new();
        view.set_height(0, 0);

        view.page(Direction::Down, 5, 0);

        assert_eq!(
            (view.offset(), view.cursor(), view.height().get()),
            (0, 0, 1)
        );
    }

    /// Ten rows with four lines under row 3, in a view of eight lines with the cursor on row 3.
    fn over_a_block() -> (View, RowLines) {
        let lines = RowLines::new(10, Some(Block { row: 3, height: 4 }));
        let mut view = View::new();
        view.set_height(8, lines);
        view.move_to(3, lines);
        (view, lines)
    }

    #[test]
    fn a_block_that_opens_in_view_moves_nothing_above_it() {
        let (view, _) = over_a_block();

        assert_eq!((view.offset(), view.cursor()), (0, 3));
    }

    #[test]
    fn a_block_that_would_not_fit_scrolls_the_least_that_shows_it() {
        let mut view = View::new();
        view.set_height(8, 10);
        view.move_to(6, 10);

        view.keep(6, RowLines::new(10, Some(Block { row: 6, height: 4 })));

        assert_eq!(view.offset(), 3, "rows 3 to 6, then the block's four lines");
    }

    #[test]
    fn a_block_taller_than_the_view_keeps_its_row_in_view() {
        let mut view = View::new();
        view.set_height(3, 10);

        view.move_to(6, RowLines::new(10, Some(Block { row: 6, height: 4 })));

        assert_eq!(view.offset(), 6);
    }

    #[test]
    fn the_cursor_steps_over_a_block() {
        let (mut view, lines) = over_a_block();

        view.page(Direction::Down, 2, lines);
        assert_eq!(view.cursor(), 4);

        view.page(Direction::Up, 2, lines);
        assert_eq!(view.cursor(), 3);
    }

    #[test]
    fn scrolling_past_a_block_takes_the_cursor_off_its_row() {
        let (mut view, lines) = over_a_block();

        view.scroll(Direction::Down, 5, lines);
        assert_eq!((view.offset(), view.cursor()), (5, 4), "past the row");

        view.move_to(3, lines);
        view.scroll(Direction::Down, 3, lines);
        view.scroll(Direction::Down, 1, lines);
        view.move_to(9, lines);
        view.scroll(Direction::Up, 9, lines);
        assert_eq!((view.offset(), view.cursor()), (0, 3), "it fits whole");

        view.set_height(7, lines);
        view.scroll(Direction::Up, 1, lines);
        assert_eq!((view.offset(), view.cursor()), (0, 2), "cut off below");
    }

    #[test]
    fn holding_a_row_counts_the_block_above_it() {
        let (mut view, lines) = over_a_block();

        view.move_to(5, lines);
        view.hold(5, 4, lines);

        assert_eq!((view.offset(), view.cursor()), (5, 5));
    }
}
