//! What a file's peek shows under its row: the calls on the file, the lines around a change or the
//! start of the file, and where those lie in it.

use std::num::NonZeroUsize;
use std::ops::Range;

use agent_filetree::preview::{Content, LineKind, Patch, PatchLine};
use ratatui::text::Line;

/// The least a peek may take, for a tree of few rows.
const LEAST: usize = 4;
/// The most a peek takes, however tall the tree.
const MOST: usize = 12;
/// How tall a peek may be for the calls on its file to have a row.
const LEAST_WITH_TRAIL: usize = 6;
/// The fewest rows of code that show lines above the change too.
const LEAST_WITH_LEAD: usize = 4;
/// How many lines above a change show.
const LEAD: usize = 2;

/// The most rows a peek takes in a tree `rows` tall.
pub(super) fn tallest(rows: usize) -> usize {
    (rows / 3).clamp(LEAST, MOST)
}

/// The parts of a peek, top to bottom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peek {
    pub has_trail: bool,
    /// Whether what went wrong with the last call has the row after the trail.
    pub has_trouble: bool,
    pub body: PeekBody,
    /// What the row under its body says; `None` leaves out the row.
    pub place: Option<Place>,
    /// Whether its last row shows the keys for its file.
    pub has_keys: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeekBody {
    /// The lines of the file or of its diff at these indexes.
    Lines(Range<usize>),
    /// Why there are none.
    Notice,
}

/// Where a peek's lines lie in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// At the change `nth`, from 1, of `of`, which starts on `line`.
    Change {
        line: Option<NonZeroUsize>,
        nth: usize,
        of: usize,
    },
    /// At the file's start, with this many lines below.
    Above(usize),
    /// The file has only these lines.
    Whole(usize),
}

/// What is known of the calls on a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Calls {
    pub(super) are_any: bool,
    /// Whether the last one was denied or failed.
    pub(super) has_trouble: bool,
}

/// What a peek may take of the tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Space {
    pub(super) tallest: usize,
    /// Whether one tall enough shows keys.
    pub(super) has_keys: bool,
}

impl Peek {
    /// A peek of `content` in `space`, at the change at index `change` of a diff's
    /// `hunks`; never padded.
    pub(super) fn new(
        content: &Content,
        hunks: &[Range<usize>],
        change: usize,
        calls: Calls,
        space: Space,
    ) -> Self {
        let Space { tallest, has_keys } = space;
        let has_trail = calls.are_any && tallest >= LEAST_WITH_TRAIL;
        let has_trouble = has_trail && calls.has_trouble;
        let has_keys = has_keys && tallest >= LEAST_WITH_TRAIL;
        let around_body = [has_trail, has_trouble, has_keys].map(usize::from);
        let room = tallest.saturating_sub(around_body.iter().sum::<usize>() + 1);

        let (body, place) = match content {
            Content::Diff { patch, .. } => match hunks.get(change) {
                Some(hunk) => {
                    let first = patch.first_change(hunk);
                    let place = Place::Change {
                        line: patch.lines[first].number,
                        nth: change + 1,
                        of: hunks.len(),
                    };
                    (PeekBody::Lines(around(hunk, first, room)), Some(place))
                }
                None => (notes(patch, room), None),
            },
            Content::Text { lines, .. } if !lines.is_empty() => {
                let start = lines.iter().position(|line| !is_blank(line)).unwrap_or(0);
                let end = lines.len().min(start + room);
                let place = match lines.len() - end {
                    0 => Place::Whole(lines.len()),
                    below => Place::Above(below),
                };
                (PeekBody::Lines(start..end), Some(place))
            }
            _ => (PeekBody::Notice, None),
        };

        Self {
            has_trail,
            has_trouble,
            body,
            place,
            has_keys,
        }
    }

    pub fn height(&self) -> usize {
        self.rows().count()
    }

    /// What each of its rows shows.
    pub fn rows(&self) -> impl Iterator<Item = PeekRow> {
        let (lines, notice) = match &self.body {
            PeekBody::Lines(lines) => (lines.clone(), None),
            PeekBody::Notice => (0..0, Some(PeekRow::Notice)),
        };

        let above = [
            self.has_trail.then_some(PeekRow::Trail),
            self.has_trouble.then_some(PeekRow::Trouble),
        ];
        above
            .into_iter()
            .flatten()
            .chain(lines.map(PeekRow::Line))
            .chain(notice)
            .chain(self.place.map(PeekRow::Place))
            .chain(self.has_keys.then_some(PeekRow::Keys))
    }
}

/// One row of a peek.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeekRow {
    /// The calls on the file.
    Trail,
    /// What went wrong with the last of them.
    Trouble,
    /// The line of the file or of its diff at this index.
    Line(usize),
    Notice,
    Place(Place),
    /// The keys for the file.
    Keys,
}

fn is_blank(line: &Line<'_>) -> bool {
    line.spans.iter().all(|span| span.content.trim().is_empty())
}

