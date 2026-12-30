//! The shimmer, a light on the name the agent works on: it crosses the name while a call runs, and
//! writes, strikes, lands on or presses the name as the call changes the file. How far each cell has
//! gone at a moment, and what it draws in.

use std::f32::consts::PI;
use std::time::Duration;

use ratatui::buffer::Cell;
use ratatui::style::{Color, Modifier, Style};

use super::{Ground, ICON_WIDTH, MIN_CONTRAST, Rgb, Shades, contrast, mix, readable};

/// How far a shimmer reaches to each side of its middle, in cells: wide enough that a name of
/// three letters glows and dims as one.
const REACH: f32 = 6.0;

/// How fast a shimmer crosses a name, in cells a second.
const SPEED: f32 = 18.0;

/// How long a shimmer takes to slow down and go out once its call ends, in seconds.
const FADE: f32 = 0.3;

/// How long the name then takes to settle into the colour it rests in, in seconds.
const SETTLE: f32 = 0.45;

/// How far the light of a stroke reaches to each side of its point, in cells.
const POINT: f32 = 3.5;

/// How long a new name takes to be written, in seconds.
const WRITE: f32 = 0.22;

/// How long the line through a deleted name takes, in seconds.
const STRIKE: f32 = 0.15;

/// How long an edit takes to press to its full strength, in seconds.
const PRESS: f32 = 0.1;

/// How long a count takes to run up.
pub const COUNT: Duration = Duration::from_millis(280);

/// How long a stroke's light stays before it cools, in seconds.
const HOLD: f32 = 0.3;

/// The same for a deleted name.
const STRUCK_HOLD: f32 = 0.12;

/// How long a stroke's light takes to cool, in seconds.
const COOL: f32 = 0.3;

/// How far a moved file's name has sunk into its new row while the file flies there.
const PLACEHOLDER: f32 = 0.7;

/// How long the ground under a name stays warm once its call ends, so that the files of an agent's
/// last few calls are lit together.
pub const AFTERGLOW: Duration = Duration::from_secs(8);

/// How strongly that ground glows before it cools, next to the light itself.
const WARM: f32 = 0.4;

/// How strong the light on what git ignores is, next to any other: such a row recedes, so its light
/// does too.
pub const QUIET: f32 = 0.5;

/// How long each frame shows while names only cool, too slowly for one to look like a step.
pub const COOLING_FRAME: Duration = Duration::from_millis(250);

/// The blank cells past a name that a light fades out over.
pub const SPILL: u16 = 2;

/// What the light does on a row.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Motion {
    /// Crosses the name again and again while the call runs.
    #[default]
    Cross,
    /// Writes a new file's name in, from its start.
    Write,
    /// Strikes a deleted file's name through, from its end.
    Strike,
    /// Comes to rest on a moved file's name once the file has flown to its row.
    Land,
    /// Crosses the name once, then lights all of it as the crossing gets to its end, as strongly as
    /// this [`weight`] of the edit.
    Press(f32),
}

/// The shimmer of one call on one row at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shimmer {
    /// The colour of the badge the call leaves, else of its tool, else [`WORKING`](super::WORKING).
    pub colour: Color,
    /// How long since the call first touched the row.
    pub age: Duration,
    /// How long the call ran before it ended.
    pub ran: Duration,
    pub motion: Motion,
    /// How long into `age` a motion other than [`Motion::Cross`] starts, at the soonest.
    pub waits: Duration,
}

/// How far a light has taken one cell, each from 0 to 1.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Lighting {
    /// How far the text has gone from the row's own colour to the light's.
    pub tint: f32,
    /// How far the ground has gone to the light's own.
    pub glow: f32,
    /// Whether it is marked where the terminal's colours are unknown: the letters at a shimmer's
    /// middle.
    pub is_marked: bool,
    /// How far the text has sunk into its ground.
    pub hidden: f32,
    /// Whether the line through a deleted name has yet to reach it.
    pub is_unstruck: bool,
}

impl Shimmer {
    /// The light on a moved file's name on its way, which is lit whole.
    #[must_use]
    pub fn carried(colour: Color) -> Self {
        Self {
            colour,
            age: Duration::ZERO,
            ran: Duration::ZERO,
            motion: Motion::Land,
            waits: Duration::ZERO,
        }
    }

    /// The shimmer on a row its light reaches `delay` after the call's touch; `None` until then.
    #[must_use]
    pub fn after(self, delay: Duration) -> Option<Self> {
        let age = self.age.checked_sub(delay)?;
        let ran = self.ran.saturating_sub(delay);
        Some(Self { age, ran, ..self })
    }

