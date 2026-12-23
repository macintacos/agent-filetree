//! What the page of a feed line says of its call: a title, and one labelled field after another.

use std::ffi::OsStr;
use std::iter;
use std::path::Path;

use agent_filetree::theme::{self, Ink};
use agent_filetree_core::{FeedLine, Kind, Outcome};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use ratatui::buffer::CellWidth;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::feed::{LineContext, glyph, glyph_style, shown_paths, subagent_label, time_ago, verb};
use super::jump::fit;
use super::{printable, short_id};

/// The widest label, `command`, and the two spaces after it.
const LABEL_WIDTH: usize = 9;

/// How many paths are listed before the rest are only counted.
const MAX_PATHS: usize = 4;

/// `○ edited app.rs`: the call's first file or folder, else its tool, cut to fit `width` columns.
pub(super) fn title(line: &FeedLine, context: &LineContext<'_>, width: usize) -> Line<'static> {
    let glyphs = context.glyphs;
    let name = shown_paths(line, context.root)
        .next()
        .and_then(|path| path.file_name())
        .map_or_else(|| printable(OsStr::new(&line.tool)), printable);

    let mut title = Line::from(vec![
        Span::styled(glyph(line, glyphs), glyph_style(line)),
        Span::raw(format!(" {} ", verb(line))),
    ]);
    let room = width.saturating_sub(title.width());
    title.push_span(fit(&name, room, glyphs.ellipsis));

    title
}

/// `line`'s call, one labelled field after another, its start time in `time_zone`, its values
/// wrapped to `width` columns.
// ponytail: wraps the whole call each frame to count the rows below, 8 ms for a 1 MiB command;
// keep the rows between frames if longer ones turn up.
pub(super) fn details(
    line: &FeedLine,
    context: &LineContext<'_>,
    time_zone: &TimeZone,
    width: usize,
) -> Vec<Line<'static>> {
    let fields = Fields {
        line,
        context,
        time_zone,
    };
    fields.rows(width)
}

/// What the details say of a call.
struct Fields<'a> {
    line: &'a FeedLine,
    context: &'a LineContext<'a>,
    time_zone: &'a TimeZone,
}

