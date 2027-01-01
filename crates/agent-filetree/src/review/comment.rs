//! A comment on lines of a diff, and where those lines are once the diff has changed.

use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::preview::{LineKind, Patch, PatchLine};

/// What a reviewer wrote about a file, or some of its lines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comment {
    /// Its own among the comments of one review.
    pub id: u64,
    /// The file's, repo-relative.
    pub path: String,
    /// The lines it is about; `None` for the whole file.
    pub anchor: Option<Anchor>,
    #[serde(flatten)]
    pub remark: Remark,
    pub stage: Stage,
}

/// What a comment says.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Remark {
    #[serde(default)]
    pub kind: CommentKind,
    /// Its words, which may be none when it suggests code.
    pub body: String,
    #[serde(default)]
    pub suggestion: Option<Suggestion>,
}

impl Remark {
    /// Whether it has neither words nor a suggestion.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.body.is_empty() && self.suggestion.is_none()
    }
}

/// What a comment would do with its lines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Suggestion {
    /// Put this code in their place, as the file should have it, with no newline at its end: one blank
    /// line when it is empty.
    Replace(String),
    Delete,
}

impl Suggestion {
    /// The code to put in place of the lines; `None` to delete them.
    #[must_use]
    pub fn code(&self) -> Option<&str> {
        match self {
            Self::Replace(code) => Some(code),
            Self::Delete => None,
        }
    }
}

/// What a comment asks of the agent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CommentKind {
    #[default]
    Feedback,
    /// Something is wrong.
    Issue,
    /// An answer, and no change.
    Question,
    /// A small thing that could stay.
    Nit,
}

impl CommentKind {
    /// In the order they are offered in.
    pub const ALL: [CommentKind; 4] = [Self::Feedback, Self::Issue, Self::Question, Self::Nit];

    /// The one offered after it, the first after the last.
    #[must_use]
    pub fn next(self) -> Self {
        self.past(1)
    }

    #[must_use]
    pub fn previous(self) -> Self {
        self.past(Self::ALL.len() - 1)
    }

    fn past(self, count: usize) -> Self {
        let at = Self::ALL.iter().position(|it| *it == self);
        let at = at.expect("ALL should hold every type");

        Self::ALL[(at + count) % Self::ALL.len()]
    }

    /// What both the user and the agent read.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Feedback => "Feedback",
            Self::Issue => "Issue",
            Self::Question => "Question",
            Self::Nit => "Nit",
        }
    }
}

/// Whether a comment goes out with the next submission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    /// Left unfinished: it stays when the others are submitted.
    Draft,
    Saved,
}

/// The lines a comment is about, as they read when it was last found in the diff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Anchor {
    /// In the diff's order, never empty.
    pub lines: Vec<AnchorLine>,
    /// Whether the diff no longer has them.
    #[serde(default)]
    pub is_outdated: bool,
}

/// One line of an [`Anchor`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnchorLine {
    pub side: Side,
    /// The line's number in the file as it was then; for a removed line, that of the line after it.
    pub number: usize,
    /// As the file has it. Notes from 0.3.0 have it as the diff shows it, until it is found again.
    pub text: String,
}

/// Which side of a diff has a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    /// The file has it now.
    Now,
    /// The change removed it.
    Removed,
}

/// Where in a patch a comment's lines are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// Indexes into the patch's lines.
    Lines(Range<usize>),
    /// The patch has them no more; the line nearest to where they were.
    Near(usize),
    /// The patch has no lines of code.
    Nowhere,
}

impl Anchor {
    /// The code lines of `patch` in `range`; `None` when there are none.
    #[must_use]
    pub fn new(patch: &Patch, range: Range<usize>) -> Option<Anchor> {
        let lines: Vec<_> = patch.lines[range]
            .iter()
            .filter_map(AnchorLine::new)
            .collect();

        (!lines.is_empty()).then_some(Anchor {
            lines,
            is_outdated: false,
        })
    }

    /// `line` alone; `None` when it is not one of code.
    #[must_use]
    pub fn of_line(line: &PatchLine) -> Option<Anchor> {
        Some(Anchor {
            lines: vec![AnchorLine::new(line)?],
            is_outdated: false,
        })
    }

    /// The lines its numbers count: those the file still had, or those it removed when there are no
    /// others.
    fn numbered(&self) -> impl DoubleEndedIterator<Item = &AnchorLine> {
        let is_removed = self.is_removed();
        let lines = self.lines.iter();
        lines.filter(move |line| is_removed || line.side == Side::Now)
    }

    /// The code a suggestion takes the place of; `None` when the change removed all of it, or when the
    /// diff leaves out lines between its lines, which would go too.
    #[must_use]
    pub fn replaced_code(&self) -> Option<String> {
        if self.is_removed() {
            return None;
        }
        let (numbers, code): (Vec<_>, Vec<_>) = self
            .numbered()
            .map(|line| (line.number, &*line.text))
            .unzip();

        numbers
            .array_windows()
            .all(|[above, below]| *below == above + 1)
            .then(|| code.join("\n"))
    }

