//! When git is read next: at once for a change after a quiet time, less often the longer a burst
//! or a silence lasts.

use std::time::{Duration, Instant};

/// How much reading may run ahead of its share of the time, so that a change after a quiet time
/// is read at once.
const AHEAD: Duration = Duration::from_secs(1);

/// The longest wait for a poll, as a multiple of the shortest.
const LONGEST: u32 = 60;
/// The same while the pane has the focus.
const LONGEST_FOCUSED: u32 = 6;

/// How soon a change must show, and whether one can come without an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attention {
    /// The pane has the focus, or its terminal does not say.
    pub is_focused: bool,
    /// The watcher sees every file of the work tree.
    pub is_watched: bool,
}

/// What the reads so far say about when the next one starts.
#[derive(Debug)]
pub(super) struct Pace {
    /// The shortest wait for a poll.
    poll: Duration,
    /// The wait for the next poll, which doubles each time one finds nothing.
    wait: Duration,
    poll_at: Instant,
    /// When the last read ended.
    read_at: Instant,
    /// The reading time by then that no rest had made up for.
    debt: Duration,
    attention: Attention,
}

impl Pace {
    pub(super) fn new(poll: Duration, attention: Attention, now: Instant) -> Self {
        Self {
            poll,
            wait: poll,
            poll_at: now + poll,
            read_at: now,
            debt: Duration::ZERO,
            attention,
        }
    }

    /// When the next read starts: a poll, or earlier one that `is_asked` for.
    pub(super) fn next_read(&self, is_asked: bool) -> Instant {
        let affordable = self.read_at + self.debt.saturating_sub(AHEAD) * self.rest();
        if is_asked {
            return affordable;
        }

        let longest = match self.attention {
            Attention {
                is_focused: true,
                is_watched: false,
            } => 1,
            Attention {
                is_focused: true, ..
            } => LONGEST_FOCUSED,
            Attention { .. } => LONGEST,
        };

        self.poll_at
            .min(self.read_at + self.poll * longest)
            .max(affordable)
    }

    /// Notes a read from `started` to `ended`, and whether it `is_news`: asked for, or a poll that
    /// found a change.
    pub(super) fn note_read(&mut self, started: Instant, ended: Instant, is_news: bool) {
        let rested = started.saturating_duration_since(self.read_at) / self.rest();
        self.debt = self.debt.saturating_sub(rested) + (ended - started);
        self.read_at = ended;

        self.wait = if is_news {
            self.poll
        } else {
            (self.wait * 2).min(self.poll * LONGEST)
        };
        self.poll_at = ended + self.wait;
    }

    /// Polls soon after `now`, because a change may have come without its event.
    pub(super) fn expect_change(&mut self, now: Instant) {
        self.wait = self.poll;
        self.poll_at = self.poll_at.min(now + self.poll);
    }

    /// Follows `attention`, polling at once for a pane that got the focus after a longer wait than
    /// the shortest.
    pub(super) fn attend(&mut self, attention: Attention) {
        if attention.is_focused && !self.attention.is_focused {
            self.expect_change(self.read_at);
        }

        self.attention = attention;
    }

    /// Lets the next read start at once, because it is of another root.
    pub(super) fn start_over(&mut self) {
        self.debt = Duration::ZERO;
    }

