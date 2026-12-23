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

/// Lays the ground of a diff's `kind` of line under what `area` holds, and `rest` under any other
/// line. While the terminal's colours are unknown a changed line's code takes its sign's colour
/// instead.
pub(super) fn lay_kind(
    buf: &mut Buffer,
    area: Rect,
    shades: &Shades,
    kind: LineKind,
    rest: Ground,
) {
    let (ground, style) = match kind {
        LineKind::Added => (Ground::Added, theme::DIFF_ADDED),
        LineKind::Removed => (Ground::Removed, theme::DIFF_DELETED),
        LineKind::File | LineKind::Hunk | LineKind::Context | LineKind::Note => {
            (rest, Style::new())
        }
    };
    if shades.on(ground, Color::Reset).is_none() {
        buf.set_style(area, style);
    } else {
        ground::tint(buf, area, shades, ground);
    }
}
