//! Text cut to the cells it has, with its matches marked.

use std::fmt;
use std::ops::Range;

use agent_filetree::theme;
use ratatui::style::Style;
use ratatui::text::Span;

/// The part of a text that fits its cells, with an ellipsis for each end that is cut.
#[derive(Debug)]
pub(super) struct Excerpt<'a> {
    text: &'a str,
    /// In bytes.
    shown: Range<usize>,
    ellipsis: &'a str,
}

impl<'a> Excerpt<'a> {
    /// As much of `text` as fits `room` columns, from its start.
    pub(super) fn from_start(text: &'a str, room: usize, ellipsis: &'a str) -> Self {
        let end = if width(text) <= room {
            text.len()
        } else {
            let room = room.saturating_sub(width(ellipsis));
            text.char_indices()
                .map(|(i, _)| i)
                .take_while(|&i| width(&text[..i]) <= room)
                .last()
                .unwrap_or(0)
        };

        Self {
            text,
            shown: 0..end,
            ellipsis,
        }
    }

    /// As much of `text` as fits `room` columns, up to its end.
    pub(super) fn to_end(text: &'a str, room: usize, ellipsis: &'a str) -> Self {
        let start = if width(text) <= room {
            0
        } else {
            let room = room.saturating_sub(width(ellipsis));
            text.char_indices()
                .map(|(i, _)| i)
                .find(|&i| width(&text[i..]) <= room)
                .unwrap_or(text.len())
        };

        Self {
            text,
            shown: start..text.len(),
            ellipsis,
        }
    }

    /// As much of `text` as fits `room` columns, from its start when that shows the part at `at`,
    /// else from a little before that part.
    pub(super) fn around(text: &'a str, at: &Range<usize>, room: usize, ellipsis: &'a str) -> Self {
        let from_start = Self::from_start(text, room, ellipsis);
        if at.end <= from_start.shown.end {
            return from_start;
        }

        let lead = room.saturating_sub(2 * width(ellipsis)) / 3;
        let start = start_before(text, at.start, lead);
        let room_after = room.saturating_sub(width(ellipsis));
        if width(&text[start..]) <= room_after {
            return Self::to_end(text, room, ellipsis);
        }
        let rest = Self::from_start(&text[start..], room_after, ellipsis);

        Self {
            text,
            shown: start..start + rest.shown.end,
            ellipsis,
        }
    }

    /// Whether none of the text fits.
    pub(super) fn is_blank(&self) -> bool {
        self.shown.is_empty()
    }

    /// The excerpt in `style`, with the parts of the text at `matches` marked.
    pub(super) fn spans(&self, style: Style, matches: &[Range<usize>]) -> Vec<Span<'static>> {
        let cut = |is_cut: bool| is_cut.then(|| Span::styled(self.ellipsis.to_owned(), style));
        let part = |range: Range<usize>, style| Span::styled(self.text[range].to_owned(), style);

        let mut spans = Vec::from_iter(cut(self.shown.start > 0));
        let mut end = self.shown.start;
        for range in matches {
            let from = range.start.max(end);
            let to = range.end.min(self.shown.end);
            if from < to {
                spans.push(part(end..from, style));
                spans.push(part(from..to, style.patch(theme::LIST_MATCH)));
                end = to;
            }
        }
        spans.push(part(end..self.shown.end, style));
        spans.extend(cut(self.shown.end < self.text.len()));
        spans.retain(|span| !span.content.is_empty());

        spans
    }
}

impl fmt::Display for Excerpt<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for span in self.spans(Style::new(), &[]) {
            f.write_str(&span.content)?;
        }

        Ok(())
    }
}

/// Where to start `text` so that at most `lead` columns show before the byte at `at`.
fn start_before(text: &str, at: usize, lead: usize) -> usize {
    let mut used = 0;
    text[..at]
        .char_indices()
        .rev()
        .take_while(|&(i, c)| {
            used += width(&text[i..i + c.len_utf8()]);
            used <= lead
        })
        .last()
        .map_or(at, |(i, _)| i)
}

fn width(text: &str) -> usize {
    Span::raw(text).width()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_past_the_edge_shows_with_what_leads_to_it() {
        let text = "let first = one(two, three, four);";
        let shown = |part: &str, room| {
            let start = text.find(part).unwrap();
            Excerpt::around(text, &(start..start + part.len()), room, "~").to_string()
        };

        assert_eq!(shown("first", 40), text);
        assert_eq!(shown("first", 12), "let first =~");
        assert_eq!(shown("two", 12), "~ne(two, th~");
        assert_eq!(shown("four", 12), "~ree, four);");
        assert_eq!(shown("three", 3), "~t~");
        assert_eq!(shown("three", 0), "~~");
    }

    #[test]
    fn wide_characters_never_overflow_the_room() {
        let text = "写真を保存する関数";
        for room in 2..=width(text) {
            for (i, c) in text.char_indices() {
                let at = i..i + c.len_utf8();
                let cut = Excerpt::around(text, &at, room, "~").to_string();
                assert!(width(&cut) <= room, "{cut} in {room}");
            }
        }
    }

    #[test]
    fn only_the_shown_parts_of_the_matches_are_marked() {
        let excerpt = Excerpt::to_end("needle and needle", 10, "~");

        let spans = excerpt.spans(Style::new(), &[0..6, 11..17]);

        let marked: Vec<_> = spans
            .iter()
            .filter(|span| span.style == theme::LIST_MATCH)
            .map(|span| span.content.as_ref())
            .collect();
        assert_eq!(
            (excerpt.to_string().as_str(), marked),
            ("~nd needle", vec!["needle"])
        );
    }
}
