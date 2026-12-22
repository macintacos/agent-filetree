//! A scrolling region's cursor and scroll position: the tree's, the preview's and inspect's,
//! which keep the cursor on screen. Inspect never draws its cursor.

use std::num::NonZeroUsize;

/// Which way a scroll or page moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Direction {
    Up,
    Down,
}

/// The cursor's row, the first row shown, and how many rows show; every mutator takes the
/// row count and leaves the cursor on a row and on screen.
#[derive(Debug)]
pub(super) struct View {
    cursor: usize,
    offset: usize,
    height: NonZeroUsize,
}

impl View {
    pub(super) fn new() -> Self {
        Self {
            cursor: 0,
            offset: 0,
            height: NonZeroUsize::MIN,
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

    /// Records how many rows show, at least 1.
    pub(super) fn set_height(&mut self, height: usize, len: usize) {
        self.height = NonZeroUsize::new(height).unwrap_or(NonZeroUsize::MIN);
        self.clamp(len);
    }

    /// Puts the cursor on `row`, or the last row when `row` is past it.
    pub(super) fn move_to(&mut self, row: usize, len: usize) {
        self.cursor = row;
        self.clamp(len);
    }

    /// Scrolls `rows` rows, dragging the cursor only as far as it must to stay on screen.
    pub(super) fn scroll(&mut self, direction: Direction, rows: usize, len: usize) {
        match direction {
            Direction::Down => {
                self.offset = self
                    .offset
                    .saturating_add(rows)
                    .min(max_offset(len, self.height));
                self.cursor = self.cursor.max(self.offset);
            }
            Direction::Up => {
                self.offset = self.offset.saturating_sub(rows);
                self.cursor = self.cursor.min(self.offset + self.height.get() - 1);
            }
        }
        self.clamp(len);
    }

    /// Scrolls the least needed to show `row`, dragging the cursor only as far as it must to
    /// stay on screen.
    pub(super) fn show(&mut self, row: usize, len: usize) {
        let last_shown = self.offset + self.height.get() - 1;
        if row < self.offset {
            self.scroll(Direction::Up, self.offset - row, len);
        } else if row > last_shown {
            self.scroll(Direction::Down, row - last_shown, len);
        }
    }

    /// Moves both the cursor and the scroll position `rows` rows.
    pub(super) fn page(&mut self, direction: Direction, rows: usize, len: usize) {
        match direction {
            Direction::Down => {
                self.offset = self
                    .offset
                    .saturating_add(rows)
                    .min(max_offset(len, self.height));
                self.cursor = self.cursor.saturating_add(rows);
            }
            Direction::Up => {
                self.offset = self.offset.saturating_sub(rows);
                self.cursor = self.cursor.saturating_sub(rows);
            }
        }
        self.clamp(len);
    }

    /// Scrolls so the cursor sits in the middle row, as far as the rows allow.
    pub(super) fn center(&mut self, len: usize) {
        self.offset = self.cursor.saturating_sub(self.height.get() / 2);
        self.clamp(len);
    }

    /// Clamps the cursor to the rows, then scrolls the least needed to show it.
    fn clamp(&mut self, len: usize) {
        self.cursor = self.cursor.min(len.saturating_sub(1));
        self.offset = self
            .offset
            .min(self.cursor)
            .max((self.cursor + 1).saturating_sub(self.height.get()))
            .min(max_offset(len, self.height));
    }
}

/// The largest offset that leaves no blank space below the last row.
fn max_offset(len: usize, height: NonZeroUsize) -> usize {
    len.saturating_sub(height.get())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrolling_up_drags_the_cursor_onto_the_last_shown_row() {
        let mut view = View::new();
        view.set_height(3, 10);
        view.move_to(9, 10);

        view.scroll(Direction::Up, 4, 10);

        assert_eq!((view.offset(), view.cursor()), (3, 5));
    }

    #[test]
    fn showing_a_row_below_scrolls_the_least_and_drags_the_cursor() {
        let mut view = View::new();
        view.set_height(3, 10);

        view.show(5, 10);

        assert_eq!((view.offset(), view.cursor()), (3, 3));
    }

    #[test]
    fn showing_a_row_above_scrolls_up_to_it_and_drags_the_cursor() {
        let mut view = View::new();
        view.set_height(3, 10);
        view.move_to(9, 10);

        view.show(2, 10);

        assert_eq!((view.offset(), view.cursor()), (2, 4));
    }

    #[test]
    fn showing_a_shown_row_changes_nothing() {
        let mut view = View::new();
        view.set_height(3, 10);
        view.move_to(4, 10);

        view.show(3, 10);

        assert_eq!((view.offset(), view.cursor()), (2, 4));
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
}
