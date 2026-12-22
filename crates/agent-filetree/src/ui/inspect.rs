//! Inspect: everything the feed knows about one call, in the preview's place.

use std::ffi::OsStr;
use std::iter;
use std::path::Path;

use agent_filetree::theme;
use agent_filetree_core::{FeedLine, Kind, Outcome};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Widget};

use super::feed::{LineContext, glyph_style, shown_paths, subagent_label, time_ago, verb};
use super::jump::fit;
use super::preview_view::body;
use super::{printable, short_id};

/// The widest label, `command`, and the two spaces after it.
const LABEL_WIDTH: usize = 9;

/// How many paths are listed before the rest are only counted.
const MAX_PATHS: usize = 4;

/// The title's right-hand mark, where the preview's says ` diff `.
const MARK: &str = " inspect ";

/// Draws `line`'s call, one labelled field after another, its start time in `time_zone`. Values
/// wrap; rows past the bottom are counted on the frame.
#[derive(Debug)]
pub(super) struct InspectView<'a> {
    pub line: &'a FeedLine,
    pub context: LineContext<'a>,
    pub time_zone: &'a TimeZone,
}

impl Widget for InspectView<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let inner = body(area);
        // ponytail: wraps the whole call each frame to count the rows below, 8 ms for a 1 MiB
        // command; keep the rows between frames if longer ones turn up.
        let rows = self.rows(usize::from(inner.width));
        let below = rows.len().saturating_sub(usize::from(inner.height));

        let mut block = Block::bordered()
            .border_set(self.context.glyphs.border)
            .border_style(theme::MUTED)
            .title(self.title(usize::from(inner.width)))
            .title(Line::styled(MARK, theme::MUTED).right_aligned());
        if below > 0 {
            let s = if below == 1 { "" } else { "s" };
            block = block.title_bottom(
                Line::styled(format!(" {below} more row{s} "), theme::MUTED).right_aligned(),
            );
        }
        block.render(area, buf);

        for (y, row) in (inner.y..inner.bottom()).zip(rows) {
            row.render(
                Rect {
                    y,
                    height: 1,
                    ..inner
                },
                buf,
            );
        }
    }
}

