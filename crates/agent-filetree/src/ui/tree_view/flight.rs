//! A moved file on its way to its new row.

use std::time::Duration;

use agent_filetree::theme::shimmer::{Lighting, Motion, Shimmer};
use agent_filetree::theme::{self, Ground, ICON_WIDTH, Light, flight};
use agent_filetree_core::Badge;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use super::name::{ShownName, width};
use super::right_end::RightEnd;
use super::{Columns, TreeView};
use crate::app::LineAt;
use crate::ui::{printable, saturate};

/// How strongly the trail lights the first and the second column of the rows the file has passed.
const TRAIL: [f32; 2] = [0.4, 0.9];

/// The lines on screen a file flies between, from the top of the tree.
#[derive(Debug, Clone, Copy)]
struct Way {
    from: u16,
    to: u16,
}

impl TreeView<'_> {
    /// Draws the file that moved over the row it passes, and its trail on those it has passed.
    pub(super) fn draw_flight(&self, columns: &Columns, area: Rect, buf: &mut Buffer) {
        let Some((moved, flight)) = self
            .cascades
            .flight()
            .and_then(|moved| Some((moved, moved.at(self.now)?)))
        else {
            return;
        };
        let colour = theme::badge_color(Badge::Created);
        let (Some(id), Some(light)) = (
            self.tree.find(&moved.to),
            self.shades.light(Ground::Plain, colour),
        ) else {
            return;
        };
        let Some(row) = self.rows.iter().position(|row| row.id == id) else {
            return;
        };

        let (line, depth) = moved.from;
        let way = Way {
            from: self.line_on_screen(line, area),
            to: self.line_on_screen(self.lines.line_of(row), area),
        };
        draw_trail(way, flight, &light, area, buf);

        if let Some(progress) = flight.progress() {
            let y = between(way.from, way.to, progress);
            let depth = between(saturate(depth), saturate(self.rows[row].depth), progress);
            self.clear_name(y, columns, area, buf);
            self.draw_flying(row, (columns.indent * depth, y), &light, area, buf);
        }
    }

    /// The line of the tree's `area` that `line` is on, or the nearest one when it is off screen.
    fn line_on_screen(&self, line: usize, area: Rect) -> u16 {
        saturate(line.saturating_sub(self.offset)).min(area.height.saturating_sub(1))
    }

    /// Takes the text off the row on the `y`th line, up to the facts at its right end.
    fn clear_name(&self, y: u16, columns: &Columns, area: Rect, buf: &mut Buffer) {
        let Some(LineAt::Row(index)) = self.lines.at(self.offset + usize::from(y)) else {
            return;
        };
        let passed = self.subject(index, &self.rows[index]);
        let name = printable(passed.node.name());
        let name_x = columns.indent.saturating_mul(saturate(passed.row.depth)) + ICON_WIDTH;
        let room = columns.facts_end.saturating_sub(name_x);
        let facts = RightEnd::fit(self.facts(&passed), width(&name), room);

        for x in 0..columns.facts_end - facts.width {
            let cell = &mut buf[(area.x + x, area.y + y)];
            cell.set_symbol(" ");
            cell.modifier = Modifier::empty();
        }
    }

    /// Draws the icon and name of `row` at `x` on the `y`th line, lit whole.
    fn draw_flying(
        &self,
        row: usize,
        (x, y): (u16, u16),
        light: &Light,
        area: Rect,
        buf: &mut Buffer,
    ) {
        let subject = self.subject(row, &self.rows[row]);
        let room = area.width.saturating_sub(x.saturating_add(ICON_WIDTH));
        let name = printable(subject.node.name());
        let name = ShownName::new(&name, room, self.glyphs.ellipsis);
        let colour = theme::badge_color(Badge::Created);
        let (icon, _) = self.type_icon(&subject);
        let text = format!(
            "{icon:<width$}{}",
            name.text,
            width = usize::from(ICON_WIDTH)
        );
        let end = x + ICON_WIDTH + name.width();
        buf.set_stringn(
            area.x + x,
            area.y + y,
            text,
            usize::from(area.width.saturating_sub(x)),
            Style::new().fg(colour),
        );

        let landing = Shimmer {
            colour,
            age: Duration::ZERO,
            ran: Duration::ZERO,
            motion: Motion::Land,
            waits: Duration::ZERO,
        };
        for cell in x..end.min(area.width) {
            let look = landing.look(cell - x, end - x);
            let cell = &mut buf[(area.x + cell, area.y + y)];
            cell.set_style(light.over(look, cell, cell.bg));
        }
    }
}

/// Lights the first columns of the rows on `way` that the file has passed.
fn draw_trail(way: Way, flight: flight::Flight, light: &Light, area: Rect, buf: &mut Buffer) {
    let rows = f32::from(way.from.abs_diff(way.to)).max(1.0);

    for y in way.from.min(way.to)..=way.from.max(way.to) {
        let warmth = flight.trail(f32::from(y.abs_diff(way.from)) / rows);
        if warmth == 0.0 {
            continue;
        }

        for (x, strength) in (0..area.width).zip(TRAIL) {
            let look = Lighting {
                glow: strength * warmth,
                ..Lighting::default()
            };
            let cell = &mut buf[(area.x + x, area.y + y)];
            cell.set_style(light.over(look, cell, cell.bg));
        }
    }
}

/// The whole number `progress` of the way from `from` to `to`.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "between two u16"
)]
fn between(from: u16, to: u16, progress: f32) -> u16 {
    let (from, to) = (f32::from(from), f32::from(to));

    (from + (to - from) * progress).round() as u16
}
