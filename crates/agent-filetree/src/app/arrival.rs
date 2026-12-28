//! The tree coming up on a new root.

use std::time::{Duration, SystemTime};

use agent_filetree::theme::{Ground, TREE_ARRIVES};

use super::App;

impl App {
    /// How long the tree has been coming up on a new root; `None` once it is up, and while motion
    /// is off or the terminal's colours are unknown. The first frame that draws it starts its clock.
    pub fn time_arrival(&mut self, now: SystemTime) -> Option<Duration> {
        if let Some(clock) = &mut self.arrival {
            clock.start(now);
        }

        self.arrival_age(now)
    }

    pub(super) fn is_arriving(&self, now: SystemTime) -> bool {
        self.arrival_age(now).is_some()
    }

    fn arrival_age(&self, now: SystemTime) -> Option<Duration> {
        let age = self.arrival.as_ref()?.age(now, TREE_ARRIVES)?;

        self.can_fade().then_some(age)
    }

    /// Whether motion is on and the terminal's colours are known, so one can turn into another.
    pub(super) fn can_fade(&self) -> bool {
        self.is_shimmer_on() && self.shades().colour(Ground::Plain, Ground::Plain).is_some()
    }
}
