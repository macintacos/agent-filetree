//! What lights a row up: the shimmer of each call that touches it, or the flash of a denied edit.

use std::time::Duration;

use agent_filetree::theme::Light;
use agent_filetree::theme::shimmer::{self, Lighting, STRIKE, Shimmer};
use agent_filetree_core::{Badge, Touch};
use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};

use super::{Columns, Denial, Subject, TreeView};
use crate::app::shimmer_of;
use crate::ui::saturate;

/// The lights on one row, whose icon and name are `width` cells wide.
#[derive(Debug)]
pub(super) struct Lights<'a> {
    width: u16,
    kind: Kind<'a>,
    /// Whether the light of the change that gives the name its hue has yet to cross it.
    is_change_arriving: bool,
}

#[derive(Debug)]
enum Kind<'a> {
    /// Of an edit denied this long ago.
    Flash(Duration),
    /// The newest call's last.
    Shimmers(Vec<(Shimmer, &'a Touch)>),
}

impl Lights<'_> {
    /// `hue`, once the light that brings it has crossed the name.
    pub(super) fn hue(&self, hue: Option<Color>) -> Option<Color> {
        hue.filter(|_| !self.is_change_arriving)
    }

    /// The badge the newest call leaves, while its light is on the icon.
    pub(super) fn badge(&self) -> Option<Badge> {
        let Kind::Shimmers(shimmers) = &self.kind else {
            return None;
        };
        let (shimmer, touch) = shimmers.last()?;

        touch
            .badge
            .filter(|_| shimmer.look(0, self.width).tint >= 0.5)
    }

    /// Each light's colour, and how far it has taken cell `cell`, the newest call's last.
    fn looks(&self, cell: u16) -> Vec<(Color, Lighting)> {
        match &self.kind {
            Kind::Flash(age) => vec![(Color::Red, shimmer::flash(*age, cell, self.width))],
            Kind::Shimmers(shimmers) => shimmers
                .iter()
                .map(|(shimmer, _)| (shimmer.colour, shimmer.look(cell, self.width)))
                .collect(),
        }
    }

    /// How a light shows where the terminal's colours are unknown.
    const fn mark(&self) -> Modifier {
        match self.kind {
            Kind::Flash(_) => Modifier::REVERSED,
            Kind::Shimmers(_) => Modifier::UNDERLINED,
        }
    }
}

impl TreeView<'_> {
    /// What lights a row whose icon and name are `width` cells wide: a denial while it flashes,
    /// else every call on it, or inside it while it is a closed folder, whose light is not out.
    pub(super) fn lights(&self, subject: &Subject<'_>, width: u16) -> Lights<'_> {
        if let Some(Denial::Flashing(age)) = subject.denial {
            // Held at its strongest, it says the same without moving, and in the terminal's own
            // colours, which can't fade.
            let fades = self.shimmers && self.knows_colours();
            let age = if fades { age } else { STRIKE };
            return Lights {
                width,
                kind: Kind::Flash(age),
                is_change_arriving: false,
            };
        }

        let mut shimmers: Vec<(Shimmer, &Touch)> = self
            .touches
            .iter()
            .filter(|_| self.shimmers)
            .flat_map(|touches| {
                touches
                    .on_row(subject.node, &subject.path)
                    .filter_map(|touch| {
                        let delay = self.cascades.delay(&touch.call_id, &subject.path);
                        let shimmer = shimmer_of(touch, self.now).after(delay)?;
                        shimmer.is_lit(width).then_some((shimmer, touch))
                    })
                    .filter(|(_, touch)| !touches.is_denied(touch))
            })
            .collect();
        shimmers.sort_by_key(|(_, touch)| touch.at);

        Lights {
            width,
            is_change_arriving: shimmers.last().is_some_and(|(shimmer, touch)| {
                shimmer.is_arriving(width) && self.is_first_change(subject, touch)
            }),
            kind: Kind::Shimmers(shimmers),
        }
    }

    /// Whether the call behind `touch` is the only one of this turn to have changed the row's file.
    fn is_first_change(&self, subject: &Subject<'_>, touch: &Touch) -> bool {
        let changed_at = subject.file.and_then(|file| file.changed_at);
        changed_at.is_some_and(|at| at >= touch.at)
            && self.touches.as_ref().is_some_and(|touches| {
                !touches.is_changed_by_another(&subject.path, touch, self.turn_start)
            })
    }

    /// Lays `lights` over a drawn row: over its icon and name, a little way past them, and, without
    /// the ground, over the line of the folder that holds it.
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

        if subject.row.depth > 0 && self.has_lines() {
            let looks = lights.looks(0).into_iter();
            let looks = looks.map(|(colour, look)| (colour, Lighting { glow: 0.0, ..look }));
            let x = icon_x - columns.indent;
            if x < area.right() {
                lay(&mut buf[(x, area.y)], looks, &colours, lights.mark());
            }
        }

        for cell in 0..lights.width + shimmer::SPILL {
            let x = icon_x.saturating_add(cell);
            if x >= area.right() || (cell >= lights.width && buf[(x, area.y)].symbol() != " ") {
                break;
            }
            let looks = lights.looks(cell).into_iter();
            lay(&mut buf[(x, area.y)], looks, &colours, lights.mark());
        }
    }
}

/// Lays each of `looks` over `cell`, in its colours from `lights`. Where the terminal's colours are
/// unknown the text takes the look's own colour in bold, and `mark` where the look is marked.
fn lay(
    cell: &mut Cell,
    looks: impl Iterator<Item = (Color, Lighting)>,
    lights: &[Option<Light>],
    mark: Modifier,
) {
    let row = cell.bg;
    for ((colour, look), light) in looks.zip(lights) {
        if look.tint == 0.0 && !look.is_marked {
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
            // Toggled, so it shows on a row that is itself reversed or underlined.
            cell.modifier ^= mark;
        }
    }
}
