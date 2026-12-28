//! The clock of a short motion, such as a menu opening.

use std::time::{Duration, SystemTime};

/// Times a short motion from the first frame that draws it, however long after its cause that is.
#[derive(Debug, Default)]
pub(super) struct FrameClock {
    started_at: Option<SystemTime>,
}

impl FrameClock {
    pub(super) fn started_at(now: SystemTime) -> Self {
        Self {
            started_at: Some(now),
        }
    }

    /// Starts it at `now`, unless it has started before.
    pub(super) fn start(&mut self, now: SystemTime) {
        self.started_at.get_or_insert(now);
    }

    /// How far into a motion of `length` it is; `None` before its first frame and once it is over.
    pub(super) fn age(&self, now: SystemTime, length: Duration) -> Option<Duration> {
        // The system's clock set back must not leave the motion half done.
        let age = now.duration_since(self.started_at?).ok()?;

        (age < length).then_some(age)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_fs;

    #[test]
    fn a_motion_runs_from_its_first_frame_until_its_length_is_up() {
        const TICK: Duration = Duration::from_millis(1);
        let (first, length) = (test_fs::now(), 100 * TICK);
        let mut clock = FrameClock::default();
        assert_eq!(clock.age(first, length), None, "before its first frame");

        clock.start(first);
        clock.start(first + 40 * TICK);

        for (now, age) in [
            (first, Some(Duration::ZERO)),
            (first + 99 * TICK, Some(99 * TICK)),
            (first + length, None),
            // The system's clock was set back.
            (first - TICK, None),
        ] {
            assert_eq!(clock.age(now, length), age);
        }
    }
}
