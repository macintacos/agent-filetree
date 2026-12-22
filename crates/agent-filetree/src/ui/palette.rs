//! The palette widget: a filter line over a list of results with a cursor.

use agent_filetree::theme::CursorBand;
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Widget};

use crate::ui::cursor_row::draw_cursor_row;
use crate::ui::saturate;
use crate::ui::search::PromptLine;

/// The narrowest palette that shows its rows' labels.
const LABEL_MIN_WIDTH: u16 = 60;
/// The blank cells between a row and its label.
const LABEL_GAP: u16 = 2;

/// A filter line, then rows with a cursor, over whatever `area` held.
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
    pub band: Option<&'a CursorBand>,
}

/// One result, and the label at its right end, which drops in a palette narrower than
/// [`LABEL_MIN_WIDTH`].
#[derive(Debug)]
pub(super) struct Row {
    pub line: Line<'static>,
    pub label: Span<'static>,
}

/// How many of `area`'s lines are left for results, under the filter.
pub(super) fn list_height(area: Rect) -> usize {
    usize::from(area.height.saturating_sub(1))
}

impl Widget for Palette<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        Clear.render(area, buf);

        let mut line_areas = area.rows();
        if let Some(line_area) = line_areas.next() {
            self.filter.render(line_area, buf);
        }

        for (index, (row, line_area)) in self.rows.into_iter().zip(line_areas.by_ref()).enumerate()
        {
            row.render(line_area, buf);
            if Some(index) == self.cursor {
                draw_cursor_row(buf, line_area, self.band);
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