    /// How long reading rests for each moment it takes: a fifth of the time goes to it at most, a
    /// twentieth while the pane is out of focus.
    fn rest(&self) -> u32 {
        if self.attention.is_focused { 4 } else { 19 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const POLL: Duration = Duration::from_secs(5);
    /// What a read takes in a repo of 20,000 files.
    const READ: Duration = Duration::from_millis(80);
    const MINUTE: Duration = Duration::from_mins(1);

    const FOCUSED: Attention = Attention {
        is_focused: true,
        is_watched: true,
    };
    const UNFOCUSED: Attention = Attention {
        is_focused: false,
        is_watched: true,
    };

    /// Reads for `length` from `start`, asked to by a change every `every`, and returns when each
    /// read started.
    fn reads(
        pace: &mut Pace,
        start: Instant,
        length: Duration,
        every: Option<Duration>,
    ) -> Vec<Instant> {
        let mut reads = Vec::new();
        let mut now = start;
        let mut change = every.map(|_| start);
        loop {
            let is_asked = change.is_some_and(|change| change <= now);
            let due = pace.next_read(is_asked).max(now);
            // A change to come may ask for a read before the poll.
            let next = change
                .filter(|_| !is_asked)
                .map_or(due, |change| due.min(change));
            if next >= start + length {
                return reads;
            }
            if next < due {
                now = next;
                continue;
            }

            reads.push(due);
            now = due + READ;
            pace.note_read(due, now, is_asked);
            while let (Some(at), Some(every)) = (change, every)
                && at <= due
            {
                change = Some(at + every);
            }
        }
    }

    #[test]
    fn a_change_after_a_quiet_time_is_read_at_once() {
        for attention in [FOCUSED, UNFOCUSED] {
            let start = Instant::now();
            let mut pace = Pace::new(POLL, attention, start);
            reads(&mut pace, start, MINUTE * 10, None);

            // An edit, its commit and a push, one straight after the other.
            let mut now = start + MINUTE * 11;
            for _ in 0..3 {
                assert!(pace.next_read(true) <= now, "{attention:?}");
                pace.note_read(now, now + READ, true);
                now += READ;
            }
        }
    }

    #[test]
    fn a_long_burst_leaves_reading_its_share_of_the_time() {
        for (attention, share) in [(FOCUSED, 5), (UNFOCUSED, 20)] {
            let start = Instant::now();
            let mut pace = Pace::new(POLL, attention, start);

            let reads = reads(
                &mut pace,
                start,
                MINUTE * 5,
                Some(Duration::from_millis(100)),
            );

            let reading = READ * u32::try_from(reads.len()).unwrap();
            assert!(
                reading <= AHEAD + MINUTE * 5 / share + READ,
                "{attention:?}: {reading:?}"
            );
            let longest_wait = reads.windows(2).map(|pair| pair[1] - pair[0]).max();
            assert!(
                longest_wait <= Some(READ * share + READ),
                "{longest_wait:?}"
            );
        }
    }

    #[test]
    fn a_quiet_hour_polls_less_and_less() {
        for (attention, most) in [(FOCUSED, 125), (UNFOCUSED, 18)] {
            let start = Instant::now();
            let mut pace = Pace::new(POLL, attention, start);

            let polls = reads(&mut pace, start, MINUTE * 60, None);

            assert!(polls.len() <= most, "{attention:?}: {}", polls.len());
        }
    }

    #[test]
    fn a_focused_pane_polls_steadily_for_changes_that_have_no_event() {
        let start = Instant::now();
        let attention = Attention {
            is_focused: true,
            is_watched: false,
        };
        let mut pace = Pace::new(POLL, attention, start);

        let polls = reads(&mut pace, start, MINUTE * 10, None);

        assert!(
            polls
                .windows(2)
                .all(|pair| pair[1] - pair[0] <= POLL + READ)
        );
    }

    #[test]
    fn a_pane_that_gets_the_focus_catches_up_at_once() {
        let start = Instant::now();
        let mut pace = Pace::new(POLL, UNFOCUSED, start);
        let polls = reads(&mut pace, start, MINUTE * 10, None);
        let now = polls[polls.len() - 1] + READ + POLL;
        assert!(pace.next_read(false) > now);

        pace.attend(FOCUSED);

        assert_eq!(pace.next_read(false), now);
    }

    #[test]
    fn an_agents_call_brings_the_next_poll_forward() {
        let start = Instant::now();
        let mut pace = Pace::new(POLL, UNFOCUSED, start);
        reads(&mut pace, start, MINUTE * 10, None);
        let now = start + MINUTE * 10;
        assert!(pace.next_read(false) > now + POLL);

        pace.expect_change(now);

        assert_eq!(pace.next_read(false), now + POLL);
    }
}
