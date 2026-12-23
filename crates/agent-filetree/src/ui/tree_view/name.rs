//! A name cut to the room it has, in its middle: its start and its end, with the extension,
//! both stay.

use std::ops::Range;

use ratatui::style::Style;
use ratatui::text::Span;

/// The least room, in cells, that leaves something of a name's end beside the ellipsis.
const MIDDLE_CUT_MIN: u16 = 4;

/// A name as a row shows it.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::ui) struct ShownName {
    pub text: String,
    cut: Option<Cut>,
}

/// What an ellipsis stands for, in bytes of the whole name.
#[derive(Debug, PartialEq, Eq)]
struct Cut {
    hidden: Range<usize>,
    ellipsis_len: usize,
}

impl ShownName {
    /// `name` in at most `room` cells, with `ellipsis`, one cell wide, in the place of what does
    /// not fit.
    pub fn new(name: &str, room: u16, ellipsis: &str) -> Self {
        if width(name) <= room {
            return Self {
                text: name.to_owned(),
                cut: None,
            };
        }
        let Some(kept) = room.checked_sub(1) else {
            return Self {
                text: String::new(),
                cut: Some(Cut {
                    hidden: 0..name.len(),
                    ellipsis_len: 0,
                }),
            };
        };

        let end_room = if room < MIDDLE_CUT_MIN { 0 } else { kept / 2 };
        let whole = Span::raw(name);
        let characters: Vec<&str> = whole
            .styled_graphemes(Style::new())
            .map(|character| character.symbol)
            .collect();
        let start = bytes_within(characters.iter(), kept - end_room);
        let end = name.len() - bytes_within(characters.iter().rev(), end_room);

        Self {
            text: format!("{}{ellipsis}{}", &name[..start], &name[end..]),
            cut: Some(Cut {
                hidden: start..end,
                ellipsis_len: ellipsis.len(),
            }),
        }
    }

    /// The cells of the shown name that `range`, in bytes of the whole name, covers. What the cut
    /// hides counts as the ellipsis.
    pub fn cells(&self, range: &Range<usize>) -> Range<u16> {
        let shown = match &self.cut {
            None => range.clone(),
            Some(cut) => cut.shown_start(range.start)..cut.shown_end(range.end),
        };
        let cells_to = |byte: usize| width(&self.text[..byte]);

        cells_to(shown.start)..cells_to(shown.end)
    }

    pub fn width(&self) -> u16 {
        width(&self.text)
    }
}

impl Cut {
    /// Where a range that starts at `byte` of the whole name starts in the shown one.
    fn shown_start(&self, byte: usize) -> usize {
        if byte < self.hidden.end {
            byte.min(self.hidden.start)
        } else {
            self.past(byte)
        }
    }

    /// Where a range that ends at `byte` of the whole name ends in the shown one.
    fn shown_end(&self, byte: usize) -> usize {
        if byte <= self.hidden.start {
            byte
        } else {
            self.past(byte.max(self.hidden.end))
        }
    }

    fn past(&self, byte: usize) -> usize {
        byte - self.hidden.len() + self.ellipsis_len
    }
}

/// How many bytes of `characters`, taken in order, fit in `room` cells.
fn bytes_within<'a>(characters: impl Iterator<Item = &'a &'a str>, room: u16) -> usize {
    let mut used = 0;
    characters
        .take_while(|character| {
            used += width(character);
            used <= room
        })
        .map(|character| character.len())
        .sum()
}

/// The width of `text` in cells.
pub(super) fn width(text: &str) -> u16 {
    u16::try_from(Span::raw(text).width()).unwrap_or(u16::MAX)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn shown(name: &str, room: u16) -> String {
        ShownName::new(name, room, "…").text
    }

    #[test]
    fn a_name_too_long_keeps_its_start_and_its_end() {
        for (room, expected) in [
            (30, "use-session-refresh.test.ts"),
            (27, "use-session-refresh.test.ts"),
            (26, "use-session-r…resh.test.ts"),
            (12, "use-se…st.ts"),
            (4, "us…s"),
            (3, "us…"),
            (1, "…"),
            (0, ""),
        ] {
            assert_eq!(
                shown("use-session-refresh.test.ts", room),
                expected,
                "{room}"
            );
        }
    }

    #[test]
    fn a_wide_character_is_never_split() {
        assert_eq!(shown("日本語のファイル.md", 10), "日本….md");
    }

    #[test]
    fn a_match_follows_its_letters_through_the_cut() {
        let name = ShownName::new("use-session-refresh.test.ts", 12, "…");
        assert_eq!(name.text, "use-se…st.ts");

        for (range, cells) in [
            (0..3, 0..3),
            (4..11, 4..7),
            (12..19, 6..7),
            (20..27, 6..12),
            (24..27, 9..12),
            (0..27, 0..12),
        ] {
            assert_eq!(name.cells(&range), cells, "{range:?}");
        }
    }

    #[test]
    fn a_match_in_a_name_with_no_room_covers_nothing() {
        assert_eq!(ShownName::new("session.rs", 0, "…").cells(&(0..3)), 0..0);
    }

    #[test]
    fn a_match_in_a_whole_name_counts_wide_characters_twice() {
        assert_eq!(ShownName::new("日本.md", 20, "…").cells(&(3..7)), 2..5);
    }

    proptest! {
        #[test]
        fn a_shown_name_always_fits(name in "\\PC{0,40}", room in 0_u16..50) {
            prop_assert!(ShownName::new(&name, room, "…").width() <= room);
        }
    }
}
