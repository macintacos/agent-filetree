//! The cursor's row, drawn alike in every view, and the title row's hovered toggle.

use agent_filetree::theme::{self, CursorBand};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

/// Marks `area` as the cursor's row, or as the hovered toggle: bold on `band`, or in reverse
/// video without one.
pub(super) fn draw_cursor_row(buf: &mut Buffer, area: Rect, band: Option<&CursorBand>) {
    for position in area.positions() {
        let cell = &mut buf[position];
        match band {
            Some(band) => {
                cell.set_style(band.style(cell.fg));
            }
            // Toggled, so text already in reverse video reads as a gap in the bar.
            None => cell.modifier ^= theme::CURSOR_ROW.add_modifier,
        }
    }
}
