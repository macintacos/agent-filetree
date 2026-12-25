//! The tree coming up on a new root.

use std::time::{Duration, SystemTime};

use agent_filetree::theme::{Ground, TREE_ARRIVES};

use super::App;

/// A tree on a new root, from its re-root on.
#[derive(Debug, Default)]
pub(super) struct Arrival {
    /// When a frame first drew it.
    drawn_at: Option<SystemTime>,
}

impl App {
    /// How long the tree has been coming up on a new root; `None` once it is up, and while motion
    /// is off or the terminal's colours are unknown. The first frame that draws it starts its clock.
    pub fn time_arrival(&mut self, now: SystemTime) -> Option<Duration> {
        if let Some(arrival) = &mut self.arrival {
            arrival.drawn_at.get_or_insert(now);
        }

        self.arrival_age(now)
    }

    /// Whether the tree is still coming up on a new root.
    pub(super) fn is_arriving(&self, now: SystemTime) -> bool {
        self.arrival_age(now).is_some()
    }

    fn arrival_age(&self, now: SystemTime) -> Option<Duration> {
        let drawn_at = self.arrival.as_ref()?.drawn_at?;

        // A clock set back must not leave it half up.
        let age = now.duration_since(drawn_at).ok()?;

        let can_fade =
            self.is_shimmer_on() && self.shades().colour(Ground::Plain, Ground::Plain).is_some();

        (can_fade && age < TREE_ARRIVES).then_some(age)
    }
}
