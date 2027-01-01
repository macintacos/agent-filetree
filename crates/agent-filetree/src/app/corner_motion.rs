//! The corner on its way from what the last frame said to what it says now: new words and icons come
//! up in place, and an icon that stays slides over and turns to its new colour.

use std::time::{Duration, SystemTime};

use agent_filetree::theme::{self, GLIDES, Shades};
use ratatui::style::Color;

use super::App;
use super::frame_clock::FrameClock;

/// The most cells an icon slides, which is how far one sign lies from the next. The corner changes
/// often, and one that comes from further off would cross the footer each time.
const SLIDE: i32 = 3;

/// One of the corner's icons.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CornerIcon {
    /// The call it stands for; `None` for the icon that opens the activity.
    pub call_id: Option<String>,
    /// How many cells it lies from the pane's last one.
    pub from_end: u16,
    pub colour: Color,
}

/// What the corner says, and where.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CornerRest {
    pub pane_width: u16,
    pub icons: Vec<CornerIcon>,
    /// What its words are about, which outlasts a count of seconds in them.
    pub subject: String,
}

/// How one frame draws the corner.
#[derive(Debug)]
pub struct CornerFrame {
    pub icons: Vec<CornerIcon>,
    /// How far up the words have come, in percent.
    pub words_up: u16,
}

#[derive(Debug, Default)]
pub(super) struct CornerMotion {
    /// What the last frame said; `None` before the first.
    rest: Option<CornerRest>,
    /// Where the icons were drawn when they set out.
    from: Vec<CornerIcon>,
    icons_clock: FrameClock,
    words_clock: FrameClock,
}

impl CornerMotion {
    fn icons(&self, now: SystemTime, shades: &Shades) -> Vec<CornerIcon> {
        let icons = self.rest.iter().flat_map(|rest| &rest.icons);
        let Some(age) = self.icons_clock.age(now, GLIDES) else {
            return icons.cloned().collect();
        };

        icons
            .map(|icon| {
                let from = self.from.iter().find(|from| from.call_id == icon.call_id);
                let up = theme::come_up(age);
                let from_colour = from.map(|from| from.colour);
                let colour = shades.turned(from_colour, icon.colour, up);

                CornerIcon {
                    from_end: from.map_or(icon.from_end, |from| slid(from, icon, age)),
                    colour: colour.unwrap_or(icon.colour),
                    ..icon.clone()
                }
            })
            .collect()
    }
}

/// Where an icon drawn at `from` is, `age` after it set out to `to`, to the nearest cell.
fn slid(from: &CornerIcon, to: &CornerIcon, age: Duration) -> u16 {
    let to = i32::from(to.from_end);
    let distance = (i32::from(from.from_end) - to).clamp(-SLIDE, SLIDE);
    let to_go = i32::try_from(1000 - theme::glided(age, GLIDES)).unwrap_or(0);
    let left = (distance * to_go + 500 * distance.signum()) / 1000;

    u16::try_from(to + left).unwrap_or(0)
}

/// Whether one of `icons` is new since the `last` frame, has another colour or lies more than a cell
/// away, which is as far as a count of seconds that grows a digit moves it.
fn has_change(last: &[CornerIcon], icons: &[CornerIcon]) -> bool {
    icons.iter().any(|icon| {
        last.iter()
            .find(|last| last.call_id == icon.call_id)
            .is_none_or(|last| {
                last.colour != icon.colour || last.from_end.abs_diff(icon.from_end) > 1
            })
    })
}

impl App {
    /// How the frame at `now` draws a corner that rests as `rest`, setting out anew for what has
    /// changed since the last frame. At rest at once with motion off, and in a pane that was resized.
    pub fn settle_corner(&mut self, rest: CornerRest, now: SystemTime) -> CornerFrame {
        let shades = self.shades();
        let moves = self.is_shimmer_on();
        let motion = &mut self.corner_motion;
        let last = motion.rest.take();

        match last.filter(|last| moves && last.pane_width == rest.pane_width) {
            Some(last) => {
                let icons_change = has_change(&last.icons, &rest.icons);
                let subject_changes = last.subject != rest.subject;
                motion.rest = Some(last);
                if icons_change {
                    motion.from = motion.icons(now, &shades);
                    motion.icons_clock = FrameClock::started_at(now);
                }
                if subject_changes {
                    motion.words_clock = FrameClock::started_at(now);
                }
            }
            None => *motion = CornerMotion::default(),
        }
        motion.rest = Some(rest);

        CornerFrame {
            icons: motion.icons(now, &shades),
            words_up: motion
                .words_clock
                .age(now, GLIDES)
                .map_or(100, theme::come_up),
        }
    }

    pub(super) fn is_corner_moving(&self, now: SystemTime) -> bool {
        let clocks = [
            &self.corner_motion.icons_clock,
            &self.corner_motion.words_clock,
        ];

        clocks.iter().any(|clock| clock.age(now, GLIDES).is_some())
    }
}
