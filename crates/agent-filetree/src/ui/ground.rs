//! What a row lies on, drawn alike in every view: the cursor's band and the pointer's.

use std::cmp;

use agent_filetree::corners::{Rounded, Sides};
use agent_filetree::theme::{self, Glyphs, Ground, Shades};
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};

use super::{MARGIN, saturate};
use crate::app::App;

/// Lays `ground` under what `area` already holds, in bold on the band and on a picked item, keeping
/// the tint of a diff's changed line. While the terminal's colours are unknown, those two are
/// reverse video, the hover ground underlines the text, and a row with its menu open is bold on a
/// rule from edge to edge.
pub(super) fn lay(buf: &mut Buffer, area: Rect, shades: &Shades, ground: Ground) {
    for position in area.positions() {
        let cell = &mut buf[position];
        let (_, under) = shades.layers_of(cell.bg).unwrap_or_default();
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

/// Marks the cells of a row on `ground` that match a search, each given with the colour its text had
/// before that ground was laid.
pub(super) fn mark_matches(
    buf: &mut Buffer,
    shades: &Shades,
    ground: Ground,
    matches: &[(Position, Color)],
) {
    for &(position, colour) in matches {
        let cell = &mut buf[position];
        if let Some(style) = shades.matched(ground, colour) {
            cell.set_style(style);
        } else {
            // Toggled, so a match on the reversed cursor row reads as a gap in the bar.
            cell.modifier ^= Modifier::REVERSED;
            cell.modifier |= Modifier::UNDERLINED;
        }
    }
}

/// Ends the ground of each row just drawn in `text`, and rounds each run of rows lit alike.
pub(super) fn draw_ends(frame: &mut Frame, app: &mut App, text: Rect) {
    let shades = app.shades();
    end_rows(frame.buffer_mut(), text, &shades, app.glyphs());

    app.cover_rounded(text);
    for run in lit_runs(frame.buffer_mut(), text, &shades) {
        app.round(run);
    }
}

/// Rounds a row and what opened from it, in `cells`, as one ground, whatever tones it has.
pub(super) fn round_card(app: &mut App, cells: Rect) {
    app.cover_rounded(cells);
    app.round(Rounded::rows(cells, Ground::Plain));
}

/// Runs each round ground on a little into the rows above and below it, for room around its text.
/// Where a row there is lit too, the two meet instead. Call it once every view has drawn, because it
/// reads what they drew.
pub(super) fn spread(buf: &Buffer, app: &mut App) {
    let shades = app.shades();
    for ground in app.rounded_mut() {
        if ground.sides == Sides::Flush || ground.cells.is_empty() {
            continue;
        }
        let row = |y| Rect {
            y,
            height: 1,
            ..ground.cells
        };
        let layers_into = |beside: u16, own: u16| {
            let is_lit = |(step, _): (Ground, Ground)| step != Ground::Plain;
            let is_free = buf.area.contains(row(beside).as_position())
                && !layers_at_ends(buf, row(beside), &shades)
                    .into_iter()
                    .any(is_lit);
            is_free
                .then(|| layers_of_row(buf, row(own), &shades))
                .filter(|&layers| is_lit(layers))
        };

        let (first, last) = (ground.cells.y, ground.cells.bottom() - 1);
        let above = first
            .checked_sub(1)
            .and_then(|above| layers_into(above, first));
        let below = layers_into(last + 1, last);
        (ground.above, ground.below) = (above, below);
    }
}

/// Each run of rows in `text` that are lit alike, over the page or a diff's tint.
fn lit_runs(buf: &Buffer, text: Rect, shades: &Shades) -> Vec<Rounded> {
    let rows: Vec<(Rect, (Ground, Ground))> = text
        .rows()
        .filter(|row| !row.is_empty())
        .map(|row| (row, layers_of_row(buf, row, shades)))
        .collect();

    rows.chunk_by(|(_, layers), (_, next)| layers == next)
        .filter(|run| run[0].1.0 != Ground::Plain)
        .map(|run| {
            let (first, (_, tint)) = run[0];
            let height = saturate(run.len());
            Rounded::rows(Rect { height, ..first }, tint)
        })
        .collect()
}

/// The step and the tint that `row` lies on. A control pressed at one end is a step above it.
fn layers_of_row(buf: &Buffer, row: Rect, shades: &Shades) -> (Ground, Ground) {
    let [start, end] = layers_at_ends(buf, row, shades);

    cmp::min_by_key(start, end, |(step, tint)| (step.layers(), tint.layers()))
}

/// The step and the tint that `row` lies on at each end, read past a light over its text.
fn layers_at_ends(buf: &Buffer, row: Rect, shades: &Shades) -> [(Ground, Ground); 2] {
    let layers = |x| shades.layers_of(buf[(x, row.y)].bg);
    let (start, end) = (
        (row.x..row.right()).find_map(layers),
        (row.x..row.right()).rev().find_map(layers),
    );

    [start, end].map(Option::unwrap_or_default)
}

/// Ends the ground of each row in `text` in the blank cells beside it: three quarters of a cell
/// past the text, or a whole one where `glyphs` has no such block, so text at a row's edge never
/// touches the ground's.
fn end_rows(buf: &mut Buffer, text: Rect, shades: &Shades, glyphs: &Glyphs) {
    for row in text.rows().filter(|row| !row.is_empty()) {
        let [start, end] = layers_at_ends(buf, row, shades);
        let last = row.right() - 1;
        let (before, after) = (row.x.checked_sub(1), last.checked_add(1));
        let (blank, filled) = (Modifier::REVERSED, Modifier::empty());
        for (edge, margin, (part, modifier), (step, tint)) in [
            (row.x, before, (glyphs.ground_start, blank), start),
            (last, after, (glyphs.ground_end, filled), end),
        ] {
            let reversed = buf[(edge, row.y)].modifier & Modifier::REVERSED;
            let Some(margin) = margin.and_then(|x| buf.cell_mut((x, row.y))) else {
                continue;
            };
            margin.reset();
            match shades.colour(step, tint).map(Color::from) {
                None => margin.modifier = reversed,
                Some(_) if (step, tint) == (Ground::Plain, Ground::Plain) => {}
                Some(ground) if part.is_empty() => {
                    margin.set_bg(ground);
                }
                Some(ground) => {
                    margin.set_symbol(part).set_fg(ground).modifier = modifier;
                }
            }
        }
    }
}

/// Lays `ground` under a control in `area`, which is bold under the pointer as well as pressed.
pub(super) fn lay_control(buf: &mut Buffer, area: Rect, shades: &Shades, ground: Ground) {
    lay(buf, area, shades, ground);
    buf.set_style(area, Modifier::BOLD);
}

/// Rounds the ground of a button in `cells`, which stays inside them.
pub(super) fn round_button(app: &mut App, cells: Rect) {
    app.round(Rounded {
        sides: Sides::Flush,
        ..Rounded::rows(cells, Ground::Plain)
    });
}

/// On a touchscreen, puts a ground under the control whose glyph `cells` hold and the blank cell at
/// each side of it, so that it looks like something to tap with no pointer to light it. Returns the
/// cells of that ground, or `cells` on a computer.
pub(super) fn raise_control(frame: &mut Frame, app: &mut App, cells: Rect) -> Rect {
    raise_control_to(frame, app, cells, Ground::Hover)
}

/// As [`raise_control`], on `ground`, for a control that lies on something raised itself.
pub(super) fn raise_control_to(
    frame: &mut Frame,
    app: &mut App,
    cells: Rect,
    ground: Ground,
) -> Rect {
    if !app.is_on_touchscreen() || cells.is_empty() {
        return cells;
    }
    let button = cells.outer(MARGIN).intersection(frame.area());

    tint(frame.buffer_mut(), button, &app.shades(), ground);
    round_button(app, button);

    button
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
