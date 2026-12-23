//! One line of a file or its diff, as the peek and the page draw it.

use std::ops::Range;

use agent_filetree::preview::LineKind;
use agent_filetree::theme::{self, Ground, Shades};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

use super::ground;

/// The bytes `part` of `line`, in the line's styles.
pub(super) fn slice(line: &Line<'static>, part: &Range<usize>) -> Line<'static> {
    let mut start = 0;
    let mut spans = Vec::new();
    for span in &line.spans {
        let end = start + span.content.len();
        let within = part.start.max(start)..part.end.min(end);
        if within.start < within.end {
            let text = &span.content[within.start - start..within.end - start];
            spans.push(Span::styled(text.to_owned(), span.style));
        }
        start = end;
    }

    Line::from(spans).style(line.style)
}

/// Draws the sign of a changed line at the left end of `area`.
pub(super) fn draw_sign(buf: &mut Buffer, area: Rect, kind: LineKind) {
    let sign = match kind {
        LineKind::Added => Span::styled("+", theme::DIFF_ADDED),
        LineKind::Removed => Span::styled("-", theme::DIFF_DELETED),
        LineKind::File | LineKind::Hunk | LineKind::Context | LineKind::Note => return,
    };

    buf.set_span(area.x, area.y, &sign, area.width);
}

/// Lays `rest` under what `area` holds, and a diff's tint over it on a changed line. While the
/// terminal's colours are unknown such a line's code takes its sign's colour instead.
pub(super) fn lay_kind(
    buf: &mut Buffer,
    area: Rect,
    shades: &Shades,
    kind: LineKind,
    rest: Ground,
) {
    let (tint, style) = match kind {
        LineKind::Added => (Ground::Added, theme::DIFF_ADDED),
        LineKind::Removed => (Ground::Removed, theme::DIFF_DELETED),
        LineKind::File | LineKind::Hunk | LineKind::Context | LineKind::Note => {
            (Ground::Plain, Style::new())
        }
    };
    if shades.on(tint, Color::Reset).is_none() {
        buf.set_style(area, style);
    } else {
        ground::tint_over(buf, area, shades, rest, tint);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::van_helsing_shades;

    /// The colour a line of `kind` lies on in a view that lies on `rest`, with the cursor's
    /// `cursor` ground over it when it has one.
    fn drawn_on(kind: LineKind, rest: Ground, cursor: Option<Ground>) -> Color {
        let area = Rect::new(0, 0, 3, 1);
        let mut buf = Buffer::with_lines(["let"]);
        let shades = van_helsing_shades();

        lay_kind(&mut buf, area, &shades, kind, rest);
        if let Some(cursor) = cursor {
            ground::lay(&mut buf, area, &shades, cursor);
        }

        buf[(0, 0)].bg
    }

    #[test]
    fn a_changed_line_keeps_its_hue_in_a_peek_and_under_the_cursor() {
        let shades = van_helsing_shades();
        let laid = |tint, step| shades.over(tint, step, Color::Reset).unwrap().bg.unwrap();

        for (kind, tint) in [
            (LineKind::Added, Ground::Added),
            (LineKind::Removed, Ground::Removed),
        ] {
            for (rest, cursor, step) in [
                (Ground::Plain, None, Ground::Plain),
                (Ground::Hover, None, Ground::Hover),
                (Ground::Plain, Some(Ground::Band), Ground::Band),
                (Ground::Plain, Some(Ground::Hover), Ground::Hover),
            ] {
                assert_eq!(drawn_on(kind, rest, cursor), laid(tint, step), "{kind:?}");
            }
        }
        assert_eq!(
            drawn_on(LineKind::Context, Ground::Plain, Some(Ground::Band)),
            laid(Ground::Plain, Ground::Band)
        );
    }
}