    /// Whether an icon and name `width` cells wide are still lit, or warm from the light.
    #[must_use]
    pub fn is_lit(&self, width: u16) -> bool {
        self.is_moving(width) || self.age < self.ran + AFTERGLOW
    }

    /// Whether the light itself still changes an icon and name `width` cells wide.
    #[must_use]
    pub fn is_moving(&self, width: u16) -> bool {
        if let Some(crossing) = self.crossing_after(width) {
            return crossing.is_moving(width);
        }

        self.stroke_length().map_or_else(
            || self.age.as_secs_f32() < self.out_at(width) + SETTLE,
            |length| self.since_start(width) < length,
        )
    }

    /// Whether its stroke over an icon and name `width` cells wide is under way: the quick part,
    /// before the light stays and cools.
    #[must_use]
    pub fn is_stroking(&self, width: u16) -> bool {
        let since = self.since_start(width);

        match self.motion {
            Motion::Cross | Motion::Land => false,
            Motion::Write => since < WRITE,
            Motion::Strike => since < STRIKE,
            Motion::Press(_) => (0.0..PRESS).contains(&since),
        }
    }

    /// Whether it is still on its first way over an icon and name `width` cells wide.
    #[must_use]
    pub fn is_arriving(&self, width: u16) -> bool {
        matches!(self.motion, Motion::Cross | Motion::Press(_))
            && self.age.as_secs_f32() < pass(width)
    }

    /// How cell `cell` of an icon and name `width` cells wide looks.
    #[must_use]
    pub fn look(&self, cell: u16, width: u16) -> Lighting {
        if let Some(crossing) = self.crossing_after(width) {
            return crossing.look(cell, width);
        }

        let look = match self.motion {
            Motion::Cross => self.crossing(cell, width),
            Motion::Write => self.writing(cell, width),
            Motion::Strike => self.striking(cell, width),
            Motion::Land => self.landing(width),
            Motion::Press(weight) => self.pressing(weight, cell, width),
        };

        Lighting {
            glow: look.glow * envelope(cell, width),
            ..look
        }
    }

    /// How far the light has come to cell `cell` of an icon and name `width` cells wide, from 0 to
    /// 1, where it stays.
    #[must_use]
    pub fn reached(&self, cell: u16, width: u16) -> f32 {
        if self.crossing_after(width).is_some() {
            return 1.0;
        }

        let since = self.since_start(width);
        match self.motion {
            Motion::Cross => self.arrived(cell, width),
            Motion::Write => 1.0 - self.writing(cell, width).hidden,
            Motion::Strike if self.striking(cell, width).is_unstruck => 0.0,
            Motion::Land if since < 0.0 => 0.0,
            Motion::Strike | Motion::Land => 1.0,
            Motion::Press(_) => self.arrived(cell, width).max(smooth(since / PRESS)),
        }
    }

    /// How strongly the ground of cell `cell` glows where the light has been: steadily while the
    /// call runs, then less and less for [`AFTERGLOW`].
    #[must_use]
    pub fn warmth(&self, cell: u16, width: u16) -> f32 {
        WARM * self.lingers(cell, width) * envelope(cell, width)
    }

    /// How much of the light's colour cell `cell` keeps where the light has been, from 1 while the
    /// call runs down to 0 after [`AFTERGLOW`].
    #[must_use]
    pub fn lingers(&self, cell: u16, width: u16) -> f32 {
        let since_end = self.age.saturating_sub(self.ran);
        let left = 1.0 - since_end.div_duration_f32(AFTERGLOW).min(1.0);

        left * self.reached(cell, width)
    }

    /// The crossing that a call still running once its stroke is over goes on with.
    fn crossing_after(&self, width: u16) -> Option<Self> {
        let stroke_ends = self.starts_at(width) + Duration::from_secs_f32(self.stroke_length()?);
        let crossing = self.after(stroke_ends).filter(|_| self.ran > stroke_ends)?;

        Some(Self {
            motion: Motion::Cross,
            ..crossing
        })
    }

    /// How long its stroke changes the row from its start, in seconds; `None` for a crossing.
    fn stroke_length(&self) -> Option<f32> {
        match self.motion {
            Motion::Cross => None,
            Motion::Write => Some(WRITE + HOLD + COOL),
            Motion::Strike => Some(STRIKE + STRUCK_HOLD + COOL),
            Motion::Land => Some(HOLD + COOL),
            Motion::Press(_) => Some(PRESS + HOLD + COOL),
        }
    }

