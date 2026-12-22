//! The feed's gutter: the lane each subagent's rail takes, and what each line draws in it.

use agent_filetree::theme::Glyphs;

/// The most lanes the gutter holds; a subagent that finds them all taken shares the last.
const MAX_LANES: usize = 3;

/// The feed lines one subagent's rail covers, as indices into the feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Rail {
    pub first: usize,
    pub last: usize,
    /// Whether the subagent looks active, so its rail runs on past `last`.
    pub active: bool,
}

impl Rail {
    /// What line `index` draws for this rail; `calls` when the rail's subagent made its call.
    fn segment(self, index: usize, calls: bool) -> Segment {
        if index == self.first {
            Segment::Start
        } else if calls {
            Segment::Call
        } else if index < self.first {
            Segment::Blank
        } else if self.active || index < self.last {
            Segment::Through
        } else if index == self.last + 1 {
            Segment::End
        } else {
            Segment::Blank
        }
    }
}

/// What one lane draws on one line. Where two rails share a lane, the greater is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Segment {
    Blank,
    End,
    Through,
    Call,
    Start,
}

/// Every rail in the feed and the lane it takes.
#[derive(Debug)]
pub(super) struct Lanes {
    rails: Vec<(Rail, usize)>,
    count: usize,
}

impl Lanes {
    /// Gives each rail the leftmost lane whose rails have all ended above its first line.
    /// `rails` come in the order their subagents first called.
    // ponytail: worked out afresh each frame, so a rail moves left once an earlier subagent
    // stops looking active, and right again if that one resumes; keep the assignment between
    // frames if the jumps distract.
    pub(super) fn new(rails: impl IntoIterator<Item = Rail>) -> Self {
        let mut taken_to: Vec<usize> = Vec::new();
        let rails = rails
            .into_iter()
            .map(|rail| {
                let end = if rail.active { usize::MAX } else { rail.last };
                let lane = taken_to
                    .iter()
                    .position(|&taken_to| taken_to < rail.first)
                    .unwrap_or(taken_to.len().min(MAX_LANES - 1));
                match taken_to.get_mut(lane) {
                    Some(taken_to) => *taken_to = end.max(*taken_to),
                    None => taken_to.push(end),
                }
                (rail, lane)
            })
            .collect();

        Self {
            rails,
            count: taken_to.len(),
        }
    }

    /// Line `index`'s gutter, two cells a lane; `caller` is the position in the rails of the
    /// subagent that made the line's call.
    pub(super) fn gutter(&self, index: usize, caller: Option<usize>, glyphs: &Glyphs) -> String {
        self.segments(index, caller)
            .into_iter()
            .flat_map(|segment| [glyph(segment, glyphs), " "])
            .collect()
    }

    fn segments(&self, index: usize, caller: Option<usize>) -> Vec<Segment> {
        let mut segments = vec![Segment::Blank; self.count];
        for (position, &(rail, lane)) in self.rails.iter().enumerate() {
            let segment = rail.segment(index, caller == Some(position));
            segments[lane] = segments[lane].max(segment);
        }

        segments
    }
}

fn glyph(segment: Segment, glyphs: &Glyphs) -> &'static str {
    match segment {
        Segment::Blank => " ",
        Segment::Start => glyphs.rail_start,
        Segment::Call => glyphs.rail_call,
        Segment::Through => glyphs.rail_through,
        Segment::End => glyphs.rail_end,
    }
}

#[cfg(test)]
mod tests {
    use agent_filetree::theme::GlyphSet;

    use super::{Lanes, Rail};

    /// Draws `callers`' feed with the Plain glyphs, one line's gutter per entry. Each letter
    /// is the subagent that made the line's call, `.` the main agent, and `active` the
    /// subagents that look active.
    fn gutters(callers: &str, active: &str) -> Vec<String> {
        let mut ids: Vec<char> = Vec::new();
        for id in callers.chars().filter(|&id| id != '.') {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        let lanes = Lanes::new(ids.iter().map(|&id| Rail {
            first: callers.find(id).unwrap(),
            last: callers.rfind(id).unwrap(),
            active: active.contains(id),
        }));

        callers
            .chars()
            .enumerate()
            .map(|(index, id)| {
                let caller = ids.iter().position(|&seen| seen == id);
                lanes.gutter(index, caller, GlyphSet::Plain.glyphs())
            })
            .collect()
    }

    #[test]
    fn a_rail_starts_calls_passes_other_lines_and_ends_after_its_last() {
        assert_eq!(gutters(".a.a..", ""), ["  ", "╭ ", "│ ", "├ ", "╰ ", "  "]);
    }

    #[test]
    fn an_active_subagents_rail_runs_to_the_newest_line() {
        assert_eq!(gutters("a..", "a"), ["╭ ", "│ ", "│ "]);
    }

    #[test]
    fn two_subagents_at_once_take_a_lane_each() {
        assert_eq!(
            gutters("ab.ab.", ""),
            ["╭   ", "│ ╭ ", "│ │ ", "├ │ ", "╰ ├ ", "  ╰ "]
        );
    }

    #[test]
    fn a_finished_lane_frees_for_the_next_subagent_even_on_the_line_below() {
        assert_eq!(gutters("aabb", ""), ["╭ ", "├ ", "╭ ", "├ "]);
    }

    #[test]
    fn an_active_subagent_keeps_its_lane_from_a_later_one() {
        assert_eq!(gutters("ab", "a"), ["╭   ", "│ ╭ "]);
    }

    #[test]
    fn a_fourth_subagent_at_once_shares_the_third_lane_until_both_end() {
        assert_eq!(
            gutters("abcdcdabe.", ""),
            [
                "╭     ",
                "│ ╭   ",
                "│ │ ╭ ",
                "│ │ ╭ ",
                "│ │ ├ ",
                "│ │ ├ ",
                "├ │ ╰ ",
                "╰ ├   ",
                "╭ ╰   ",
                "╰     ",
            ]
        );
    }

    #[test]
    fn a_feed_with_no_subagent_has_no_gutter() {
        assert_eq!(gutters("..", ""), ["", ""]);
    }
}
