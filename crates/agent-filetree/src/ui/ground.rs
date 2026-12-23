//! What a row lies on, drawn alike in every view: the cursor's band and the pointer's.

use agent_filetree::theme::{self, Ground, Shades};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;

/// Lays `ground` under what `area` already holds, in bold on the band. While the terminal's
/// colours are unknown, the band is reverse video and the hover ground underlines the text.
pub(super) fn lay(buf: &mut Buffer, area: Rect, shades: &Shades, ground: Ground) {
    for position in area.positions() {
        let cell = &mut buf[position];
        match (shades.on(ground, cell.fg), ground) {
            (_, Ground::Plain) => return,
            (Some(style), Ground::Hover) => {
                cell.set_style(style);
            }
            (Some(style), Ground::Band) => {
                cell.set_style(style.add_modifier(Modifier::BOLD));
            }
            (None, Ground::Hover) if cell.symbol() == " " => {}
            (None, Ground::Hover) => cell.modifier |= Modifier::UNDERLINED,
            // Toggled, so text already in reverse video reads as a gap in the bar.
            (None, Ground::Band) => cell.modifier ^= theme::CURSOR_ROW.add_modifier,
        }
    }
}