    /// The numbers of its first and last line that the file still had; of those it removed when it
    /// has no others.
    #[must_use]
    pub fn numbers(&self) -> (usize, usize) {
        let mut numbers = self.numbered().map(|line| line.number);
        let first = numbers.next().unwrap_or_default();

        (first, numbers.next_back().unwrap_or(first))
    }

    /// Whether every line it is about is one the change removed.
    #[must_use]
    pub fn is_removed(&self) -> bool {
        self.lines.iter().all(|line| line.side == Side::Removed)
    }

    /// Finds its lines in `patch`: where the same lines follow each other, nearest to where they
    /// were.
    #[must_use]
    pub fn find(&self, patch: &Patch) -> Place {
        let code: Vec<_> = patch
            .lines
            .iter()
            .enumerate()
            .filter_map(|(at, line)| Some((at, Side::of(line)?, line)))
            .collect();
        let was_at = self.lines.first().map_or(0, |line| line.number);
        let distance = |(_, _, line): &(usize, Side, &PatchLine)| number_of(line).abs_diff(was_at);

        let same = code
            .windows(self.lines.len().max(1))
            .filter(|window| {
                let mut pairs = window.iter().zip(&self.lines);
                pairs.all(|((_, side, line), ours)| *side == ours.side && reads(line, &ours.text))
            })
            .min_by_key(|window| distance(&window[0]));
        if let Some(window) = same {
            return Place::Lines(window[0].0..window[window.len() - 1].0 + 1);
        }

        code.iter()
            .min_by_key(|line| distance(line))
            .map_or(Place::Nowhere, |&(at, ..)| Place::Near(at))
    }

    /// Takes the numbers its lines have in `patch` now, or notes that they are gone, and says where
    /// they are.
    pub fn follow(&mut self, patch: &Patch) -> Place {
        let place = self.find(patch);

        if let Place::Lines(range) = &place
            && let Some(found) = Anchor::new(patch, range.clone())
        {
            *self = found;
        } else {
            self.is_outdated = true;
        }

        place
    }
}

impl AnchorLine {
    /// `line` when it is one of code.
    fn new(line: &PatchLine) -> Option<AnchorLine> {
        Some(AnchorLine {
            side: Side::of(line)?,
            number: number_of(line),
            text: line.source.clone().unwrap_or_else(|| line.text.to_string()),
        })
    }
}

impl Side {
    /// The side that has `line`; `None` when it is not one of code.
    fn of(line: &PatchLine) -> Option<Side> {
        match line.kind {
            LineKind::Context | LineKind::Added => Some(Side::Now),
            LineKind::Removed => Some(Side::Removed),
            LineKind::File | LineKind::Hunk | LineKind::Note => None,
        }
    }
}

fn number_of(line: &PatchLine) -> usize {
    line.number.map_or(0, usize::from)
}

