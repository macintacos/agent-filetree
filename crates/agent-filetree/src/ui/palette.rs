//! The palette widget: a filter line over a list of results with a cursor.

use agent_filetree::theme;
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Widget};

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

        let mut lines = area.rows();
        if let Some(line) = lines.next() {
            self.filter.render(line, buf);
        }

        for (index, (row, line)) in self.rows.into_iter().zip(lines.by_ref()).enumerate() {
            row.render(line, buf);
            if Some(index) == self.cursor {
                buf.set_style(line, theme::CURSOR_ROW);
            }
        }

        if let (Some(notice), Some(line)) = (self.notice, lines.next()) {
            notice.render(line, buf);
        }
    }
}

impl Widget for Row {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let label_width = saturate(self.label.width());
        if area.width < LABEL_MIN_WIDTH || label_width == 0 {
            return self.line.render(area, buf);
        }

        let [line, label] =
            Layout::horizontal([Constraint::Fill(1), Constraint::Length(label_width)])
                .spacing(LABEL_GAP)
                .areas(area);
        self.line.render(line, buf);
        self.label.render(label, buf);
    }
}