    /// How long into `age` its stroke over an icon and name `width` cells wide starts.
    fn starts_at(&self, width: u16) -> Duration {
        match self.motion {
            Motion::Press(_) => press_starts(self.waits, width),
            Motion::Cross | Motion::Write | Motion::Strike | Motion::Land => self.waits,
        }
    }

    /// How long ago its stroke started, in seconds; negative while it waits.
    fn since_start(&self, width: u16) -> f32 {
        self.age.as_secs_f32() - self.starts_at(width).as_secs_f32()
    }

    fn writing(&self, cell: u16, width: u16) -> Lighting {
        let since = self.since_start(width);
        if since < 0.0 {
            return Lighting {
                hidden: 1.0,
                ..Lighting::default()
            };
        }

        let x = f32::from(cell);
        let edge = eased(since / WRITE) * (f32::from(width) + 3.2) - 0.5;
        let written = smooth((edge - x) / 1.6);
        let heat = cooling(since - WRITE, HOLD);
        let point = if since < WRITE {
            falloff(edge - x, POINT)
        } else {
            0.0
        };

        Lighting {
            tint: heat,
            glow: point.max(0.8 * written * heat),
            hidden: 1.0 - written,
            ..Lighting::default()
        }
    }

    fn striking(&self, cell: u16, width: u16) -> Lighting {
        let since = self.since_start(width);
        if since < 0.0 {
            return Lighting {
                is_unstruck: true,
                ..Lighting::default()
            };
        }

        let (x, end) = (f32::from(cell), f32::from(width) + 1.0);
        let edge = end - eased(since / STRIKE) * end;
        let is_unstruck = x < edge;
        let heat = cooling(since - STRIKE, STRUCK_HOLD);
        let point = if since < STRIKE {
            falloff(x - edge, POINT)
        } else {
            0.0
        };
        let struck = if is_unstruck { 0.0 } else { 0.7 * heat };

        Lighting {
            tint: heat,
            glow: point.max(struck),
            is_unstruck,
            ..Lighting::default()
        }
    }

    fn landing(&self, width: u16) -> Lighting {
        let since = self.since_start(width);
        if since < 0.0 {
            return Lighting {
                hidden: PLACEHOLDER,
                ..Lighting::default()
            };
        }

        let heat = cooling(since, HOLD);
        Lighting {
            tint: heat,
            glow: 0.9 * heat,
            ..Lighting::default()
        }
    }

    fn pressing(&self, weight: f32, cell: u16, width: u16) -> Lighting {
        let crossing = self.crossing(cell, width);
        let since = self.since_start(width);
        if since < 0.0 {
            return crossing;
        }

        let heat = cooling(since - PRESS, HOLD);
        let pressed = smooth(since / PRESS);
        let lifted = 1.0 - pressed;
        Lighting {
            tint: crossing.tint.max(pressed) * heat,
            glow: (crossing.glow * lifted).max(weight * pressed * heat),
            ..Lighting::default()
        }
    }

    /// How far a crossing light's first pass has come to `cell`, from 0 to 1.
    fn arrived(&self, cell: u16, width: u16) -> f32 {
        let age = self.age.as_secs_f32();
        if age >= pass(width) {
            return 1.0;
        }

        smooth((SPEED * age - REACH - f32::from(cell) - 0.5) / REACH + 1.0)
    }

    fn crossing(&self, cell: u16, width: u16) -> Lighting {
        let (age, ran) = (self.age.as_secs_f32(), self.ran.as_secs_f32());
        let (pass, out_at) = (pass(width), self.out_at(width));
        let x = f32::from(cell) + 0.5;
        let is_arriving = age < pass;

        // The first pass always finishes. On a later one the light rolls to a stop as it fades.
        let since_end = if is_arriving {
            0.0
        } else {
            (age - ran).clamp(0.0, FADE)
        };
        let moved = age.min(ran.max(pass)) + since_end - since_end * since_end / (2.0 * FADE);
        let middle = SPEED * (moved % pass) - REACH;

        let settled = smooth((age - out_at) / SETTLE);
        let left = if age < out_at {
            1.0 - smooth(since_end / FADE)
        } else {
            0.0
        };

        Lighting {
            tint: self.arrived(cell, width) * (1.0 - settled),
            glow: falloff(x - middle, REACH) * left,
            is_marked: left > 0.0 && (x - middle).abs() < 1.5 && is_letter(cell, width),
            ..Lighting::default()
        }
    }

    /// When the light itself is out, in seconds from the touch.
    fn out_at(&self, width: u16) -> f32 {
        let (ran, pass) = (self.ran.as_secs_f32(), pass(width));
        if ran < pass { pass } else { ran + FADE }
    }
}