/// Whether the file has `text` on `line`, or its spans together say that.
fn reads(line: &PatchLine, text: &str) -> bool {
    if line.source.as_deref() == Some(text) {
        return true;
    }
    let rest = line
        .text
        .iter()
        .try_fold(text, |rest, span| rest.strip_prefix(&*span.content));

    rest == Some("")
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use ratatui::text::Line;

    use super::*;

    const HUNK: (LineKind, usize, &str) = (LineKind::Hunk, 0, "fn close");

    fn patch(lines: &[(LineKind, usize, &str)]) -> Patch {
        let lines = lines.iter().map(|&(kind, number, text)| PatchLine {
            kind,
            number: NonZeroUsize::new(number),
            text: Line::from(text.to_owned()),
            source: None,
        });

        Patch {
            lines: lines.collect(),
            ..Patch::default()
        }
    }

    /// Lines 4 to 6, of which 5 replaced another.
    fn close() -> Patch {
        patch(&[
            HUNK,
            (LineKind::Context, 4, "fn close() {"),
            (LineKind::Removed, 5, "    drop();"),
            (LineKind::Added, 5, "    end();"),
            (LineKind::Context, 6, "}"),
        ])
    }

    #[test]
    fn numbers_lines_as_the_file_has_them_now() {
        let anchor = Anchor::new(&close(), 1..5).unwrap();

        assert_eq!(anchor.numbers(), (4, 6));
        assert!(!anchor.is_removed());
    }

    #[test]
    fn a_suggestion_replaces_the_lines_the_file_has_when_none_are_left_out() {
        let replaced = |patch: &Patch, range| Anchor::new(patch, range).unwrap().replaced_code();
        assert_eq!(
            replaced(&close(), 1..5).as_deref(),
            Some("fn close() {\n    end();\n}")
        );
        assert_eq!(replaced(&close(), 2..3), None, "the file has it no more");

        let two_hunks = patch(&[
            HUNK,
            (LineKind::Context, 4, "}"),
            HUNK,
            (LineKind::Context, 40, "}"),
        ]);
        assert_eq!(replaced(&two_hunks, 0..4), None);
    }

    #[test]
    fn holds_its_lines_as_the_file_has_them_however_they_were_kept() {
        let mut tabbed = patch(&[HUNK, (LineKind::Added, 5, "    end();")]);
        tabbed.lines[1].source = Some("\tend();".into());
        let found = Anchor::new(&tabbed, 1..2).unwrap();
        assert_eq!(found.replaced_code().as_deref(), Some("\tend();"));
        assert_eq!(found.find(&tabbed), Place::Lines(1..2));

        let mut kept_as_shown = Anchor::new(&close(), 3..4).unwrap();
        assert_eq!(kept_as_shown.follow(&tabbed), Place::Lines(1..2));
        assert_eq!(kept_as_shown, found);
    }

    #[test]
    fn steps_through_every_type_both_ways() {
        let mut kind = CommentKind::default();
        for expected in [
            CommentKind::Issue,
            CommentKind::Question,
            CommentKind::Nit,
            CommentKind::Feedback,
        ] {
            assert_eq!(kind.next(), expected);
            assert_eq!(expected.previous(), kind);
            kind = expected;
        }
    }

    #[test]
    fn numbers_removed_lines_by_the_line_after_them() {
        let anchor = Anchor::new(&close(), 2..3).unwrap();

        assert_eq!(anchor.numbers(), (5, 5));
        assert!(anchor.is_removed());
    }

    #[test]
    fn leaves_out_what_is_no_code() {
        assert_eq!(Anchor::new(&close(), 0..1), None);

        let with_header = Anchor::new(&close(), 0..2).unwrap();
        assert_eq!(with_header.lines.len(), 1);
    }

    #[test]
    fn follows_its_lines_to_their_new_numbers() {
        let mut anchor = Anchor::new(&close(), 3..5).unwrap();
        let moved = patch(&[
            HUNK,
            (LineKind::Added, 1, "use a;"),
            (LineKind::Context, 14, "fn close() {"),
            (LineKind::Added, 15, "    end();"),
            (LineKind::Context, 16, "}"),
        ]);

        assert_eq!(anchor.follow(&moved), Place::Lines(3..5));
        assert_eq!(anchor.numbers(), (15, 16));
        assert!(!anchor.is_outdated);
    }

    #[test]
    fn of_equal_lines_takes_those_nearest_to_where_it_was() {
        let anchor = Anchor::new(&close(), 4..5).unwrap();
        let several = patch(&[
            HUNK,
            (LineKind::Context, 1, "}"),
            HUNK,
            (LineKind::Context, 7, "}"),
            HUNK,
            (LineKind::Context, 30, "}"),
        ]);

        assert_eq!(anchor.find(&several), Place::Lines(3..4));
    }

    #[test]
    fn finds_a_line_whatever_colours_split_it() {
        let anchor = Anchor::new(&close(), 3..4).unwrap();
        let coloured = |spans: &[&'static str]| Patch {
            lines: vec![PatchLine {
                kind: LineKind::Added,
                number: NonZeroUsize::new(5),
                text: Line::from_iter(spans.iter().copied()),
                source: None,
            }],
            ..Patch::default()
        };

        let same = coloured(&["    ", "end", "();"]);
        assert_eq!(anchor.find(&same), Place::Lines(0..1));

        let longer = coloured(&["    ", "end", "();", " // all"]);
        assert_eq!(anchor.find(&longer), Place::Near(0));

        let shorter = coloured(&["    ", "end"]);
        assert_eq!(anchor.find(&shorter), Place::Near(0));
    }

    #[test]
    fn finds_lines_on_both_sides_of_a_hunks_header() {
        let two_hunks = patch(&[
            HUNK,
            (LineKind::Added, 5, "    end();"),
            HUNK,
            (LineKind::Context, 16, "}"),
        ]);
        let anchor = Anchor::new(&two_hunks, 1..4).unwrap();

        assert_eq!(anchor.numbers(), (5, 16));
        assert_eq!(anchor.find(&two_hunks), Place::Lines(1..4));
    }

    #[test]
    fn keeps_what_its_lines_said_once_they_are_gone() {
        let mut anchor = Anchor::new(&close(), 3..4).unwrap();
        let rewritten = patch(&[
            HUNK,
            (LineKind::Context, 4, "fn close() {"),
            (LineKind::Added, 5, "    finish();"),
            (LineKind::Context, 9, "}"),
        ]);

        assert_eq!(anchor.follow(&rewritten), Place::Near(2));
        assert!(anchor.is_outdated);
        assert_eq!(anchor.lines[0].text, "    end();");
        assert_eq!(anchor.numbers(), (5, 5));
    }

    #[test]
    fn a_line_that_comes_back_is_no_longer_outdated() {
        let mut anchor = Anchor::new(&close(), 3..4).unwrap();
        let _ = anchor.follow(&patch(&[HUNK, (LineKind::Context, 4, "fn close() {")]));

        assert_eq!(anchor.follow(&close()), Place::Lines(3..4));
        assert!(!anchor.is_outdated);
    }

    #[test]
    fn a_patch_with_no_code_has_no_place_for_it() {
        let anchor = Anchor::new(&close(), 3..4).unwrap();

        assert_eq!(
            anchor.find(&patch(&[(LineKind::Note, 0, "binary file")])),
            Place::Nowhere
        );
    }
}
