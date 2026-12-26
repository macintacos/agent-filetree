//! The calls on one file, oldest first: the row that opens its peek and its page.

use std::ffi::OsStr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agent_filetree::theme::{self, Glyphs};
use agent_filetree_core::{FeedLine, Outcome};
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::feed::{glyph, glyph_style, trouble};
use super::tree_view::format_age;
use super::{cut_end, printable};

/// Each of `calls` as its glyph and its age in `quiet`, or `now` in the working colour while it
/// runs, less the oldest that do not fit `width` cells.
pub(super) fn trail(
    calls: &[&FeedLine],
    width: usize,
    glyphs: &Glyphs,
    quiet: Style,
    now: SystemTime,
) -> Line<'static> {
    let mut parts = Vec::new();
    let mut used = 0;
    for call in calls.iter().rev() {
        let (age, style) = if call.outcome == Outcome::InProgress {
            ("now".to_owned(), Style::new().fg(theme::WORKING))
        } else {
            let at = UNIX_EPOCH + Duration::from_millis(call.at);
            (format_age(at, now), quiet)
        };
        let part = [
            Span::styled(glyph(call, glyphs), glyph_style(call)),
            Span::styled(format!(" {age}"), style),
        ];

        let gap = if parts.is_empty() { 0 } else { 2 };
        used += part.iter().map(Span::width).sum::<usize>() + gap;
        if used > width {
            break;
        }
        parts.push(part);
    }

    let mut line = Line::default();
    for part in parts.into_iter().rev() {
        if !line.spans.is_empty() {
            line.push_span(Span::raw("  "));
        }
        line.extend(part);
    }

    line
}

/// Why `call` was denied or failed, in at most `width` cells; `None` when it was neither.
pub(super) fn reason(call: &FeedLine, width: usize, glyphs: &Glyphs) -> Option<Span<'static>> {
    let word = trouble(&call.outcome)?;
    let said = match &call.outcome {
        Outcome::Denied { reason } => reason.as_deref(),
        Outcome::Failed { error } => error.as_deref(),
        Outcome::InProgress | Outcome::Succeeded | Outcome::Unknown => None,
    };
    let text = said
        .and_then(|said| said.lines().find(|line| !line.trim().is_empty()))
        .map_or(word, |line| printable(OsStr::new(line.trim())));

    Some(Span::styled(
        cut_end(&text, width, glyphs.ellipsis),
        theme::ERROR,
    ))
}

#[cfg(test)]
mod tests {
    use agent_filetree::theme::GlyphSet;
    use agent_filetree_core::{Activity, Kind, Phase, Store};

    use super::*;
    use crate::test_fs::{self, NOW_MS, activity};

    fn call(id: &str, phase: Phase, minutes_ago: u64) -> FeedLine {
        let at = NOW_MS - minutes_ago * 60_000;
        let mut store = Store::default();
        store.apply(&Activity {
            at,
            ..activity(id, Kind::Read, phase)
        });

        store.family("ses_a").unwrap().feed[0].clone()
    }

    #[test]
    fn a_denial_says_its_reasons_first_line_or_that_it_was_denied() {
        for (said, expected) in [
            (
                Some("\nPermission denied: edit\nAsk the user first"),
                "Permission denied: edit",
            ),
            (None, "denied"),
        ] {
            let mut store = Store::default();
            store.apply(&Activity {
                reason: said.map(Into::into),
                ..activity("1", Kind::Write, Phase::Denied)
            });
            let line = &store.family("ses_a").unwrap().feed[0];

            let reason = reason(line, 60, GlyphSet::Text.glyphs()).unwrap();

            assert_eq!(reason.content, expected);
        }
    }

    #[test]
    fn the_oldest_calls_give_way_and_a_running_one_reads_now() {
        let lines = [
            call("1", Phase::Succeeded, 14),
            call("2", Phase::Succeeded, 5),
            call("3", Phase::Started, 0),
        ];
        let calls: Vec<&FeedLine> = lines.iter().collect();
        let glyphs = GlyphSet::Text.glyphs();
        let text = |width| trail(&calls, width, glyphs, Style::new(), test_fs::now()).to_string();

        let whole = text(30);
        assert!(whole.contains("14m") && whole.ends_with("now"), "{whole}");
        assert_eq!(
            text(whole.len() - 1),
            whole[whole.find("5m").unwrap() - 2..]
        );
        assert_eq!(text(3), "");
    }
}