/// How long after a light starts it presses an icon and name `width` cells wide, when it `waits` at
/// least so long: once it has almost crossed to the name's end.
#[must_use]
pub fn press_starts(waits: Duration, width: u16) -> Duration {
    let crossed = (f32::from(width) + REACH) / SPEED - PRESS;

    waits.max(Duration::from_secs_f32(crossed))
}

/// How long a shimmer takes to cross an icon and name `width` cells wide, in seconds.
fn pass(width: u16) -> f32 {
    (f32::from(width) + 2.0 * REACH) / SPEED
}

/// The most cells a file's name can take, which is no more than its bytes: macOS allows 255 UTF-16
/// units, of up to three bytes each.
const LONGEST_NAME: u16 = 255 * 3;

/// The longest a shimmer can outlast its call, on a row its light reaches at once.
#[must_use]
pub fn longest_light() -> Duration {
    Duration::from_secs_f32(pass(ICON_WIDTH + LONGEST_NAME) + FADE + SETTLE)
}

/// How strongly an edit that changed `lines` lines presses, from 0 to 1: a hundred or more press
/// fully, and each tenth of that presses less by the same step.
#[must_use]
pub fn weight(lines: u64) -> f32 {
    let lines = f32::from(u16::try_from(lines).unwrap_or(u16::MAX).max(1));

    (0.4 + 0.3 * lines.log10()).min(1.0)
}

/// What a count that runs from `from` to `to` says `since` it began: a count that goes down is right
/// at once.
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "a count on its way, which ends on `to` itself"
)]
pub fn counted(from: u64, to: u64, since: Duration) -> u64 {
    if since >= COUNT || from >= to {
        return to;
    }

    let part = eased(since.div_duration_f32(COUNT));
    from + ((to - from) as f32 * part) as u64
}

/// How warm a light still is `since` seconds after its stroke ended, from 1 to 0, when it stays
/// for `hold` before it cools.
fn cooling(since: f32, hold: f32) -> f32 {
    1.0 - smooth((since - hold) / COOL)
}

/// From 0 to 1 as `t` goes from 0 to 1, fast and then slower.
fn eased(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// From 0 to 1 as `t` goes from 0 to 1, starting and stopping gently.
pub(super) fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A raised cosine: 1 at the light's middle, 0 from `reach` on.
fn falloff(distance: f32, reach: f32) -> f32 {
    f32::midpoint(1.0, (PI * (distance.abs() / reach).min(1.0)).cos())
}

fn is_letter(cell: u16, width: u16) -> bool {
    (ICON_WIDTH..width).contains(&cell)
}

/// A ground fades at the icon and past the name, so it has no edge.
fn envelope(cell: u16, width: u16) -> f32 {
    match cell {
        0 => 0.60,
        1 => 0.85,
        _ if cell < width => 1.0,
        _ if cell == width => 0.45,
        _ if cell == width + 1 => 0.15,
        _ => 0.0,
    }
}

/// What a light of one colour draws in on one ground.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Light {
    /// The terminal's text colour.
    text: Rgb,
    /// The ground without the light.
    ground: Rgb,
    colour: Rgb,
    /// The ground at the light's strongest.
    glow: Rgb,
}

impl Shades {
    /// A light of `colour` on `ground`; `None` while the terminal's colours are unknown.
    #[must_use]
    pub fn light(&self, ground: Ground, colour: Color) -> Option<Light> {
        let shade = self.shade(Ground::Plain, ground)?;
        let plain = self.shade(Ground::Plain, Ground::Plain)?;
        let colour = rgb(shade.text(colour, plain), shade.text);

        // A ground dimmed until text reads on it looks grey, so it gains the colour it lost.
        let dimmed = 100 - room(shade.ground, colour, shade.text);
        let vivid = saturated(colour, dimmed);
        let most = room(shade.ground, vivid, shade.text);

        Some(Light {
            text: shade.text,
            ground: shade.ground,
            colour,
            glow: mix(shade.ground, vivid, most),
        })
    }
}

