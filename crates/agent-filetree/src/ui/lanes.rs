//! The feed's gutter: the lane each subagent's rail takes, and what each line draws in it.

use agent_filetree::theme::Glyphs;

/// The most lanes the gutter holds in a feed `width` columns wide; a subagent that finds them all
/// taken shares the last.
pub(super) fn most_lanes(width: usize) -> usize {
    match width {
        0..40 => 1,
        40..60 => 2,
        _ => 3,
    }
}

/// The feed lines one subagent's rail covers, as indices into the lines the feed shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Rail {
    pub first: usize,
    pub last: usize,
    /// Whether the subagent looks active, so its rail runs on past `last`.
    pub active: bool,
}

impl Rail {
    /// The last line the rail reaches: every later one while its subagent looks active.
    fn end(self) -> usize {
        if self.active { usize::MAX } else { self.last }
    }

    /// What line `index` draws for this rail; `caller` is the rail of the subagent that made
    /// the line's call.
    fn segment(self, index: usize, caller: Option<Rail>) -> Segment {
        if index == self.first {
            Segment::Start
        } else if index < self.first || index > self.end() {
            Segment::Blank
        } else if caller != Some(self) {
            Segment::Through
        } else if index == self.end() {
            Segment::End
        } else {
            Segment::Call
        }
    }
}

/// What one lane draws on one line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Segment {
    Blank,
    Through,
    End,
    Call,
    Start,
}

impl Segment {
    /// What a lane draws where two rails share it: the greater, except that a rail ending on one
    /// that runs on joins it.
    fn over(self, other: Self) -> Self {
        match self.max(other) {
            Self::End if self.min(other) == Self::Through => Self::Call,
            greater => greater,
        }
    }
}

/// Every rail in the feed and the lane it takes.
#[derive(Debug)]
pub(super) struct Lanes {
    rails: Vec<(Rail, usize)>,
    count: usize,
}

impl Lanes {
    /// Gives each rail the leftmost of `most` lanes whose rails have all ended above its first line.
    /// `rails` come in the order their subagents first called.
    // ponytail: worked out afresh each frame, so a rail moves left once an earlier subagent
    // stops looking active, and right again if that one resumes; keep the assignment between
    // frames if the jumps distract.
    pub(super) fn new(rails: impl IntoIterator<Item = Rail>, most: usize) -> Self {
        let mut lane_ends: Vec<usize> = Vec::new();
        let mut placed = Vec::new();
        for rail in rails {
            let free_lane = lane_ends.iter().position(|&end| end < rail.first);
            let lane = free_lane.unwrap_or(lane_ends.len().min(most - 1));

            match lane_ends.get_mut(lane) {
                Some(end) => *end = rail.end().max(*end),
                None => lane_ends.push(rail.end()),
            }
            placed.push((rail, lane));
        }

        Self {
            rails: placed,
            count: lane_ends.len(),
        }
    }

    /// Line `index`'s gutter, two cells a lane; `caller` is the rail of the subagent that made
    /// the line's call.
    pub(super) fn gutter(&self, index: usize, caller: Option<Rail>, glyphs: &Glyphs) -> String {
        self.segments(index, caller)
            .into_iter()
            .flat_map(|segment| [glyph(segment, glyphs), " "])
            .collect()
    }

    fn segments(&self, index: usize, caller: Option<Rail>) -> Vec<Segment> {
        let mut segments = vec![Segment::Blank; self.count];
        for &(rail, lane) in &self.rails {
            let segment = rail.segment(index, caller);
            segments[lane] = segments[lane].over(segment);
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

    use super::{Lanes, Rail, most_lanes};

    /// Draws `callers`' feed in `most` lanes with the Plain glyphs, one line's gutter per entry. Each letter
    /// is the subagent that made the line's call, `.` the main agent, and `active` the
    /// subagents that look active.
    fn gutters_in(most: usize, callers: &str, active: &str) -> Vec<String> {
        let mut ids: Vec<char> = Vec::new();
        for id in callers.chars().filter(|&id| id != '.') {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        let rail = |id| Rail {
            first: callers.find(id).unwrap(),
            last: callers.rfind(id).unwrap(),
            active: active.contains(id),
        };
        let lanes = Lanes::new(ids.iter().map(|&id| rail(id)), most);

        callers
            .chars()
            .enumerate()
            .map(|(index, id)| {
                let caller = (id != '.').then(|| rail(id));
                lanes.gutter(index, caller, GlyphSet::Plain.glyphs())
            })
            .collect()
    }

    fn gutters(callers: &str, active: &str) -> Vec<String> {
        gutters_in(3, callers, active)
    }

    #[test]
    fn a_rail_passes_other_lines_and_ends_on_its_subagents_last() {
        assert_eq!(gutters(".aa.a.", ""), ["  ", "╭ ", "├ ", "│ ", "╰ ", "  "]);
    }

    #[test]
    fn an_active_subagents_rail_runs_to_the_newest_line() {
        assert_eq!(gutters("a.a.", "a"), ["╭ ", "│ ", "├ ", "│ "]);
    }

    #[test]
    fn two_subagents_at_once_take_a_lane_each() {
        assert_eq!(
            gutters("ab.ab.", ""),
            ["╭   ", "│ ╭ ", "│ │ ", "╰ │ ", "  ╰ ", "    "]
        );
    }

    #[test]
    fn a_finished_lane_frees_for_the_next_subagent_even_on_the_line_below() {
        assert_eq!(gutters("aabb", ""), ["╭ ", "╰ ", "╭ ", "╰ "]);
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
                "│ │ ╰ ",
                "╰ │   ",
                "  ╰   ",
                "╭     ",
                "      ",
            ]
        );
    }

    #[test]
    fn a_narrow_pane_has_fewer_lanes_to_share() {
        assert_eq!(gutters_in(1, "abab", ""), ["╭ ", "╭ ", "├ ", "╰ "]);
        assert_eq!(
            gutters_in(2, "abcabc", ""),
            ["╭   ", "│ ╭ ", "│ ╭ ", "╰ │ ", "  ├ ", "  ╰ "]
        );
        assert_eq!(
            [34, 39, 40, 59, 60, 200].map(most_lanes),
            [1, 1, 2, 2, 3, 3]
        );
    }

    #[test]
    fn a_feed_with_no_subagent_has_no_gutter() {
        assert_eq!(gutters("..", ""), ["", ""]);
    }
}
