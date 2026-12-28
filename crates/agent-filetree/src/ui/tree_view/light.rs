//! What lights a row up: the shimmer of each call that touches it.

use agent_filetree::theme::shimmer::{self, Lighting, Shimmer};
use agent_filetree::theme::signs::Sign;
use agent_filetree::theme::{self, Light};
use agent_filetree_core::Touch;
use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};

use super::{Columns, Subject, TreeView};
use crate::app::signs;
use crate::ui::saturate;

/// The lights on one row, whose icon and name are `width` cells wide.
#[derive(Debug)]
pub(super) struct Lights<'a> {
    width: u16,
    /// The newest call's last.
    shimmers: Vec<(Shimmer, &'a Touch)>,
    /// Whether the light of the change that gives the name its hue has yet to cross it.
    is_change_arriving: bool,
}

impl Lights<'_> {
    /// `hue`, once the light that brings it has crossed the name.
    pub(super) fn hue(&self, hue: Option<Color>) -> Option<Color> {
        hue.filter(|_| !self.is_change_arriving)
    }

    /// The newest call's touch, from when its light reaches the icon until the row is cold.
    pub(super) fn on_icon(&self) -> Option<&Touch> {
        let (shimmer, touch) = self.shimmers.last()?;

        (shimmer.reached(0, self.width) >= 0.5).then_some(*touch)
    }

    /// Each light's colour, and how far it has taken cell `cell`, the newest call's last. The cell
    /// is warm from the newest light that has reached it alone.
    fn looks(&self, cell: u16) -> Vec<(Color, Lighting)> {
        let mut uncovered = 1.0;
        let mut looks: Vec<_> = self
            .shimmers
            .iter()
            .rev()
            .map(|(shimmer, _)| {
                let look = shimmer.look(cell, self.width);
                let glow = look.glow.max(uncovered * shimmer.warmth(cell, self.width));
                uncovered *= 1.0 - shimmer.reached(cell, self.width);

                (shimmer.colour, Lighting { glow, ..look })
            })
            .collect();
        looks.reverse();

        looks
    }
}

impl TreeView<'_> {
    /// What lights a row whose icon and name are `width` cells wide: every call on it, or inside it
    /// while it is a closed folder, that leaves it lit or warm, less those denied, and those that
    /// moved the file away.
    pub(super) fn lights(&self, subject: &Subject<'_>, width: u16) -> Lights<'_> {
        let mut shimmers: Vec<(Shimmer, &Touch)> = self
            .touches
            .iter()
            .filter(|_| self.shimmers)
            .flat_map(|touches| {
                touches
                    .on_row(subject.row, &subject.path)
                    .filter_map(|(path, touch)| {
                        let shimmer = self.cascades.shimmer(touch, &subject.path, self.now)?;
                        let is_lit = shimmer.is_lit(width) && touches.is_lighting(path, touch);
                        is_lit.then_some((shimmer, touch))
                    })
            })
            .map(|(shimmer, touch)| {
                let colour = self.light_colour(subject, touch);
                (Shimmer { colour, ..shimmer }, touch)
            })
            .collect();
        shimmers.sort_by_key(|(_, touch)| touch.at);

        Lights {
            width,
            is_change_arriving: shimmers.last().is_some_and(|(shimmer, touch)| {
                shimmer.is_arriving(width) && self.is_first_change(subject, touch)
            }),
            shimmers,
        }
    }

    /// The colour of the badge the call behind `touch` leaves, else of the tool it runs, else the
    /// working one. A tool in the text colour lights in the working one too, which shows on text.
    fn light_colour(&self, subject: &Subject<'_>, touch: &Touch) -> Color {
        let own_colour = || self.tool(subject, touch)?.colour;

        touch
            .badge
            .map(theme::badge_color)
            .or_else(|| own_colour().filter(|&colour| colour != Color::Reset))
            .unwrap_or(theme::WORKING)
    }

    /// The sign of the tool that the call behind `touch` runs on the row.
    pub(super) fn tool(&self, subject: &Subject<'_>, touch: &Touch) -> Option<Sign<'_>> {
        let line = self.touches.as_ref()?.line(touch)?;

        signs::on_file(line, &subject.path, self.signs)
    }

    /// Whether the call behind `touch` is the only one of this turn to have changed the row's file.
    fn is_first_change(&self, subject: &Subject<'_>, touch: &Touch) -> bool {
        let changed_at = subject.file.and_then(|file| file.changed_at);
        changed_at.is_some_and(|at| at >= touch.at)
            && self.touches.as_ref().is_some_and(|touches| {
                !touches.is_changed_by_another(&subject.path, touch, self.turn_start)
            })
    }

    /// Lays `lights` over a drawn row: over its icon and name, and a little way past them.
    pub(super) fn draw_lights(
        &self,
        lights: &Lights<'_>,
        subject: &Subject<'_>,
        columns: &Columns,
        area: Rect,
        buf: &mut Buffer,
    ) {
        let icon_x = area.x + columns.indent.saturating_mul(saturate(subject.row.depth));
        let colours: Vec<Option<Light>> = lights
            .looks(0)
            .into_iter()
            .map(|(colour, _)| self.shades.light(subject.ground(), colour))
            .collect();
        if colours.is_empty() {
            return;
        }

        for cell in 0..lights.width + shimmer::SPILL {
            let x = icon_x.saturating_add(cell);
            // The row's last cell keeps its own ground, which its rounded ends are drawn in.
            if x + 1 >= area.right() || (cell >= lights.width && buf[(x, area.y)].symbol() != " ") {
                break;
            }
            let looks = lights.looks(cell).into_iter();
            lay(&mut buf[(x, area.y)], looks, &colours);
        }
    }
}

/// Lays each of `looks` over `cell`, in its colours from `lights`. Where the terminal's colours are
/// unknown the text takes the look's own colour in bold, and an underline where the look is marked.
fn lay(cell: &mut Cell, looks: impl Iterator<Item = (Color, Lighting)>, lights: &[Option<Light>]) {
    let row = cell.bg;
    for ((colour, look), light) in looks.zip(lights) {
        if look == Lighting::default() {
            continue;
        }
        if let Some(light) = light {
            cell.set_style(light.over(look, cell, row));
            continue;
        }

        if look.tint >= 0.5 || look.is_marked {
            cell.set_fg(colour);
            cell.modifier |= Modifier::BOLD;
        }
        if look.is_marked {
            // Toggled, so it shows on a row that is itself underlined.
            cell.modifier ^= Modifier::UNDERLINED;
        }
    }
}