impl InspectView<'_> {
    /// ` ○ edited app.rs `: the call's first file or folder, else its tool, cut to leave room
    /// for the mark in `width` columns.
    fn title(&self, width: usize) -> Line<'static> {
        let glyphs = self.context.glyphs;
        let glyph = glyphs.kind(self.line.kind);
        let verb = verb(self.line);
        let name = shown_paths(self.line, self.context.root)
            .next()
            .and_then(|path| path.file_name())
            .map_or_else(|| printable(OsStr::new(&self.line.tool)), printable);

        let used = Span::raw(glyph).width() + verb.len() + " ".len() * 4 + MARK.len();
        let name = fit(&name, width.saturating_sub(used), glyphs.ellipsis);

        Line::from(vec![
            Span::raw(" "),
            Span::styled(glyph, glyph_style(self.line)),
            Span::raw(format!(" {verb} {name} ")),
        ])
    }

    /// Every field's rows, `width` columns wide, its label on the first. A field the call has
    /// nothing for has none.
    fn rows(&self, width: usize) -> Vec<Line<'static>> {
        let (outcome, outcome_style) = self.outcome();
        let plain = Style::new();
        let fields = [
            ("tool", vec![self.tool()], plain),
            ("path", self.paths(), plain),
            ("command", self.commands(), plain),
            ("commit", self.commit(), plain),
            ("outcome", outcome, outcome_style),
            ("started", vec![self.started()], plain),
            ("agent", vec![self.agent()], plain),
        ];

        let value_width = width.saturating_sub(LABEL_WIDTH);
        fields
            .into_iter()
            .flat_map(|(label, values, style)| {
                let labels = iter::once(label).chain(iter::repeat(""));
                let values = values
                    .into_iter()
                    .flat_map(move |value| wrap(&value, value_width));
                labels.zip(values).map(move |(label, value)| {
                    Line::from(vec![
                        Span::styled(format!("{label:<LABEL_WIDTH$}"), theme::MUTED),
                        Span::styled(value, style),
                    ])
                })
            })
            .collect()
    }

    /// `Bash · shell`.
    fn tool(&self) -> String {
        let kind = match self.line.kind {
            Kind::Read => "read",
            Kind::Write => "write",
            Kind::Search => "search",
            Kind::Shell => "shell",
            Kind::Git => "git",
            Kind::Other => "other",
        };

        self.joined([printable(OsStr::new(&self.line.tool)), kind.to_owned()])
    }

    /// The first paths, relative to the root when under it, then how many more there are.
    fn paths(&self) -> Vec<String> {
        let relative = |path: &Path| match path.strip_prefix(self.context.root) {
            Ok(rest) if rest.as_os_str().is_empty() => ".".to_owned(),
            Ok(rest) => printable(rest.as_os_str()),
            Err(_) => printable(path.as_os_str()),
        };
        let paths = &self.line.paths;
        let more = paths.len().saturating_sub(MAX_PATHS);

        paths
            .iter()
            .take(MAX_PATHS)
            .map(|path| relative(path))
            .chain((more > 0).then(|| format!("+{more} more")))
            .collect()
    }

    fn commands(&self) -> Vec<String> {
        let commands = self.line.commands.iter();
        commands.flat_map(|text| printable_lines(text)).collect()
    }

    fn commit(&self) -> Vec<String> {
        let commit = self.line.commit.iter();
        commit.map(|sha| printable(OsStr::new(sha))).collect()
    }

    /// How the call ended, then every line of its reason, and the style of both.
    fn outcome(&self) -> (Vec<String>, Style) {
        let (word, reason, style) = match &self.line.outcome {
            Outcome::InProgress => ("running", None, Style::new().fg(theme::WORKING)),
            Outcome::Succeeded => ("succeeded", None, Style::new()),
            Outcome::Failed { error } => ("failed", error.as_deref(), theme::ERROR),
            Outcome::Denied { reason } => ("denied", reason.as_deref(), theme::ERROR),
            Outcome::Unknown => ("unknown: its end never arrived", None, theme::MUTED),
        };

        let rows = iter::once(word.to_owned())
            .chain(reason.into_iter().flat_map(printable_lines))
            .collect();
        (rows, style)
    }

    /// `21:56:40 · 16m ago · took 0.3s`. A running call has the pending glyph in place of how
    /// long it took; one whose start or end was never seen has neither.
    fn started(&self) -> String {
        let line = self.line;
        let took = match line.outcome {
            Outcome::InProgress => Some(self.context.glyphs.pending.to_owned()),
            Outcome::Unknown => None,
            // A call seen only at its end starts when it ends.
            Outcome::Succeeded | Outcome::Failed { .. } | Outcome::Denied { .. } => (line.at
                > line.started_at)
                .then(|| format!("took {}", duration(line.at - line.started_at))),
        };
        let ago = time_ago(line.started_at, self.context.now);

        self.joined(
            clock(line.started_at, self.time_zone)
                .into_iter()
                .chain([ago])
                .chain(took),
        )
    }

    /// `main agent`, or `explore · 1f2e3d4c`: the subagent's label and short id.
    fn agent(&self) -> String {
        match self.line.subagent.as_deref() {
            None => "main agent".to_owned(),
            Some(id) => self.joined([subagent_label(self.line), short_id(id)]),
        }
    }

    fn joined(&self, parts: impl IntoIterator<Item = String>) -> String {
        let parts: Vec<_> = parts.into_iter().collect();
        parts.join(&format!(" {} ", self.context.glyphs.separator))
    }
}

/// Each line of `text`, printable, a tab as four spaces.
fn printable_lines(text: &str) -> impl Iterator<Item = String> {
    text.lines()
        .map(|line| printable(OsStr::new(&line.replace('\t', "    "))))
}