/// The `room` lines of `hunk` to show for its change that starts at `first`: all of a short hunk,
/// else from a little above the change.
fn around(hunk: &Range<usize>, first: usize, room: usize) -> Range<usize> {
    let lead = if room < LEAST_WITH_LEAD { 0 } else { LEAD };
    let start = if hunk.len() <= room {
        hunk.start
    } else {
        first.saturating_sub(lead).max(hunk.start)
    };
    let end = hunk.end.min(start + room);

    end.saturating_sub(room).max(hunk.start)..end
}

/// What git says of a file whose diff has no lines, such as a rename's source, past its header.
fn notes(patch: &Patch, room: usize) -> PeekBody {
    let is_note = |line: &&PatchLine| line.kind == LineKind::Note;
    match patch.lines.iter().filter(is_note).count() {
        0 => PeekBody::Notice,
        notes => PeekBody::Lines(1..1 + notes.min(room)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO_CALLS: Calls = Calls {
        are_any: false,
        has_trouble: false,
    };
    const CALLS: Calls = Calls {
        are_any: true,
        has_trouble: false,
    };

    /// The space of a tree whose peeks show no keys.
    fn space(tallest: usize) -> Space {
        Space {
            tallest,
            has_keys: false,
        }
    }

    fn text(lines: &[&str]) -> Content {
        Content::Text {
            lines: lines
                .iter()
                .map(|line| Line::raw((*line).to_owned()))
                .collect(),
            truncated: None,
        }
    }

    /// A diff of one hunk per `(context, changed)`, that many lines of each, and its hunks.
    fn diff(hunks: &[(usize, usize)]) -> (Content, Vec<Range<usize>>) {
        let line = |kind, number| PatchLine {
            kind,
            number: NonZeroUsize::new(number),
            text: Line::raw("x"),
            source: None,
        };
        let mut lines = vec![line(LineKind::File, 0)];
        for &(context, changed) in hunks {
            lines.push(line(LineKind::Hunk, 1));
            lines.extend((1..=context).map(|number| line(LineKind::Context, number)));
            lines.extend((1..=changed).map(|number| line(LineKind::Added, context + number)));
        }
        let patch = Patch {
            lines,
            ..Patch::default()
        };
        let hunks = patch.hunks().collect();
        let content = Content::Diff {
            patch,
            truncated: false,
        };

        (content, hunks)
    }

    #[test]
    fn a_peek_takes_a_third_of_the_tree_within_bounds() {
        assert_eq!([3, 14, 30, 90].map(tallest), [4, 4, 10, 12]);
    }

    #[test]
    fn a_short_change_shows_whole_and_leaves_no_blank_rows() {
        let (content, hunks) = diff(&[(3, 2), (1, 1)]);

        let peek = Peek::new(&content, &hunks, 0, CALLS, space(12));

        assert_eq!(peek.body, PeekBody::Lines(2..7));
        assert_eq!(peek.height(), 7, "the trail, five lines and the place");
        assert_eq!(
            peek.place,
            Some(Place::Change {
                line: NonZeroUsize::new(4),
                nth: 1,
                of: 2
            })
        );
    }

    #[test]
    fn a_long_change_shows_from_two_lines_above_it() {
        let (content, hunks) = diff(&[(9, 20)]);

        let peek = Peek::new(&content, &hunks, 0, NO_CALLS, space(10));

        assert_eq!(peek.body, PeekBody::Lines(9..18));
        assert_eq!(peek.height(), 10);
    }

    #[test]
    fn a_change_near_its_hunks_end_fills_the_peek_from_above() {
        let (content, hunks) = diff(&[(9, 1)]);

        let peek = Peek::new(&content, &hunks, 0, NO_CALLS, space(6));

        assert_eq!(peek.body, PeekBody::Lines(7..12));
    }

    #[test]
    fn four_rows_go_to_the_change_and_its_place() {
        let (content, hunks) = diff(&[(5, 5)]);

        let peek = Peek::new(&content, &hunks, 0, CALLS, space(4));

        assert!(!peek.has_trail);
        assert_eq!(peek.body, PeekBody::Lines(7..10));
        assert_eq!(peek.height(), 4);
    }

    #[test]
    fn a_file_shows_from_its_first_line_with_text() {
        let long = Peek::new(
            &text(&["", " ", "a", "b", "c", "d"]),
            &[],
            0,
            NO_CALLS,
            space(4),
        );
        assert_eq!(long.body, PeekBody::Lines(2..5));
        assert_eq!(long.place, Some(Place::Above(1)));

        let short = Peek::new(&text(&["a"]), &[], 0, NO_CALLS, space(4));
        assert_eq!((short.height(), short.place), (2, Some(Place::Whole(1))));
    }

    #[test]
    fn a_file_with_no_lines_to_show_says_why_in_one_row() {
        for content in [text(&[]), Content::Binary { len: 9 }] {
            let peek = Peek::new(&content, &[], 0, NO_CALLS, space(12));

            assert_eq!((&peek.body, peek.height()), (&PeekBody::Notice, 1));
        }
    }
}
