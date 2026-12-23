//! What the page of a feed line says of its call: a title, one labelled field after another, and
//! what the diff under them is.

use std::ffi::OsStr;
use std::iter;
use std::path::Path;

use agent_filetree::theme::{self, Ink};
use agent_filetree_core::{FeedLine, Kind, Outcome};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::feed::{LineContext, call_title, glyph, glyph_style, subagent_label, time_ago};
use super::{printable, short_id};
use crate::app::wrap::wrap;

/// The widest label, `command`, and the two spaces after it.
const LABEL_WIDTH: usize = 9;

/// How many paths are listed before the rest are only counted.
const MAX_PATHS: usize = 4;

/// `✎ app.rs`, or `✎ editing app.rs` while the call runs: the glyph and the name of its feed line,
/// cut to fit `width` columns.
pub(super) fn title(line: &FeedLine, context: &LineContext<'_>, width: usize) -> Line<'static> {
    let glyphs = context.glyphs;
    let mut title = Line::from(vec![
        Span::styled(glyph(line, glyphs), glyph_style(line)),
        Span::raw(" "),
    ]);
    let room = width.saturating_sub(title.width());
    title.push_span(call_title(line, context.root, room, glyphs.ellipsis));

    title
}

/// `line`'s call, one labelled field after another, its start time in `time_zone`, its values
/// wrapped to `width` columns.
// ponytail: wraps the whole call each frame to count the rows below, 10 to 31 ms for a 1 MiB
// command; keep the rows between frames if longer ones turn up.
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

/// What the diff under a call's details is, whatever the call did, in `width` cells where the pane
/// has room for the words at all.
pub(super) fn diff_heading(width: u16) -> &'static str {
    let whole = "changes since the last commit";

    if usize::from(width) < whole.len() {
        "changes since last commit"
    } else {
        whole
    }
}