impl Fields<'_> {
    /// Every field's rows, `width` columns wide, its label on the first. A field the call has
    /// nothing for has none.
    fn rows(&self, width: usize) -> Vec<Line<'static>> {
        let (outcome, outcome_style) = self.outcome();
        let plain = Style::new();
        let quiet = self.context.ink(Ink::Quiet);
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
                        Span::styled(format!("{label:<LABEL_WIDTH$}"), quiet),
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
        let paths = &self.line.paths;
        let more = paths.len().saturating_sub(MAX_PATHS);

        paths
            .iter()
            .take(MAX_PATHS)
            .map(|path| relative(path, self.context.root))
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
            Outcome::Unknown => (
                "unknown: its end never arrived",
                None,
                self.context.ink(Ink::Quiet),
            ),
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
        let took = match (&line.outcome, line.at.saturating_sub(line.started_at)) {
            (Outcome::InProgress, _) => Some(self.context.glyphs.pending.to_owned()),
            // A call seen only at its end starts when it ends.
            (Outcome::Unknown, _) | (_, 0) => None,
            (_, ms) => Some(format!("took {}", duration(ms))),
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

/// `path`, printable, relative to `root` when under it; the root itself is `.`.
fn relative(path: &Path, root: &Path) -> String {
    match path.strip_prefix(root) {
        Ok(rest) if rest.as_os_str().is_empty() => ".".to_owned(),
        Ok(rest) => printable(rest.as_os_str()),
        Err(_) => printable(path.as_os_str()),
    }
}

/// Each line of `text`, printable, a tab as four spaces. Tab stops are ignored on purpose: a
/// wrapped value has no columns to line up.
fn printable_lines(text: &str) -> impl Iterator<Item = String> {
    text.lines()
        .map(|line| printable(OsStr::new(&line.replace('\t', "    "))))
}

/// `text` in rows at most `width` columns wide, broken after the last space that fits, or
/// inside a word longer than a row. A space at a break hangs past the row's end. Measured with
/// `cell_width`, as ratatui places text: `Span::width` is less for half-width katakana marks.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut rows = Vec::new();
    let mut row = String::new();
    let mut used = 0;
    for grapheme in Span::raw(text).styled_graphemes(Style::new()) {
        let columns = usize::from(grapheme.symbol.cell_width());
        if used + columns > width && grapheme.symbol != " " && !row.is_empty() {
            let rest = match row.rfind(' ') {
                Some(space) if usize::from(row[space + 1..].cell_width()) + columns <= width => {
                    row.split_off(space + 1)
                }
                _ => String::new(),
            };
            used = usize::from(rest.cell_width());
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

    use agent_filetree::theme::{self, GlyphSet, Ink};
    use agent_filetree_core::{
        Activity, Agent, FeedLine, GitAction, Kind, Phase, Store, WriteKind,
    };
    use jiff::tz::{Offset, TimeZone};
    use proptest::prelude::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::buffer::CellWidth;
    use ratatui::style::Color;
    use ratatui::text::Text;

    use super::{LineContext, clock, details, duration, title, wrap};
    use crate::test_fs::{self, ROOT};
    use crate::ui::tests::van_helsing_shades;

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

    /// The line `records` fold into.
    fn folded(records: &[Activity]) -> FeedLine {
        let mut store = Store::default();
        for record in records {
            store.apply(record);
        }
        store.family("ses_a").unwrap().feed[0].clone()
    }

    /// The line of `call`, whose turn ended before the call did.
    fn cut_off(call: &Activity) -> FeedLine {
        let mut store = Store::default();
        store.apply(&Activity {
            agent: Agent::ClaudeCode,
            ..call.clone()
        });
        store.turn_ended("ses_a", call.at + 300);
        store.family("ses_a").unwrap().feed[0].clone()
    }

    /// The title and the fields of the call `records` fold into.
    fn draw(records: &[Activity], width: u16, height: u16) -> Terminal<TestBackend> {
        draw_line(&folded(records), width, height)
    }

    /// The title and the fields of `line`, five and a half hours east of UTC.
    fn draw_line(line: &FeedLine, width: u16, height: u16) -> Terminal<TestBackend> {
        let context = LineContext {
            root: Path::new(ROOT),
            glyphs: GlyphSet::Text.glyphs(),
            shades: van_helsing_shades(),
            now: test_fs::now(),
        };
        let time_zone = TimeZone::fixed(Offset::from_seconds(19_800).unwrap());
        let mut lines = vec![title(line, &context, width.into())];
        lines.extend(details(line, &context, &time_zone, width.into()));

        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| frame.render_widget(Text::from(lines), frame.area()))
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

        insta::assert_snapshot!(drawn(&[edit, end], 58, 6));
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

        insta::assert_snapshot!(drawn(&[shell, end], 32, 14));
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

        insta::assert_snapshot!(drawn(&[shell, effect], 58, 7));
    }

    #[test]
    fn draws_a_running_call() {
        let search = Activity {
            paths: vec![PathBuf::from(ROOT)],
            ..started(Kind::Search, "Grep")
        };

        insta::assert_snapshot!(drawn(&[search], 58, 6));
    }

    #[test]
    fn draws_a_subagents_commit() {
        let commit = Activity {
            agent: Agent::ClaudeCode,
            agent_id: Some("a1b2c3d4e5f60718".into()),
            agent_type: Some("general-purpose".into()),
            commands: vec!["git commit -m wip".into()],
            paths: vec![
                at("a.rs"),
                PathBuf::from("/tmp/outside.rs"),
                at("c.rs"),
                at("d.rs"),
                at("e.rs"),
                at("f.rs"),
            ],
            ..started(Kind::Git, "Bash")
        };
        let end = Activity {
            git_action: Some(GitAction::Commit),
            commit: Some("4f28b37".into()),
            ..ended(&commit, Phase::Succeeded, 1_200)
        };

        insta::assert_snapshot!(drawn(&[commit, end], 58, 14));
    }

    #[test]
    fn how_long_a_call_took_needs_its_start_and_its_end() {
        let start = edit();
        let cases = [
            (
                folded(std::slice::from_ref(&start)),
                "03:26:40 - 16m ago - .",
            ),
            (
                folded(&[start.clone(), ended(&start, Phase::Denied, 300)]),
                "03:26:40 - 16m ago - took 0.3s",
            ),
            (
                folded(&[ended(&start, Phase::Succeeded, 0)]),
                "03:26:40 - 16m ago",
            ),
            (cut_off(&start), "03:26:40 - 16m ago"),
        ];
        for (line, expected) in cases {
            let text = draw_line(&line, 60, 8).backend().to_string();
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
                folded(std::slice::from_ref(&start)),
                theme::WORKING,
                "running",
                theme::WORKING,
            ),
            (
                folded(&[ended(&start, Phase::Succeeded, 0)]),
                Color::Yellow,
                "succeeded",
                Color::Reset,
            ),
            (
                folded(&[ended(&start, Phase::Denied, 0)]),
                Color::Red,
                "denied",
                Color::Red,
            ),
            (
                cut_off(&start),
                Color::Reset,
                "unknown",
                van_helsing_shades().ink(Ink::Quiet),
            ),
        ];
        for (line, glyph_colour, outcome, outcome_colour) in cases {
            let terminal = draw_line(&line, 60, 8);
            let buffer = terminal.backend().buffer();

            assert_eq!(buffer[(0, 0)].fg, glyph_colour, "{outcome}");
            assert_eq!(buffer[(9, 3)].symbol(), &outcome[..1]);
            assert_eq!(buffer[(9, 3)].fg, outcome_colour, "{outcome}");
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
    fn draws_a_call_that_named_no_file() {
        let shell = Activity {
            commands: vec!["cargo test".into()],
            ..started(Kind::Shell, "Bash")
        };

        insta::assert_snapshot!(drawn(&[shell], 58, 6));
    }

    #[test]
    fn a_long_name_is_cut_from_the_left() {
        let edit = Activity {
            paths: vec![at("a_file_with_a_very_long_name_that_overflows.rs")],
            ..edit()
        };

        let text = drawn(&[edit], 40, 8);

        let title = text.lines().next().unwrap();
        assert_eq!(title, "\"E edited ~ry_long_name_that_overflows.rs\"");
    }

    #[test]
    fn a_tiny_frame_does_not_panic() {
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
        // From 3 columns, the most ratatui gives one of these graphemes: `ﾊﾟ`.
        #[test]
        fn wrapped_rows_fit_and_lose_nothing(text in "([ a漢]|ﾊﾟ){0,30}", width in 3_u16..12) {
            let rows = wrap(&text, usize::from(width));

            prop_assert_eq!(rows.concat(), text);
            for row in &rows {
                prop_assert!(row.trim_end_matches(' ').cell_width() <= width, "{rows:?}");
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
