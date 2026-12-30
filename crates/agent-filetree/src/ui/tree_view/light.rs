//! What lights a row up: the shimmer of each call that touches it.

use std::path::Path;

use agent_filetree::theme::shimmer::{self, Lighting, Shimmer};
use agent_filetree::theme::signs::Sign;
use agent_filetree::theme::{self, Light};
use agent_filetree_core::Touch;
use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};

use super::{Columns, Subject, TreeView};
use crate::app::signs;

/// The lights on one row, whose icon and name are `width` cells wide.
#[derive(Debug)]
pub(super) struct Lights<'a> {
    width: u16,
    /// The newest call's last.
    lit: Vec<Lit<'a>>,
    /// Whether the light of the change that gives the name its hue has yet to start.
    awaits_change: bool,
}

/// The light of one call on a row.
#[derive(Debug)]
struct Lit<'a> {
    shimmer: Shimmer,
    touch: &'a Touch,
    /// How strong it is next to the light on a row git tracks.
    strength: f32,
    /// Whether its call changed the file before any other of this turn did.
    is_first_change: bool,
}

impl<'a> Lights<'a> {
    /// These, on an icon and name cut to `width` cells. Which calls light the row is settled at the
    /// full name's width, because their signs take room that the name is then cut to.
    pub(super) fn cut_to(self, width: u16) -> Self {
        Self { width, ..self }
    }

    /// `hue`, once the light that brings it has crossed the name.
    pub(super) fn hue(&self, hue: Option<Color>) -> Option<Color> {
        let is_arriving =
            |lit: &Lit<'_>| lit.is_first_change && lit.shimmer.is_arriving(self.width);

        hue.filter(|_| !self.awaits_change && !self.lit.iter().any(is_arriving))
    }

    /// The touches whose light is on the row or keeps it warm, the newest call's last.
    pub(super) fn touches(&self) -> impl Iterator<Item = &'a Touch> {
        self.lit.iter().map(|lit| lit.touch)
    }

    /// Each light's colour, and how far it has taken cell `cell`, the newest call's last. The cell
    /// is warm from the newest light that has reached it alone. The icon, in the first cell, keeps
    /// the light's colour for as long as the row is warm.
    fn looks(&self, cell: u16) -> Vec<(Color, Lighting)> {
        let mut uncovered = 1.0;
        let mut looks: Vec<_> = self
            .lit
            .iter()
            .rev()
            .map(|lit| {
                let shimmer = &lit.shimmer;
                let look = shimmer.look(cell, self.width);
                let glow = look.glow.max(uncovered * shimmer.warmth(cell, self.width));
                let lingers = if cell == 0 {
                    uncovered * shimmer.lingers(cell, self.width)
                } else {
                    0.0
                };
                uncovered *= 1.0 - shimmer.reached(cell, self.width);

                let look = Lighting {
                    tint: lit.strength * look.tint.max(lingers),
                    glow: lit.strength * glow,
                    ..look
                };
                (shimmer.colour, look)
            })
            .collect();
        looks.reverse();

        looks
    }
}

impl TreeView<'_> {
    /// What lights a row whose icon and name are `width` cells wide: every call on it, or inside it
    /// while it is a closed folder, that leaves it lit or warm, less those denied, and those that
    /// moved the file away. The light of a call on a gitignored file is quiet, as its row is.
    pub(super) fn lights(&self, subject: &Subject<'_>, width: u16) -> Lights<'_> {
        let mut lights = Lights {
            width,
            lit: Vec::new(),
            awaits_change: false,
        };
        let Some(touches) = self.touches.as_ref().filter(|_| self.shimmers) else {
            return lights;
        };

        for (path, touch) in touches.on_row(subject.row, &subject.path) {
            let shimmer = self.cascades.shimmer(touch, &subject.path, self.now);
            let is_over = shimmer.is_some_and(|shimmer| !shimmer.is_lit(width));
            if is_over || !touches.is_lighting(touch) {
                continue;
            }
            let Some(shimmer) = shimmer else {
                lights.awaits_change |= self.is_first_change(subject, touch);
                continue;
            };

            let colour = self.light_colour(subject, touch);
            let is_quiet = touches.leaves_out(path);
            lights.lit.push(Lit {
                shimmer: Shimmer { colour, ..shimmer },
                touch,
                strength: if is_quiet { shimmer::QUIET } else { 1.0 },
                is_first_change: self.is_first_change(subject, touch),
            });
        }
        lights.lit.sort_by_key(|lit| lit.touch.at);

        lights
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

    /// Whether the call behind `touch` is the first of this turn to have changed the row's file.
    fn is_first_change(&self, subject: &Subject<'_>, touch: &Touch) -> bool {
        let changed_at = subject.file.and_then(|file| file.changed_at);
        changed_at.is_some_and(|at| at >= touch.at)
            && self.touches.as_ref().is_some_and(|touches| {
                !touches.is_changed_before(&subject.path, touch, self.turn_start)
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
        let icon_x = area.x + subject.icon_x(columns);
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

    /// Lights the icon and name in `cells` of a folder that has just opened, in the colour of the
    /// newest call at work inside it. A folder the user opens with no agent in it gets none.
    pub(super) fn draw_opening(&self, subject: &Subject<'_>, cells: Rect, buf: &mut Buffer) {
        let (Some(strength), Some(touches), true) = (subject.opening, &self.touches, self.shimmers)
        else {
            return;
        };
        let is_at_work = |path: &Path, touch: &Touch| {
            let shimmer = self.cascades.shimmer(touch, path, self.now);
            touches.is_lighting(touch) && shimmer.is_none_or(|light| light.is_lit(cells.width))
        };
        let newest = touches
            .within(&subject.path)
            .filter(|(path, touch)| !touches.leaves_out(path) && is_at_work(path, touch))
            .max_by_key(|(_, touch)| touch.at);
        let Some((_, touch)) = newest else {
            return;
        };

        let colour = self.light_colour(subject, touch);
        let light = [self.shades.light(subject.ground(), colour)];
        let look = Lighting {
            tint: strength,
            glow: strength * 0.5,
            ..Lighting::default()
        };
        for at in cells.positions() {
            lay(&mut buf[at], [(colour, look)].into_iter(), &light);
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