/// What a page or a peek with `width` columns for it says in place of an empty diff.
pub(super) fn unchanged(width: u16) -> &'static str {
    let forms = [
        "unchanged since the last commit",
        "unchanged since last commit",
    ];

    forms
        .into_iter()
        .find(|form| form.len() <= usize::from(width))
        .unwrap_or("unchanged")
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
        let value_width = width.saturating_sub(LABEL_WIDTH);
        let facts = |parts| self.facts(parts, value_width);
        let (outcome, outcome_style) = self.outcome();
        let plain = Style::new();
        let quiet = self.context.ink(Ink::Quiet);
        let fields = [
            ("outcome", outcome, outcome_style),
            ("command", self.commands(), plain),
            ("path", self.paths(), plain),
            ("commit", self.commit(), plain),
            ("started", facts(self.started()), plain),
            ("took", self.took().into_iter().collect(), plain),
            ("agent", facts(self.agent()), plain),
            ("tool", facts(self.tool()), plain),
        ];

        fields
            .into_iter()
            .flat_map(|(label, values, style)| {
                let labels = iter::once(label).chain(iter::repeat(""));
                let values = values
                    .into_iter()
                    .flat_map(move |value| wrapped(value, value_width));
                labels.zip(values).map(move |(label, value)| {
                    Line::from(vec![
                        Span::styled(format!("{label:<LABEL_WIDTH$}"), quiet),
                        Span::styled(value, style),
                    ])
                })
            })
            .collect()
    }

    /// `parts` in rows at most `width` columns wide, as many to a row as fit, with the separator
    /// only between two on the same row.
    fn facts(&self, parts: Vec<String>, width: usize) -> Vec<String> {
        let mut rows: Vec<String> = Vec::new();
        for part in parts {
            let joined = rows
                .last()
                .map(|row| format!("{row} {} {part}", self.context.glyphs.separator))
                .filter(|joined| Span::raw(joined).width() <= width);
            match (joined, rows.last_mut()) {
                (Some(joined), Some(row)) => *row = joined,
                _ => rows.push(part),
            }
        }

        rows
    }

    /// `Bash` and `shell`.
    fn tool(&self) -> Vec<String> {
        let kind = match self.line.kind {
            Kind::Read => "read",
            Kind::Write => "write",
            Kind::Search => "search",
            Kind::Shell => "shell",
            Kind::Git => "git",
            Kind::Other => "other",
        };

        vec![printable(OsStr::new(&self.line.tool)), kind.to_owned()]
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
            Outcome::Succeeded => ("succeeded", None, self.context.ink(Ink::Quiet)),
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

    /// `21:56:40` and `16m ago`.
    fn started(&self) -> Vec<String> {
        let at = self.line.started_at;
        let ago = time_ago(at, self.context.now);

        clock(at, self.time_zone).into_iter().chain([ago]).collect()
    }

    /// How long the call took; `None` while it runs, or when its start or end was never seen.
    fn took(&self) -> Option<String> {
        let line = self.line;
        match (&line.outcome, line.at.saturating_sub(line.started_at)) {
            // A call seen only at its end starts when it ends.
            (Outcome::InProgress | Outcome::Unknown, _) | (_, 0) => None,
            (_, ms) => Some(duration(ms)),
        }
    }

    /// `main agent`, or a subagent's label, such as `explore`, and its short id.
    fn agent(&self) -> Vec<String> {
        match self.line.subagent.as_deref() {
            None => vec!["main agent".to_owned()],
            Some(id) => vec![subagent_label(self.line), short_id(id)],
        }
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

/// `value` in rows at most `width` columns wide.
fn wrapped(value: String, width: usize) -> impl Iterator<Item = String> {
    let rows = wrap(&value, width, width);

    rows.into_iter().map(move |row| value[row].to_owned())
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
    use std::iter;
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

    use super::{LABEL_WIDTH, LineContext, clock, details, duration, title};
    use crate::test_fs::{self, ROOT};
    use crate::ui::tests::{row_text, van_helsing_shades};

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

    fn context() -> LineContext<'static> {
        LineContext {
            root: Path::new(ROOT),
            glyphs: GlyphSet::Text.glyphs(),
            shades: van_helsing_shades(),
            now: test_fs::now(),
        }
    }

    /// The title and the fields of `line`, five and a half hours east of UTC.
    fn draw_line(line: &FeedLine, width: u16, height: u16) -> Terminal<TestBackend> {
        let context = context();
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

    /// The rows of `field`'s value on the page of `line`, `room` columns wide.
    fn value_rows(line: &FeedLine, field: &str, room: usize) -> Vec<String> {
        let rows = details(line, &context(), &TimeZone::UTC, LABEL_WIDTH + room);
        let mut rows = rows.iter().map(|row| {
            let [label, value] = &row.spans[..] else {
                panic!("a label and a value in {row:?}")
            };
            (
                label.content.trim_end().to_owned(),
                value.content.to_string(),
            )
        });

        let (_, first) = rows.find(|(label, _)| label == field).unwrap();
        let rest = rows.take_while(|(label, _)| label.is_empty());
        iter::once(first)
            .chain(rest.map(|(_, value)| value))
            .collect()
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
            (folded(std::slice::from_ref(&start)), None),
            (
                folded(&[start.clone(), ended(&start, Phase::Denied, 300)]),
                Some("0.3s"),
            ),
            (folded(&[ended(&start, Phase::Succeeded, 0)]), None),
            (cut_off(&start), None),
        ];
        for (line, expected) in cases {
            let terminal = draw_line(&line, 60, 9);
            let took = (0..9)
                .map(|y| row_text(&terminal, y))
                .find_map(|row| Some(row.strip_prefix("took")?.trim().to_owned()));

            assert_eq!(took.as_deref(), expected);
        }
    }

    #[test]
    fn facts_too_wide_for_one_row_take_one_each_without_a_loose_separator() {
        let read = Activity {
            agent: Agent::ClaudeCode,
            agent_id: Some("a1b2c3d4e5f60718".into()),
            agent_type: Some("general-purpose".into()),
            ..started(Kind::Read, "Read")
        };
        let end = ended(&read, Phase::Succeeded, 300);

        // A pane of 30 columns has 26 for the fields.
        let terminal = draw(&[read, end], 26, 8);

        let rows: Vec<String> = (2..8)
            .map(|y| row_text(&terminal, y).trim_end().to_owned())
            .collect();
        assert_eq!(
            rows,
            [
                "started  03:26:40",
                "         16m ago",
                "took     0.3s",
                "agent    general-purpose",
                "         e5f60718",
                "tool     Read - read",
            ]
        );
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
                van_helsing_shades().ink(Ink::Quiet),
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
            assert_eq!(buffer[(9, 1)].symbol(), &outcome[..1]);
            assert_eq!(buffer[(9, 1)].fg, outcome_colour, "{outcome}");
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
        // The title names the command, whose words the carriage return parts.
        assert_eq!(text.matches("a[31mbc2Jd").count(), 6, "{text}");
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
    fn the_title_names_the_call_as_the_feed_does_and_says_what_a_running_one_is_doing() {
        let shell = |command: &str| Activity {
            commands: vec![command.into()],
            ..started(Kind::Shell, "Bash")
        };
        let commit = Activity {
            git_action: Some(GitAction::Commit),
            ..shell("git commit -m 'Refresh sessions'")
        };
        let delete = Activity {
            write_kind: Some(WriteKind::Deleted),
            ..edit()
        };
        let read = Activity {
            paths: vec![at("src/app.rs")],
            ..started(Kind::Read, "Read")
        };
        for (call, name, doing) in [
            (edit(), "app.rs", "editing app.rs"),
            (delete, "app.rs", "deleting app.rs"),
            (read, "app.rs", "reading app.rs"),
            (shell("cargo test"), "cargo test", "running cargo test"),
            (commit, "Refresh sessions", "committing Refresh sessions"),
            (started(Kind::Search, "Grep"), "Grep", "running Grep"),
        ] {
            let end = ended(&call, Phase::Succeeded, 300);
            let title = |records: &[Activity]| {
                let row = row_text(&draw(records, 40, 1), 0);
                row.trim_end()[2..].to_owned()
            };

            assert_eq!(title(&[call.clone(), end]), name);
            assert_eq!(title(&[call]), doing);
        }
    }

    #[test]
    fn a_long_name_loses_its_middle() {
        let edit = Activity {
            paths: vec![at("a_file_with_a_very_long_name_that_overflows.rs")],
            ..edit()
        };

        let end = ended(&edit, Phase::Succeeded, 300);
        let text = drawn(&[edit, end], 40, 8);

        let title = text.lines().next().unwrap();
        assert_eq!(title, "\"E a_file_with_a_very_~_that_overflows.rs\"");
    }

    #[test]
    fn a_tiny_frame_does_not_panic() {
        for (width, height) in [(0, 0), (1, 1), (2, 2), (12, 3)] {
            draw(&[edit()], width, height);
        }
    }

    #[test]
    fn a_long_value_breaks_where_code_breaks() {
        let path = |path: &str| Activity {
            paths: vec![at(path)],
            ..edit()
        };
        let command = |command: &str| Activity {
            commands: vec![command.into()],
            ..started(Kind::Shell, "Bash")
        };
        let denied = Activity {
            reason: Some(
                "agent-filetree: crates/api/.env is guarded; ask the user before changing it"
                    .into(),
            ),
            ..ended(&edit(), Phase::Denied, 1)
        };

        for (call, field, rows) in [
            (
                path("crates/api/src/auth/session.rs"),
                "path",
                &["crates/api/src/", "auth/session.rs"][..],
            ),
            (
                path("web/src/hooks/use-session.ts"),
                "path",
                &["web/src/hooks/", "use-session.ts"],
            ),
            (
                path("docs/認証/セッション.md"),
                "path",
                &["docs/認証/", "セッション.md"],
            ),
            (
                command("cargo test -p orbit-api --test auth_flow -- --nocapture"),
                "command",
                &[
                    "cargo test -p",
                    "orbit-api --test",
                    "auth_flow --",
                    "--nocapture",
                ],
            ),
            (
                command("git commit -m \"Refresh the sessions\""),
                "command",
                &["git commit -m", "\"Refresh the", "sessions\""],
            ),
            (
                denied,
                "outcome",
                &[
                    "denied",
                    "agent-filetree:",
                    "crates/api/.env",
                    "is guarded; ask",
                    "the user before",
                    "changing it",
                ],
            ),
        ] {
            // A pane of 30 columns has 17 for a value.
            assert_eq!(value_rows(&folded(&[call]), field, 17), rows);
        }
    }

    proptest! {
        // From 3 columns, the most ratatui gives one of these graphemes: `ﾊﾟ`.
        #[test]
        fn a_value_fits_its_column_and_loses_only_the_spaces_at_a_break(
            text in "([ a漢/.\"-]|ﾊﾟ){1,30}",
            room in 3_usize..12,
        ) {
            let call = Activity {
                commands: vec![text.clone()],
                ..started(Kind::Shell, "Bash")
            };

            let rows = value_rows(&folded(&[call]), "command", room);

            let mut left = text.as_str();
            for row in &rows {
                prop_assert!(usize::from(row.cell_width()) <= room, "{rows:?}");
                let after = left.strip_prefix(row.as_str());
                prop_assert!(after.is_some(), "{left:?} in {rows:?}");
                left = after.unwrap().trim_start_matches(' ');
            }
            prop_assert_eq!(left, "");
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
