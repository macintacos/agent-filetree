//! The shimmer, a light that crosses the name the agent works on, and the flash of a denied edit:
//! how far each cell has gone at a moment, and what it draws in.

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

/// How long a flash takes to reach its strongest.
pub const STRIKE: Duration = Duration::from_millis(50);

/// How long a denied edit's row flashes.
pub const FLASH: Duration = Duration::from_millis(700);

/// The blank cells past a name that a light fades out over.
pub const SPILL: u16 = 2;

/// The shimmer of one call on one row at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shimmer {
    /// [`call_color`](super::call_color) of the badge the call leaves.
    pub colour: Color,
    /// How long since the call first touched the row.
    pub age: Duration,
    /// How long the call ran before it ended.
    pub ran: Duration,
}

/// How far a light has taken one cell, each from 0 to 1.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Lighting {
    /// How far the text has gone from the row's own colour to the light's.
    pub tint: f32,
    /// How far the ground has gone to the light's own.
    pub glow: f32,
    /// Whether it is marked where the terminal's colours are unknown: the letters at a shimmer's
    /// middle, and a flash's whole name.
    pub is_marked: bool,
}

impl Shimmer {
    /// The shimmer on a row its light reaches `delay` after the call's touch; `None` until then.
    #[must_use]
    pub fn after(self, delay: Duration) -> Option<Self> {
        let age = self.age.checked_sub(delay)?;
        let ran = self.ran.saturating_sub(delay);
        Some(Self { age, ran, ..self })
    }

    /// Whether it still changes an icon and name `width` cells wide.
    #[must_use]
    pub fn is_lit(&self, width: u16) -> bool {
        self.age.as_secs_f32() < self.out_at(width) + SETTLE
    }

    /// Whether it is still on its first way over an icon and name `width` cells wide.
    #[must_use]
    pub fn is_arriving(&self, width: u16) -> bool {
        self.age.as_secs_f32() < pass(width)
    }

    /// How cell `cell` of an icon and name `width` cells wide looks.
    #[must_use]
    pub fn look(&self, cell: u16, width: u16) -> Lighting {
        let (age, ran) = (self.age.as_secs_f32(), self.ran.as_secs_f32());
        let (pass, out_at) = (pass(width), self.out_at(width));
        let x = f32::from(cell) + 0.5;

        // The first pass always finishes. On a later one the light rolls to a stop as it fades.
        let since_end = if self.is_arriving(width) {
            0.0
        } else {
            (age - ran).clamp(0.0, FADE)
        };
        let moved = age.min(ran.max(pass)) + since_end - since_end * since_end / (2.0 * FADE);
        let middle = SPEED * (moved % pass) - REACH;

        let arrived = if self.is_arriving(width) {
            smooth((middle - x) / REACH + 1.0)
        } else {
            1.0
        };
        let settled = smooth((age - out_at) / SETTLE);
        let left = if age < out_at {
            1.0 - smooth(since_end / FADE)
        } else {
            0.0
        };

        Lighting {
            tint: arrived * (1.0 - settled),
            glow: falloff(x - middle) * left * envelope(cell, width),
            is_marked: left > 0.0 && (x - middle).abs() < 1.5 && is_letter(cell, width),
        }
    }

    /// When the light itself is out, in seconds from the touch.
    fn out_at(&self, width: u16) -> f32 {
        let (ran, pass) = (self.ran.as_secs_f32(), pass(width));
        if ran < pass { pass } else { ran + FADE }
    }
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

/// How cell `cell` of an icon and name `width` cells wide looks `age` after its edit was denied.
#[must_use]
pub fn flash(age: Duration, cell: u16, width: u16) -> Lighting {
    let [age, strike, flash] = [age, STRIKE, FLASH].map(|time| time.as_secs_f32());
    let left = 1.0 - (age - strike) / (flash - strike);
    let force = (age / strike).min(left.max(0.0).powf(1.8));

    Lighting {
        tint: smooth(force * 2.5),
        glow: force * envelope(cell, width),
        is_marked: age < flash && is_letter(cell, width),
    }
}

/// From 0 to 1 as `t` goes from 0 to 1, starting and stopping gently.
fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A raised cosine: 1 at the light's middle, 0 from [`REACH`] on.
fn falloff(distance: f32) -> f32 {
    f32::midpoint(1.0, (PI * (distance.abs() / REACH).min(1.0)).cos())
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

        let ground = if ground == row_ground {
            row
        } else {
            Color::from(ground)
        };

        let style = Style::new().fg(Color::from(text)).bg(ground);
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
        Shimmer {
            colour: Color::Yellow,
            age,
            ran,
        }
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
    fn it_is_lit_for_as_long_as_it_changes_a_cell() {
        for width in WIDTHS {
            for ran in [40, 900, 4_000].map(ms) {
                for age in (33..8_000).step_by(33).map(ms) {
                    let looks = looks(age, ran, width);
                    let changes = looks.iter().any(|look| *look != Lighting::default());
                    let is_lit = shimmer(age, ran).is_lit(width);

                    assert_eq!(is_lit, changes, "{ran:?} on {width} cells at {age:?}");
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

    #[test]
    fn a_flash_strikes_the_whole_name_at_once_and_dies_away() {
        let glow = |age| {
            let letters = (ICON_WIDTH..12).map(|cell| flash(ms(age), cell, 12).glow);
            let glows: Vec<f32> = letters.collect();
            assert!(
                glows.iter().all(|glow| (glow - glows[0]).abs() < 1e-6),
                "{glows:?}"
            );
            glows[0]
        };

        let glows = [50, 150, 250, 350, 450, 550, 650, 700].map(glow);

        assert!(glows[0] > 0.99, "{glows:?}");
        assert!(glows.is_sorted_by(|one, next| one > next), "{glows:?}");
        assert!(glows[7] < 0.001, "{glows:?}");
    }

    /// The shades on Van Helsing, a dark theme of pale colours.
    fn van_helsing() -> Shades {
        Shades::new(&crate::theme::tests::van_helsing())
    }

    const FULL: Lighting = Lighting {
        tint: 1.0,
        glow: 1.0,
        is_marked: false,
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
}
