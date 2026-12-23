//! The palette widget: a filter line over a list of results with a cursor.

use agent_filetree::theme::{Ground, Shades};
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Widget};

use crate::ui::ground;
use crate::ui::saturate;
use crate::ui::search::PromptLine;

/// The narrowest palette that shows its rows' labels.
const LABEL_MIN_WIDTH: u16 = 60;
/// The blank cells between a row and its label.
const LABEL_GAP: u16 = 2;

/// A filter line, then rows with a cursor.
#[derive(Debug)]
pub(super) struct Palette<'a> {
    pub filter: PromptLine<'a>,
    /// Only the rows on screen.
    pub rows: Vec<Row>,
    /// The cursor's index into `rows`.
    pub cursor: Option<usize>,
    /// Drawn on the line after the last row.
    pub notice: Option<Line<'static>>,
    /// What the cursor row draws on; `None` draws it in reverse video.
    pub shades: Shades,
    pub cursor_ground: Ground,
}

/// One result, and the label at its right end, which drops in a palette narrower than
/// [`LABEL_MIN_WIDTH`].
#[derive(Debug)]
pub(super) struct Row {
    pub line: Line<'static>,
    pub label: Span<'static>,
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
/// would leave no row for a result and one for a notice.
pub(super) fn areas(area: Rect, gap: u16) -> Areas {
    let gap = if area.height > 2 * gap + 2 { gap } else { 0 };
    let [_, filter, _, list] = Layout::vertical([
        Constraint::Length(gap),
        Constraint::Length(1),
        Constraint::Length(gap),
        Constraint::Fill(1),
    ])
    .areas(area);

    Areas {
        whole: area,
        filter,
        list,
    }
}

impl Palette<'_> {
    /// Draws the filter, then the rows and the notice under them.
    pub(super) fn render(self, areas: Areas, buf: &mut Buffer) {
        Clear.render(areas.whole, buf);
        self.filter.render(areas.filter, buf);

        let mut line_areas = areas.list.rows();
        for (index, (row, line_area)) in self.rows.into_iter().zip(line_areas.by_ref()).enumerate()
        {
            row.render(line_area, buf);
            if Some(index) == self.cursor {
                ground::lay(buf, line_area, &self.shades, self.cursor_ground);
            }
        }

        if let (Some(notice), Some(line_area)) = (self.notice, line_areas.next()) {
            notice.render(line_area, buf);
        }
    }
}

impl Widget for Row {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let label_width = saturate(self.label.width());
        if area.width < LABEL_MIN_WIDTH || label_width == 0 {
            return self.line.render(area, buf);
        }

        let [left_area, right_area] =
            Layout::horizontal([Constraint::Fill(1), Constraint::Length(label_width)])
                .spacing(LABEL_GAP)
                .areas(area);
        self.line.render(left_area, buf);
        self.label.render(right_area, buf);
    }
}

#[cfg(test)]
mod tests {
    use ratatui::backend::Backend;

    use super::*;
    use crate::test_fs;
    use crate::ui::tests::{SPACING_ON, app_with_config, press, render_sized};

    #[test]
    fn spacing_puts_a_blank_row_above_and_below_the_filter() {
        let mut app = app_with_config(test_fs::fixture(), SPACING_ON);
        press(&mut app, "?/fold");

        let mut terminal = render_sized(&mut app, 60, 12);

        insta::assert_snapshot!(terminal.backend());
        let cursor = terminal.backend_mut().get_cursor_position().unwrap();
        assert_eq!((cursor.x, cursor.y), (5, 2));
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
}
