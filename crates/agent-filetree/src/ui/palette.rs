//! The palette widget: a filter line over a list of results with a cursor.

use agent_filetree::theme::{Ground, Shades};
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::Line;
use ratatui::widgets::{Clear, Widget};

use crate::ui::ground;
use crate::ui::search::PromptLine;

/// The shortest palette that keeps a blank row under its filter line without being asked to.
const ROOMY: u16 = 17;

/// A filter line, then lines with a cursor.
#[derive(Debug)]
pub(super) struct Palette<'a> {
    pub filter: PromptLine<'a>,
    /// Only the lines on screen.
    pub lines: Vec<Line<'static>>,
    /// The cursor's index into `lines`.
    pub cursor: Option<usize>,
    /// The index into `lines` of the one under the pointer, and what it lies on.
    pub lit: Option<(usize, Ground)>,
    /// Drawn on the line after the last one.
    pub notice: Option<Line<'static>>,
    /// What the cursor's line draws on; `None` draws it in reverse video.
    pub shades: Shades,
    pub cursor_ground: Ground,
}

/// Where a palette's filter line and its results go.
#[derive(Clone, Copy, Debug)]
pub(super) struct Areas {
    /// Everything the palette covers, blank rows included.
    pub whole: Rect,
    pub filter: Rect,
    pub list: Rect,
}

/// Splits `area`, with `gap` blank rows above and below the filter, unless they and the filter
/// would leave no row for a result and one for a notice. A roomy `area` always has one below.
pub(super) fn areas(area: Rect, gap: u16) -> Areas {
    let above = if area.height > 2 * gap + 2 { gap } else { 0 };
    let below = if area.height >= ROOMY {
        above.max(1)
    } else {
        above
    };
    let [_, filter, _, list] = Layout::vertical([
        Constraint::Length(above),
        Constraint::Length(1),
        Constraint::Length(below),
        Constraint::Fill(1),
    ])
    .areas(area);

    Areas {
        whole: area,
        filter,
        list,
    }
}

impl Areas {
    /// These while there is nothing to list: what lies under the filter line stays, but for a
    /// notice on the row after it.
    pub(super) fn without_list(self) -> Self {
        let below = self.filter.bottom();
        let whole = Rect {
            height: below - self.whole.y,
            ..self.whole
        };
        let list = Rect {
            y: below,
            height: (self.whole.bottom() - below).min(1),
            ..self.whole
        };

        Self {
            whole,
            list,
            ..self
        }
    }
}

impl Palette<'_> {
    /// Draws the filter, then the lines and the notice under them.
    pub(super) fn render(self, areas: Areas, buf: &mut Buffer) {
        Clear.render(areas.whole, buf);
        self.filter.render(areas.filter, buf);

        let mut line_areas = areas.list.rows();
        for (index, (line, line_area)) in
            self.lines.into_iter().zip(line_areas.by_ref()).enumerate()
        {
            line.render(line_area, buf);
            let ground = match self.lit {
                _ if Some(index) == self.cursor => self.cursor_ground,
                Some((lit, ground)) if lit == index => ground,
                _ => Ground::Plain,
            };
            ground::lay(buf, line_area, &self.shades, ground);
        }

        if let (Some(notice), Some(line_area)) = (self.notice, line_areas.next()) {
            Clear.render(line_area, buf);
            notice.render(line_area, buf);
        }
    }
}

#[cfg(test)]
mod tests {
    use crossterm::event::MouseEventKind;
    use ratatui::backend::Backend;

    use super::*;
    use crate::app::mouse::tests::wheel_at;
    use crate::test_fs;
    use crate::ui::tests::{SPACING_ON, app_with_config, press, render_sized, typed};

    #[test]
    fn spacing_puts_a_blank_row_above_and_below_the_filter() {
        let mut app = app_with_config(test_fs::fixture(), SPACING_ON);
        press(&mut app, "?/fold");

        let mut terminal = render_sized(&mut app, 34, 12);

        insta::assert_snapshot!(terminal.backend());
        let cursor = terminal.backend_mut().get_cursor_position().unwrap();
        assert_eq!((cursor.x, cursor.y), (5, 2));
    }

    #[test]
    fn the_wheel_scrolls_the_tree_that_shows_under_a_filter_line() {
        for keys in ["g/", "zi"] {
            let mut app = typed(keys);
            render_sized(&mut app, 34, 12);

            wheel_at(&mut app, (5, 6), MouseEventKind::ScrollDown);

            assert_eq!(app.offset(), 3, "{keys}");
        }
    }

    #[test]
    fn a_short_palette_drops_its_spacing() {
        let split = |height| {
            let Areas { filter, list, .. } = areas(Rect::new(0, 1, 60, height), 1);
            [filter.y, filter.height, list.y, list.height]
        };

        assert_eq!(split(0), [1, 0, 1, 0]);
        assert_eq!(split(1), [1, 1, 2, 0]);
        assert_eq!(split(2), [1, 1, 2, 1]);
        assert_eq!(split(3), [1, 1, 2, 2]);
        assert_eq!(split(4), [1, 1, 2, 3]);
        assert_eq!(split(5), [2, 1, 4, 2]);
    }

    #[test]
    fn a_roomy_palette_keeps_a_blank_row_under_its_filter() {
        let list_y = |height| areas(Rect::new(0, 1, 60, height), 0).list.y;

        assert_eq!((list_y(16), list_y(17)), (2, 3));
    }
}