/// `text` in rows at most `width` columns wide, broken after the last space that fits, or
/// inside a word longer than a row. A space at a break hangs past the row's end.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut rows = Vec::new();
    let mut row = String::new();
    let mut used = 0;
    for grapheme in Span::raw(text).styled_graphemes(Style::new()) {
        let columns = Span::raw(grapheme.symbol).width();
        if used + columns > width && grapheme.symbol != " " && !row.is_empty() {
            let rest = match row.rfind(' ') {
                Some(space) if Span::raw(&row[space + 1..]).width() + columns <= width => {
                    row.split_off(space + 1)
                }
                _ => String::new(),
            };
            used = Span::raw(rest.as_str()).width();
            rows.push(std::mem::replace(&mut row, rest));
        }
        row.push_str(grapheme.symbol);
        used += columns;
    }
    rows.push(row);

    rows
}

/// The time of day at `at`, in milliseconds since the epoch, in `time_zone`; `None` past the
/// last year a calendar holds.
fn clock(at: u64, time_zone: &TimeZone) -> Option<String> {
    let at = Timestamp::from_millisecond(i64::try_from(at).ok()?).ok()?;

    Some(time_zone.to_datetime(at).strftime("%H:%M:%S").to_string())
}

/// `ms` milliseconds in words: `<0.1s`, `0.3s`, `12s`, `1m05s` or `1h02m`.
fn duration(ms: u64) -> String {
    let seconds = ms / 1000;
    match ms {
        0..100 => "<0.1s".to_owned(),
        100..10_000 => format!("{seconds}.{}s", ms / 100 % 10),
        10_000..60_000 => format!("{seconds}s"),
        60_000..3_600_000 => format!("{}m{:02}s", seconds / 60, seconds % 60),
        _ => format!("{}h{:02}m", seconds / 3600, seconds / 60 % 60),
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use agent_filetree::theme::{self, GlyphSet};
    use agent_filetree_core::{Activity, Agent, GitAction, Kind, Phase, Store, WriteKind};
    use jiff::tz::{Offset, TimeZone};
    use proptest::prelude::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::style::Color;
    use ratatui::text::Span;

    use super::{InspectView, LineContext, clock, duration, wrap};
    use crate::test_fs::{self, ROOT};

    /// 21:56:40 UTC, 16 minutes before `test_fs::now()`.
    const AT: u64 = 1_699_999_000_000;

    fn started(kind: Kind, tool: &str) -> Activity {
        Activity {
            at: AT,
            tool: tool.into(),
            ..test_fs::activity("1", kind, Phase::Started)
        }
    }

    /// `call`'s end, `ms` milliseconds after its start.
    fn ended(call: &Activity, phase: Phase, ms: u64) -> Activity {
        Activity {
            phase,
            at: call.at + ms,
            ..call.clone()
        }
    }

    fn at(path: &str) -> PathBuf {
        Path::new(ROOT).join(path)
    }

    /// Inspect on the call `records` fold into, five and a half hours east of UTC.
    fn draw(records: &[Activity], width: u16, height: u16) -> Terminal<TestBackend> {
        let mut store = Store::default();
        for record in records {
            store.apply(record);
        }
        let view = InspectView {
            line: &store.family("ses_a").unwrap().feed[0],
            context: LineContext {
                root: Path::new(ROOT),
                glyphs: GlyphSet::Text.glyphs(),
                now: test_fs::now(),
            },
            time_zone: &TimeZone::fixed(Offset::from_seconds(19_800).unwrap()),
        };

        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| frame.render_widget(view, frame.area()))
            .unwrap();
        terminal
    }

    fn drawn(records: &[Activity], width: u16, height: u16) -> String {
        draw(records, width, height).backend().to_string()
    }

    fn edit() -> Activity {
        Activity {
            write_kind: Some(WriteKind::Modified),
            paths: vec![at("src/app.rs")],
            ..started(Kind::Write, "Edit")
        }
    }

    #[test]
    fn draws_an_edit() {
        let edit = edit();
        let end = ended(&edit, Phase::Succeeded, 300);

        insta::assert_snapshot!(drawn(&[edit, end], 60, 8));
    }

    #[test]
    fn draws_a_failed_shell_call() {
        let shell = Activity {
            commands: vec!["cargo test -p agent-filetree\n\tcargo clippy --all-targets".into()],
            ..started(Kind::Shell, "Bash")
        };
        let end = Activity {
            error: Some("exit status 101\n\nerror: could not compile `agent-filetree`".into()),
            ..ended(&shell, Phase::Failed, 65_000)
        };

        insta::assert_snapshot!(drawn(&[shell, end], 40, 16));
    }

    #[test]
    fn draws_a_delete() {
        let shell = Activity {
            commands: vec!["rm src/old.rs".into()],
            ..started(Kind::Shell, "Bash")
        };
        let effect = Activity {
            kind: Kind::Write,
            write_kind: Some(WriteKind::Deleted),
            paths: vec![at("src/old.rs")],
            ..ended(&shell, Phase::Succeeded, 40)
        };

        insta::assert_snapshot!(drawn(&[shell, effect], 60, 9));
    }

    #[test]
    fn draws_a_running_call() {
        let search = Activity {
            paths: vec![PathBuf::from(ROOT)],
            ..started(Kind::Search, "Grep")
        };

        insta::assert_snapshot!(drawn(&[search], 60, 8));
    }

    #[test]
    fn draws_a_subagents_commit() {
        let commit = Activity {
            agent: Agent::ClaudeCode,
            agent_id: Some("a1b2c3d4e5f60718".into()),
            agent_type: Some("general-purpose".into()),
            commands: vec!["git commit -m wip".into()],
            paths: ["a.rs", "b.rs", "c.rs", "d.rs", "e.rs", "f.rs"]
                .map(at)
                .to_vec(),
            ..started(Kind::Git, "Bash")
        };
        let end = Activity {
            git_action: Some(GitAction::Commit),
            commit: Some("4f28b37".into()),
            ..ended(&commit, Phase::Succeeded, 1_200)
        };

        insta::assert_snapshot!(drawn(&[commit, end], 60, 14));
    }

    #[test]
    fn how_long_a_call_took_needs_its_start_and_its_end() {
        let start = edit();
        let cases = [
            (vec![start.clone()], "03:26:40 - 16m ago - ."),
            (
                vec![start.clone(), ended(&start, Phase::Denied, 300)],
                "03:26:40 - 16m ago - took 0.3s",
            ),
            (
                vec![ended(&start, Phase::Succeeded, 0)],
                "03:26:40 - 16m ago",
            ),
        ];
        for (records, expected) in cases {
            let text = drawn(&records, 60, 8);
            let row = text.lines().find(|row| row.contains("started")).unwrap();
            let value = row.split("started").nth(1).unwrap();
            assert_eq!(value.trim_matches(['|', '"', ' ']), expected);
        }
    }

    #[test]
    fn the_glyph_and_the_outcome_take_the_calls_colours() {
        let start = edit();
        let cases = [
            (
                vec![start.clone()],
                theme::WORKING,
                "running",
                theme::WORKING,
            ),
            (
                vec![ended(&start, Phase::Succeeded, 0)],
                Color::Yellow,
                "succeeded",
                Color::Reset,
            ),
            (
                vec![ended(&start, Phase::Denied, 0)],
                Color::Red,
                "denied",
                Color::Red,
            ),
        ];
        for (records, glyph, outcome, colour) in cases {
            let terminal = draw(&records, 60, 8);
            let buffer = terminal.backend().buffer();

            assert_eq!(buffer[(2, 0)].fg, glyph, "{outcome}");
            assert_eq!(buffer[(10, 3)].symbol(), &outcome[..1]);
            assert_eq!(buffer[(10, 3)].fg, colour, "{outcome}");
        }
    }

    #[test]
    fn escape_sequences_and_carriage_returns_draw_as_printable_text() {
        let hostile = "a\u{1b}[31mb\rc\u{9b}2Jd";
        let call = Activity {
            agent: Agent::ClaudeCode,
            agent_id: Some(hostile.into()),
            agent_type: Some(hostile.into()),
            commands: vec![hostile.into()],
            paths: vec![at(hostile)],
            error: Some(hostile.into()),
            commit: Some(hostile.into()),
            ..started(Kind::Shell, hostile)
        };
        let end = ended(&call, Phase::Failed, 1);

        let terminal = draw(&[call, end], 60, 12);

        let cells = terminal.backend().buffer().content();
        assert!(
            cells
                .iter()
                .all(|cell| !cell.symbol().contains(char::is_control))
        );
        let text = terminal.backend().to_string();
        assert_eq!(text.matches("a[31mbc2Jd").count(), 7, "{text}");
    }

    #[test]
    fn rows_past_the_frame_are_counted_on_it() {
        let shell = Activity {
            commands: vec!["1\n2\n3\n4\n5".into()],
            ..started(Kind::Shell, "Bash")
        };

        let cut = drawn(std::slice::from_ref(&shell), 40, 10);
        assert!(cut.contains(" 1 more row "), "{cut}");
        assert!(drawn(std::slice::from_ref(&shell), 40, 9).contains(" 2 more rows "));
        assert!(!drawn(&[shell], 40, 11).contains("more row"));
    }

    #[test]
    fn a_long_name_leaves_the_mark_on_the_title() {
        let edit = Activity {
            paths: vec![at("a_file_with_a_very_long_name_that_overflows.rs")],
            ..edit()
        };

        let text = drawn(&[edit], 40, 8);

        let title = text.lines().next().unwrap();
        assert_eq!(title, "\"+ > edited ~that_overflows.rs  inspect +\"");
    }

    #[test]
    fn a_frame_with_no_room_draws_nothing_inside() {
        for (width, height) in [(0, 0), (1, 1), (2, 2), (12, 3)] {
            draw(&[edit()], width, height);
        }
    }

    #[test]
    fn wrapping_breaks_after_spaces_and_inside_long_words() {
        for (text, width, rows) in [
            ("", 5, vec![""]),
            ("cargo test -p core", 9, vec!["cargo ", "test -p ", "core"]),
            ("cargo test", 5, vec!["cargo ", "test"]),
            ("run abcdefgh", 6, vec!["run ", "abcdef", "gh"]),
            ("漢字漢字", 5, vec!["漢字", "漢字"]),
            (" abcd漢字", 5, vec![" abcd", "漢字"]),
            ("ab", 0, vec!["a", "b"]),
        ] {
            assert_eq!(wrap(text, width), rows, "{text}");
        }
    }

    proptest! {
        #[test]
        fn wrapped_rows_fit_and_lose_nothing(text in "[ a漢]{0,30}", width in 2_usize..12) {
            let rows = wrap(&text, width);

            prop_assert_eq!(rows.concat(), text);
            for row in &rows {
                prop_assert!(Span::raw(row.trim_end_matches(' ')).width() <= width, "{rows:?}");
            }
        }
    }

    #[test]
    fn durations_keep_one_or_two_units() {
        for (ms, text) in [
            (99, "<0.1s"),
            (100, "0.1s"),
            (9_999, "9.9s"),
            (10_000, "10s"),
            (65_000, "1m05s"),
            (3_720_000, "1h02m"),
        ] {
            assert_eq!(duration(ms), text);
        }
    }

    #[test]
    fn the_clock_uses_the_offset_in_force_when_the_call_started() {
        let zone = TimeZone::posix("EST5EDT,M3.2.0,M11.1.0").unwrap();
        let july_noon_utc = 1_688_212_800_000;
        let december_noon_utc = 1_701_432_000_000;

        assert_eq!(clock(july_noon_utc, &zone).unwrap(), "08:00:00");
        assert_eq!(clock(december_noon_utc, &zone).unwrap(), "07:00:00");
        assert_eq!(clock(u64::MAX, &zone), None);
    }
}
