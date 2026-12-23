//! What a row lies on, drawn alike in every view: the cursor's band and the pointer's.

use agent_filetree::theme::{self, Glyphs, Ground, Shades};
use ratatui::buffer::Buffer;
use ratatui::layout::{Margin, Rect};
use ratatui::style::{Color, Modifier, Style};

/// Lays `ground` under what `area` already holds, in bold on the band and on a picked item, keeping
/// the tint of a diff's changed line. While the terminal's colours are unknown, those two are
/// reverse video, the hover ground underlines the text, and a row with its menu open is bold on a
/// rule from edge to edge.
pub(super) fn lay(buf: &mut Buffer, area: Rect, shades: &Shades, ground: Ground) {
    for position in area.positions() {
        let cell = &mut buf[position];
        let under = shades.tint_of(cell.bg);
        match (shades.over(under, ground, cell.fg), ground) {
            (_, Ground::Plain) => return,
            (Some(style), Ground::Band | Ground::Picked) => {
                cell.set_style(style.add_modifier(Modifier::BOLD));
            }
            (Some(style), _) => {
                cell.set_style(style);
            }
            (None, Ground::Added | Ground::Removed | Ground::Menu) => {}
            (None, Ground::Open) => cell.modifier |= Modifier::BOLD | Modifier::UNDERLINED,
            (None, Ground::Hover) if cell.symbol() == " " => {}
            (None, Ground::Hover) => cell.modifier |= Modifier::UNDERLINED,
            // Toggled, so text already in reverse video reads as a gap in the bar.
            (None, Ground::Band | Ground::Picked) => {
                cell.modifier ^= theme::CURSOR_ROW.add_modifier;
            }
        }
    }
}

/// Lays the ground of a menu's picked item under what `area` already holds, from half a cell in at
/// each side: `ends` draw the halves. A side starts a whole cell in where a mark has its place.
pub(super) fn lay_pill(buf: &mut Buffer, area: Rect, shades: &Shades, ends: [&'static str; 2]) {
    let pill = area.inner(Margin::new(1, 0));
    lay(buf, area, shades, Ground::Menu);
    lay(buf, pill, shades, Ground::Picked);

    // While the colours are unknown the pill is reverse video, so its fill is the text's colour.
    let fill = shades
        .on(Ground::Picked, Color::Reset)
        .and_then(|style| style.bg)
        .unwrap_or_default();
    let sides = [(area.x, ends[0]), (pill.right(), ends[1])];
    for (x, end) in sides {
        if let Some(cell) = buf.cell_mut((x, area.y))
            && area.contains((x, area.y).into())
            && cell.symbol() == " "
        {
            cell.set_symbol(end).set_fg(fill);
        }
    }
}

/// Ends the ground of each row in `text` in the blank cells beside it: half a cell past the text,
/// or a whole one where `glyphs` has no half, so text at a row's edge never touches the ground's.
pub(super) fn draw_ends(buf: &mut Buffer, text: Rect, shades: &Shades, glyphs: &Glyphs) {
    let knows_colours = shades.on(Ground::Plain, Color::Reset).is_some();

    for row in text.rows().filter(|row| !row.is_empty()) {
        let last = row.right() - 1;
        for (edge, margin, half) in [
            (row.x, row.x.checked_sub(1), glyphs.ground_start),
            (last, last.checked_add(1), glyphs.ground_end),
        ] {
            let edge = buf[(edge, row.y)].clone();
            let Some(margin) = margin.and_then(|x| buf.cell_mut((x, row.y))) else {
                continue;
            };
            margin.reset();
            match shades.ground_under(edge.bg) {
                Some(ground) if half.is_empty() => {
                    margin.set_bg(ground);
                }
                Some(ground) => {
                    margin.set_symbol(half).set_fg(ground);
                }
                None if knows_colours => {}
                None => margin.modifier = edge.modifier & Modifier::REVERSED,
            }
        }
    }
}

/// Lays `ground` under a control in `area`, which is bold under the pointer as well as pressed.
pub(super) fn lay_control(buf: &mut Buffer, area: Rect, shades: &Shades, ground: Ground) {
    lay(buf, area, shades, ground);
    buf.set_style(area, Modifier::BOLD);
}

/// Lights a button in `area`, whatever that lies on.
pub(super) fn light_button(buf: &mut Buffer, area: Rect, shades: &Shades) {
    let ground = if shades.on(Ground::Plain, Color::Reset).is_some() {
        Ground::Menu
    } else {
        Ground::Picked
    };
    buf.set_style(area, Style::new().fg(Color::Reset));
    lay_control(buf, area, shades, ground);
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