impl Light {
    /// How `cell` draws under the light, on a row whose own ground is `row`. The light covers any
    /// other already on the cell as its own colour arrives.
    #[must_use]
    pub fn over(&self, look: Lighting, cell: &Cell, row: Color) -> Style {
        let (tint, glow) = (percent(look.tint), percent(look.glow));
        let row_ground = rgb(row, self.ground);
        let own = rgb(cell.fg, self.text);

        let uncovered = mix(rgb(cell.bg, self.ground), row_ground, tint);
        let ground = mix(uncovered, self.glow, glow);

        let mut text = mix(own, readable(self.colour, self.text, ground), tint);
        // What read before the light still reads under it; a shape, such as an icon, comes up to
        // that as the light arrives.
        if contrast(own, row_ground) >= MIN_CONTRAST {
            text = readable(text, self.text, ground);
        }
        let text = mix(text, ground, percent(look.hidden));

        let ground = if ground == row_ground {
            row
        } else {
            Color::from(ground)
        };

        let mut style = Style::new().fg(Color::from(text)).bg(ground);
        if look.is_unstruck {
            style = style.remove_modifier(Modifier::CROSSED_OUT);
        }
        if look.tint < 0.5 {
            return style;
        }
        style
            .add_modifier(Modifier::BOLD)
            .remove_modifier(Modifier::ITALIC)
    }
}

/// How far `ground` can go to `colour` while `text` reads on it, in percent.
fn room(ground: Rgb, colour: Rgb, text: Rgb) -> u16 {
    let reads = |percent| contrast(text, mix(ground, colour, percent)) >= MIN_CONTRAST;
    let (mut most, mut too_far) = (0, 101);
    while too_far - most > 1 {
        let middle = u16::midpoint(most, too_far);
        if reads(middle) {
            most = middle;
        } else {
            too_far = middle;
        }
    }
    most
}

/// `colour` with its lesser channels moved `percent` further from its greatest.
fn saturated(colour: Rgb, percent: u16) -> Rgb {
    let greatest = colour.into_iter().max().unwrap_or_default();
    let further = |channel: u8| {
        let away = u16::from(greatest - channel) * percent / 100;
        channel.saturating_sub(u8::try_from(away).unwrap_or(u8::MAX))
    };
    colour.map(further)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a share from 0 to 1 is 0 to 100 percent"
)]
fn percent(share: f32) -> u16 {
    (share * 100.0).round() as u16
}

