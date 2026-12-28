//! A moved file on its way from its old row to its new one: where it is at a moment, and how warm
//! the trail it leaves still is.

use std::time::Duration;

use super::shimmer::smooth;

/// How long the trail stays on a row the file has passed.
const TRAIL: Duration = Duration::from_millis(200);

/// How long the shortest flight takes, before what each row adds.
const SHORTEST: Duration = Duration::from_millis(120);

/// How much longer a flight takes for each row it passes.
const PER_ROW: Duration = Duration::from_millis(13);

/// The longest a flight takes, however far it goes.
const LONGEST: Duration = Duration::from_millis(280);

/// How long a file takes to fly over `rows` rows.
#[must_use]
pub fn length(rows: usize) -> Duration {
    let rows = u32::try_from(rows).unwrap_or(u32::MAX);

    (SHORTEST + PER_ROW * rows).min(LONGEST)
}

/// A flight that takes `takes`, `age` after it started.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Flight {
    pub age: Duration,
    pub takes: Duration,
}

impl Flight {
    /// How much of the way it has come, from 0 to 1; `None` once it has landed.
    #[must_use]
    pub fn progress(&self) -> Option<f32> {
        (self.age < self.takes).then(|| smooth(self.age.div_duration_f32(self.takes)))
    }

    /// How warm its trail is at `part` of the way, from 1 to 0; 0 where it has yet to come.
    #[must_use]
    pub fn trail(&self, part: f32) -> f32 {
        if part > self.progress().unwrap_or(1.0) {
            return 0.0;
        }
        let since_passed = self.age.saturating_sub(self.takes.mul_f32(reached(part)));

        (1.0 - since_passed.div_duration_f32(TRAIL)).max(0.0)
    }

    /// Whether it has landed and its trail is gone.
    #[must_use]
    pub fn is_over(&self) -> bool {
        self.age >= self.takes + TRAIL
    }
}

/// When [`smooth`] reaches `part`, from 0 to 1.
fn reached(part: f32) -> f32 {
    let part = part.clamp(0.0, 1.0);

    0.5 - ((1.0 - 2.0 * part).asin() / 3.0).sin()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    #[test]
    fn a_longer_way_takes_a_little_longer_and_never_a_third_of_a_second() {
        let lengths = [1, 5, 200].map(length);

        assert!(lengths[0] >= ms(120));
        assert!(lengths.is_sorted());
        assert!(lengths[2] < ms(300));
    }

    #[test]
    fn a_file_leaves_its_trail_where_it_has_been() {
        let flight = |age| Flight {
            age: ms(age),
            takes: ms(200),
        };

        for age in (0..200).step_by(16) {
            let progress = flight(age).progress().unwrap();

            assert!(flight(age).trail(progress) > 0.98, "cold at {age} ms");
            assert_eq!(flight(age).trail(progress + 0.05), 0.0, "ahead at {age} ms");
        }
        assert_eq!(flight(200).progress(), None);
    }

    #[test]
    fn it_is_over_once_the_trail_is_cold() {
        let flight = |age| Flight {
            age: ms(age),
            takes: ms(200),
        };

        assert!(flight(390).trail(1.0) > 0.0 && !flight(390).is_over());
        assert!(flight(401).trail(1.0) == 0.0 && flight(401).is_over());
    }
}
