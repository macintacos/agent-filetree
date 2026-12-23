//! What a row lies on, drawn alike in every view: the cursor's band and the pointer's.

use agent_filetree::theme::{self, Ground, Shades};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};

/// Lays `ground` under what `area` already holds, in bold on the band, keeping the tint of a
/// diff's changed line. While the terminal's colours are unknown, the band is reverse video and
/// the hover ground underlines the text.
pub(super) fn lay(buf: &mut Buffer, area: Rect, shades: &Shades, ground: Ground) {
    for position in area.positions() {
        let cell = &mut buf[position];
        let under = shades.tint_of(cell.bg);
        match (shades.over(under, ground, cell.fg), ground) {
            (_, Ground::Plain) => return,
            (Some(style), Ground::Hover | Ground::Added | Ground::Removed) => {
                cell.set_style(style);
            }
            (Some(style), Ground::Band) => {
                cell.set_style(style.add_modifier(Modifier::BOLD));
            }
            (None, Ground::Added | Ground::Removed) => {}
            (None, Ground::Hover) if cell.symbol() == " " => {}
            (None, Ground::Hover) => cell.modifier |= Modifier::UNDERLINED,
            // Toggled, so text already in reverse video reads as a gap in the bar.
            (None, Ground::Band) => cell.modifier ^= theme::CURSOR_ROW.add_modifier,
        }
    }
}

/// Lays `ground` under a control in `area`, which is bold under the pointer as well as pressed.
pub(super) fn lay_control(buf: &mut Buffer, area: Rect, shades: &Shades, ground: Ground) {
    lay(buf, area, shades, ground);
    buf.set_style(area, Modifier::BOLD);
}

/// Lays `ground` under what `area` already holds and steps its colours until they read there,
/// leaving their weight. The terminal's own background takes no fill. Does nothing while the
/// terminal's colours are unknown.
pub(super) fn tint(buf: &mut Buffer, area: Rect, shades: &Shades, ground: Ground) {
    tint_over(buf, area, shades, Ground::Plain, ground);
}

/// As [`tint`], where `area` lies on `under`.
pub(super) fn tint_over(
    buf: &mut Buffer,
    area: Rect,
    shades: &Shades,
    under: Ground,
    ground: Ground,
) {
    for position in area.positions() {
        let cell = &mut buf[position];
        let Some(mut style) = shades.over(under, ground, cell.fg) else {
            return;
        };
        if (under, ground) == (Ground::Plain, Ground::Plain) {
            if cell.fg == Color::Reset {
                continue;
            }
            style.bg = None;
        }
        cell.set_style(style);
    }
}
