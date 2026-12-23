//! A scrolling region's or list's cursor and scroll position, which keep the cursor on screen
//! except after the wheel. Inspect never draws its cursor.

use std::num::NonZeroUsize;

/// Which way a scroll or page moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
}

/// The cursor's row, the first row shown, and how many rows show; every mutator takes the
/// row count and leaves the cursor on a row, and all but `wheel` and `keep` leave it on screen.
#[derive(Debug)]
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

    /// Records how many rows show, at least 1.
    pub(super) fn set_height(&mut self, height: usize, len: usize) {
        self.height = NonZeroUsize::new(height).unwrap_or(NonZeroUsize::MIN);
        self.clamp(len);
    }

    /// Puts the cursor on `row`, or the last row when `row` is past it.
    pub(super) fn move_to(&mut self, row: usize, len: usize) {
        self.is_wheeled = false;
        self.keep(row, len);
    }

    /// Records that the cursor's row is now `row` because the rows changed, scrolling to it
    /// unless the wheel left it off screen.
    pub(super) fn keep(&mut self, row: usize, len: usize) {
        self.cursor = row;
        self.clamp(len);
    }

    /// Puts the cursor on `row` with `context` rows shown above and below it, or as many as the
    /// rows and the height allow.
    pub(super) fn move_near(&mut self, row: usize, context: usize, len: usize) {
        let context = context.min((self.height.get() - 1) / 2);
        self.move_to(row.saturating_sub(context), len);
        self.move_to(row.saturating_add(context), len);
        self.move_to(row, len);
    }

    /// Scrolls up so that `row` shows too, as far as the cursor's row stays on screen, unless the
    /// wheel scrolled last.
    pub(super) fn lead_with(&mut self, row: usize) {
        if !self.is_wheeled {
            let least = (self.cursor + 1).saturating_sub(self.height.get());
            self.offset = self.offset.min(row).max(least);
        }
    }

    /// Scrolls `rows` rows, leaving the cursor where it is, on screen or not.
    pub(super) fn wheel(&mut self, direction: Direction, rows: usize, len: usize) {
        self.is_wheeled = true;
        self.offset = match direction {
            Direction::Down => self.offset.saturating_add(rows),
            Direction::Up => self.offset.saturating_sub(rows),
        };
        self.clamp(len);
    }

    /// Scrolls so that `row` shows on the view's line `line`, as far as the rows allow, leaving
    /// the cursor where it is.
    pub(super) fn hold(&mut self, row: usize, line: usize, len: usize) {
        self.offset = row.saturating_sub(line).min(max_offset(len, self.height));
        let shown = self.offset..self.offset + self.height.get();
        self.is_wheeled = !shown.contains(&self.cursor);
        self.clamp(len);
    }

    /// Scrolls `rows` rows, dragging the cursor only as far as it must to stay on screen.
    pub(super) fn scroll(&mut self, direction: Direction, rows: usize, len: usize) {
        self.is_wheeled = false;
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

    /// Moves both the cursor and the scroll position `rows` rows.
    pub(super) fn page(&mut self, direction: Direction, rows: usize, len: usize) {
        self.is_wheeled = false;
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
        self.is_wheeled = false;
        self.offset = self.cursor.saturating_sub(self.height.get() / 2);
        self.clamp(len);
    }

    /// Clamps the cursor to the rows, then scrolls the least needed to show it, unless the wheel
    /// left it off screen.
    fn clamp(&mut self, len: usize) {
        self.cursor = self.cursor.min(len.saturating_sub(1));
        if !self.is_wheeled {
            self.offset = self
                .offset
                .min(self.cursor)
                .max((self.cursor + 1).saturating_sub(self.height.get()));
        }
        self.offset = self.offset.min(max_offset(len, self.height));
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
}