/// `colour` in red, green and blue; `reset` for the terminal's default.
pub(super) fn rgb(colour: Color, reset: Rgb) -> Rgb {
    if let Color::Rgb(red, green, blue) = colour {
        [red, green, blue]
    } else {
        reset
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The icon and name of `src`, of `session.rs`, and of a name that fills a narrow pane.
    const WIDTHS: [u16; 3] = [5, 12, 32];
    const LONG: Duration = Duration::from_secs(120);

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    fn shimmer(age: Duration, ran: Duration) -> Shimmer {
        stroke(Motion::Cross, age, ran)
    }

    /// A light that makes `motion` from the start of its call.
    fn stroke(motion: Motion, age: Duration, ran: Duration) -> Shimmer {
        Shimmer {
            colour: Color::Yellow,
            age,
            ran,
            motion,
            waits: Duration::ZERO,
        }
    }

    /// How each cell of an icon and name looks, `age` ms into `motion` for a call that has ended.
    fn stroke_looks(motion: Motion, age: u64, width: u16) -> Vec<Lighting> {
        let shimmer = stroke(motion, ms(age), Duration::ZERO);
        (0..width).map(|cell| shimmer.look(cell, width)).collect()
    }

    fn glows(looks: &[Lighting]) -> Vec<f32> {
        looks.iter().map(|look| look.glow).collect()
    }

    #[test]
    fn a_new_name_is_written_from_its_start_within_a_quarter_second() {
        for width in WIDTHS {
            let hidden = |age| {
                let looks = stroke_looks(Motion::Write, age, width);
                looks.iter().map(|look| look.hidden).collect::<Vec<_>>()
            };

            let half_way = hidden(40);
            assert!(half_way.is_sorted(), "{half_way:?}");
            assert!(half_way[0] < 0.1, "{half_way:?}");
            assert!(half_way[usize::from(width) - 1] > 0.9, "{half_way:?}");
            assert!(hidden(250).iter().all(|&hidden| hidden <= 0.0), "{width}");
        }
    }

    #[test]
    fn a_deleted_name_is_struck_from_its_end_within_a_fifth_of_a_second() {
        for width in WIDTHS {
            let unstruck = |age| {
                let looks = stroke_looks(Motion::Strike, age, width);
                looks.iter().filter(|look| look.is_unstruck).count()
            };
            let half_way = stroke_looks(Motion::Strike, 40, width);

            assert!(half_way.is_sorted_by_key(|look| !look.is_unstruck));
            assert_eq!(unstruck(0), usize::from(width));
            assert!((1..usize::from(width)).contains(&unstruck(40)), "{width}");
            assert_eq!(unstruck(200), 0, "{width}");
        }
    }

    #[test]
    fn a_stroke_waits_its_turn_with_the_row_as_it_was_before() {
        let waiting = |motion| {
            let waits = ms(120);
            let shimmer = Shimmer {
                waits,
                ..stroke(motion, ms(100), Duration::ZERO)
            };
            (2..12)
                .map(|cell| shimmer.look(cell, 12))
                .collect::<Vec<_>>()
        };

        let written = waiting(Motion::Write);
        assert!(written.iter().all(|look| look.hidden >= 1.0));
        assert!(written.iter().all(|look| look.glow <= 0.0));
        let struck = waiting(Motion::Strike);
        assert!(struck.iter().all(|look| look.is_unstruck));
        assert!(struck.iter().all(|look| look.glow <= 0.0));
        let landed = waiting(Motion::Land);
        assert!(landed.iter().all(|look| (0.5..0.9).contains(&look.hidden)));
    }

    #[test]
    fn a_bigger_edit_glows_harder_in_the_same_time() {
        let (small, large) = (Motion::Press(weight(2)), Motion::Press(weight(400)));
        let strongest = |motion| {
            // By then the light that crosses first is off the fourth cell.
            let frames = (900..2_500).step_by(16);
            let glows = frames.map(|age| stroke_looks(motion, age, 12)[4].glow);
            glows.fold(0.0, f32::max)
        };
        let out_at = |motion| {
            let is_lit = |&age: &u64| stroke(motion, ms(age), Duration::ZERO).is_lit(12);
            (0..5_000).find(|age| !is_lit(age))
        };

        assert!(strongest(large) > 0.95);
        assert!(strongest(small) < strongest(large) * 0.6);
        assert!(strongest(small) > 0.3);
        assert_eq!(out_at(small), out_at(large));
    }

    #[test]
    fn an_edits_light_crosses_the_name_before_it_presses_it() {
        // The light's middle is at the last of 12 cells 1 s after it starts.
        for (waits, presses_from) in [(200, 900), (1_500, 1_500)] {
            for age in (0..presses_from).step_by(33) {
                let press = Shimmer {
                    waits: ms(waits),
                    ..stroke(Motion::Press(1.0), ms(age), ms(50))
                };
                let crossing = shimmer(ms(age), ms(50));
                for cell in 0..12 {
                    assert_eq!(press.look(cell, 12), crossing.look(cell, 12), "{age} ms");
                }
            }

            let pressed = Shimmer {
                waits: ms(waits),
                ..stroke(Motion::Press(1.0), ms(presses_from + 200), ms(50))
            };
            assert!((2..10).all(|cell| pressed.look(cell, 12).glow > 0.9));
        }
    }

    #[test]
    fn a_call_that_outlasts_its_stroke_goes_on_crossing_the_name() {
        for motion in [Motion::Write, Motion::Land] {
            let glows_at = |age| {
                let shimmer = stroke(motion, ms(age), LONG);
                (0..12)
                    .map(|cell| shimmer.look(cell, 12))
                    .collect::<Vec<_>>()
            };

            let frames: Vec<_> = (10_000..13_000).step_by(33).map(glows_at).collect();

            for cell in ICON_WIDTH..12 {
                let most = brightest(&frames, cell);
                assert!(most > 0.95, "{most} on cell {cell} of {motion:?}");
            }
            assert!(frames.iter().flatten().all(|look| look.hidden <= 0.0));
        }
    }

    #[test]
    fn a_moved_name_lands_lit_whole() {
        let landed = glows(&stroke_looks(Motion::Land, 16, 12));

        assert!(landed[2..].iter().all(|&glow| glow > 0.8), "{landed:?}");
    }

    /// How each cell the light can reach looks, `age` into a call that ran `ran`.
    fn looks(age: Duration, ran: Duration, width: u16) -> Vec<Lighting> {
        (0..width + SPILL)
            .map(|cell| shimmer(age, ran).look(cell, width))
            .collect()
    }

    /// The looks of the first `for_ms` of a call that ran `ran`, 33 ms apart.
    fn frames(for_ms: u64, ran: Duration, width: u16) -> Vec<Vec<Lighting>> {
        (0..for_ms / 33)
            .map(|frame| looks(ms(frame * 33), ran, width))
            .collect()
    }

    fn brightest(frames: &[Vec<Lighting>], cell: u16) -> f32 {
        frames
            .iter()
            .map(|looks| looks[usize::from(cell)].glow)
            .fold(0.0, f32::max)
    }

    #[test]
    fn the_light_crosses_the_letters_in_turn() {
        let first_pass = frames(900, LONG, 12);
        let brightest_at = |cell: usize| {
            let glow = |frame: &usize| first_pass[*frame][cell].glow;
            (0..first_pass.len()).max_by(|a, b| glow(a).total_cmp(&glow(b)))
        };

        let order: Vec<_> = (2..8).map(brightest_at).collect();

        assert!(order.is_sorted() && order[0] < order[5], "{order:?}");
    }

    #[test]
    fn a_running_call_is_lit_again_and_again() {
        for width in WIDTHS {
            let last_two_seconds = frames(60_000, LONG, width).split_off(1_720);
            for cell in ICON_WIDTH..width {
                let most = brightest(&last_two_seconds, cell);
                assert!(most > 0.95, "{most} on cell {cell} of {width}");
            }
        }
    }

    #[test]
    fn no_light_outlasts_its_call_by_more_than_the_longest() {
        for ran in [Duration::ZERO, ms(5_000), LONG] {
            assert!(!shimmer(ran + longest_light(), ran).is_lit(ICON_WIDTH + LONGEST_NAME));
        }

        let nearly = longest_light().mul_f32(0.98);
        assert!(shimmer(nearly, Duration::ZERO).is_lit(ICON_WIDTH + LONGEST_NAME));
    }

    #[test]
    fn a_quick_call_still_lights_every_letter() {
        for width in WIDTHS {
            let frames = frames(6_000, ms(40), width);
            for cell in ICON_WIDTH..width {
                let most = brightest(&frames, cell);
                assert!(most > 0.95, "{most} on cell {cell} of {width}");
            }
        }
    }

    #[test]
    fn a_light_past_its_first_pass_goes_out_300_ms_after_its_call_ends() {
        for width in WIDTHS {
            for ran in (3_000..6_000).step_by(70).map(ms) {
                let out = looks(ran + ms(300), ran, width);

                assert!(out.iter().all(|look| look.glow == 0.0), "{ran:?} {width}");
                assert!(out.iter().all(|look| !look.is_marked), "{ran:?} {width}");
            }
        }
    }

    #[test]
    fn the_name_settles_once_its_light_is_out() {
        for width in WIDTHS {
            let tint = |after: u64| looks(ms(4_000 + after), ms(4_000), width)[4].tint;

            let tints = [0, 300, 400, 500, 600, 700, 760].map(tint);

            assert!(tints[..2].iter().all(|&tint| tint > 0.99), "{tints:?}");
            assert!(tints[1..].is_sorted_by(|one, next| one > next), "{tints:?}");
            assert!(tints[6] == 0.0, "{tints:?}");
        }
    }

    #[test]
    fn a_name_stays_warm_behind_its_light_and_cools_once_its_call_ends() {
        for (motion, ran) in [
            (Motion::Cross, ms(40)),
            (Motion::Cross, ms(4_000)),
            (Motion::Write, ms(40)),
            (Motion::Strike, ms(40)),
            (Motion::Land, ms(40)),
            (Motion::Press(0.5), ms(40)),
        ] {
            let warmth = |after| stroke(motion, ran + after, ran).warmth(4, 12);
            let case = format!("{motion:?} for {ran:?}");

            if motion != Motion::Land {
                assert_eq!(stroke(motion, ms(0), ran).warmth(11, 12), 0.0, "{case}");
            }
            let cooling: Vec<f32> = (1..=8).map(|second| warmth(ms(second * 1_000))).collect();
            assert!(cooling[0] > 0.2, "{case}: {cooling:?}");
            assert!(
                cooling.is_sorted_by(|one, next| one > next),
                "{case}: {cooling:?}"
            );
            assert_eq!(warmth(AFTERGLOW), 0.0, "{case}");
            assert!(stroke(motion, ran + ms(7_900), ran).is_lit(12), "{case}");
            assert!(!stroke(motion, ran + AFTERGLOW, ran).is_lit(12), "{case}");
        }
        assert!(
            shimmer(ms(60_000), LONG).warmth(4, 12) > 0.3,
            "while it runs"
        );
    }

    #[test]
    fn it_moves_for_as_long_as_it_changes_a_cell() {
        for width in WIDTHS {
            for (motion, ran) in [
                (Motion::Cross, 40),
                (Motion::Cross, 900),
                (Motion::Cross, 4_000),
                (Motion::Write, 40),
                (Motion::Strike, 40),
                (Motion::Land, 40),
                (Motion::Press(0.5), 40),
            ] {
                for age in (33..8_000).step_by(33).map(ms) {
                    let shimmer = stroke(motion, age, ms(ran));
                    let changes = (0..width + SPILL)
                        .any(|cell| shimmer.look(cell, width) != Lighting::default());

                    assert_eq!(
                        shimmer.is_moving(width),
                        changes,
                        "{motion:?} for {ran} ms on {width} cells at {age:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn no_cell_jumps_from_one_frame_to_the_next() {
        for width in WIDTHS {
            for ran in (40..5_000).step_by(90).map(ms) {
                let frames = frames(8_000, ran, width);
                for (at, pair) in frames.windows(2).enumerate() {
                    for (one, next) in pair[0].iter().zip(&pair[1]) {
                        let step = (one.tint - next.tint)
                            .abs()
                            .max((one.glow - next.glow).abs());
                        assert!(step < 0.35, "{step} in frame {at}, {ran:?} on {width}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_three_letter_name_glows_and_dims_as_one() {
        let frames = frames(3_000, LONG, 5);
        let letters = |looks: &Vec<Lighting>| [2, 3, 4].map(|cell: usize| looks[cell].glow);

        let glows = frames
            .iter()
            .filter(|looks| letters(looks).iter().all(|&glow| glow > 0.85));
        let is_dark = |looks: &&Vec<Lighting>| letters(looks).iter().all(|&glow| glow < 0.1);

        assert!(glows.count() > 3);
        assert!(frames[30..].iter().filter(is_dark).count() > 3);
    }

    /// The shades on Van Helsing, a dark theme of pale colours.
    fn van_helsing() -> Shades {
        Shades::new(&crate::theme::tests::van_helsing())
    }

    const FULL: Lighting = Lighting {
        tint: 1.0,
        glow: 1.0,
        is_marked: false,
        hidden: 0.0,
        is_unstruck: false,
    };

    fn saturation(colour: Rgb) -> f64 {
        let (most, least) = (colour.iter().max().unwrap(), colour.iter().min().unwrap());
        f64::from(most - least) / f64::from(*most)
    }

    /// Yellow held down to a ground that white letters read on is olive, and here it must still
    /// say yellow.
    #[test]
    fn a_ground_is_as_colourful_as_its_light() {
        for (colour, own) in [
            (Color::Red, [0xff, 0x95, 0x80]),
            (Color::Green, [0x8a, 0xff, 0x80]),
            (Color::Yellow, [0xff, 0xff, 0x80]),
            (Color::Blue, [0x95, 0x80, 0xff]),
            (Color::Cyan, [0x80, 0xff, 0xea]),
        ] {
            let light = van_helsing().light(Ground::Plain, colour).unwrap();

            let ground = light.over(FULL, &Cell::new("a"), Color::Reset).bg.unwrap();

            let ground = rgb(ground, [0; 3]);
            assert!(
                saturation(ground) > saturation(own),
                "{colour:?} {ground:?}"
            );
        }
    }

    #[test]
    fn a_yellow_lights_letters_stay_yellow() {
        let light = van_helsing().light(Ground::Plain, Color::Yellow).unwrap();

        for glow in [0.0, 0.3, 0.6] {
            let letter = light.over(Lighting { glow, ..FULL }, &Cell::new("a"), Color::Reset);

            assert_eq!(letter.fg, Some(Color::Rgb(0xff, 0xff, 0x80)), "{glow}");
        }
    }
    #[test]
    fn hidden_text_sinks_into_the_ground_the_light_gives_it() {
        let light = van_helsing().light(Ground::Plain, Color::Green).unwrap();
        let gap = |hidden| {
            let look = Lighting { hidden, ..FULL };
            let drawn = light.over(look, &Cell::new("a"), Color::Reset);
            let [text, ground] = [drawn.fg, drawn.bg].map(|colour| rgb(colour.unwrap(), [0; 3]));
            contrast(text, ground)
        };

        assert!(gap(0.0) >= MIN_CONTRAST);
        assert!(gap(0.7) < gap(0.0));
        assert!(gap(1.0) < 1.01);
    }

    #[test]
    fn a_name_is_whole_until_the_line_reaches_it() {
        let light = van_helsing().light(Ground::Plain, Color::Red).unwrap();
        let mut cell = Cell::new("a");
        cell.set_style(Style::new().add_modifier(Modifier::CROSSED_OUT));

        for (is_unstruck, is_struck) in [(true, false), (false, true)] {
            let look = Lighting {
                is_unstruck,
                ..Lighting::default()
            };
            let mut drawn = cell.clone();
            drawn.set_style(light.over(look, &cell, Color::Reset));

            assert_eq!(drawn.modifier.contains(Modifier::CROSSED_OUT), is_struck);
        }
    }
}
