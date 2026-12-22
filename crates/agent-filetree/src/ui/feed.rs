//! The activity feed: a title rule, then one line per agent call, newest at the bottom; also
//! words the branch row's last git call.

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agent_filetree::theme::{self, Glyphs};
use agent_filetree_core::{Family, FeedLine, GitAction, Kind, Outcome, WriteKind};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;

use super::jump::fit;
use super::printable;
use super::tree_view::format_age;

/// The widest verb, `committed`, and the space after it.
const VERB_WIDTH: usize = 10;

/// What every feed line is drawn against: the root its paths are shown relative to, the
/// glyphs, and the instant its age counts back from.
#[derive(Debug, Clone, Copy)]
pub(super) struct LineContext<'a> {
    pub root: &'a Path,
    pub glyphs: &'static Glyphs,
    pub now: SystemTime,
}

/// The title rule, then the lines that fit: the newest, or from the cursor's offset while the
/// feed holds the keys; a muted empty state before the family has any.
#[derive(Debug)]
pub(super) struct FeedView<'a> {
    pub family: Option<&'a Family>,
    pub context: LineContext<'a>,
    /// Some while the feed holds the keys.
    pub cursor: Option<FeedCursor>,
}

/// The active feed's first shown line and cursor, as indices into the family's feed.
#[derive(Debug, Clone, Copy)]
pub(super) struct FeedCursor {
    pub offset: usize,
    pub cursor: usize,
}

impl Widget for FeedView<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.height == 0 {
            return;
        }
        let width = usize::from(area.width);
        let rule_style = if self.cursor.is_some() {
            theme::ACTIVE_BORDER
        } else {
            theme::MUTED
        };
        let lines = self.family.map(|family| &family.feed);
        let note = self
            .family
            .is_some_and(|family| family.truncated)
            .then_some(" older activity not loaded ");
        let subagents = lines.map_or_else(Vec::new, |lines| subagents(lines, self.context.now));
        title_rule(self.context.glyphs, note, &subagents, rule_style, width)
            .render(Rect { height: 1, ..area }, buf);

        let body = Rect {
            y: area.y + 1,
            height: area.height - 1,
            ..area
        };
        let Some(lines) = lines.filter(|lines| !lines.is_empty()) else {
            return Line::styled("No activity yet", theme::MUTED).render(body, buf);
        };
        let first_shown = match self.cursor {
            Some(cursor) => cursor.offset,
            None => lines.len().saturating_sub(usize::from(body.height)),
        };
        let rows = lines.iter().enumerate().skip(first_shown);
        for (y, (index, line)) in (body.y..body.bottom()).zip(rows) {
            let row = Rect {
                y,
                height: 1,
                ..body
            };
            feed_line(line, self.context, width).render(row, buf);
            if self.cursor.is_some_and(|cursor| cursor.cursor == index) {
                buf.set_style(row, theme::CURSOR_ROW);
            }
        }
    }
}

/// How long ago the call started, or the pending glyph while it runs. At most three cells, so
/// what follows starts in one column: ten months up to a year reads `1y`.
fn age_text(line: &FeedLine, context: LineContext) -> String {
    if line.outcome == Outcome::InProgress {
        return context.glyphs.pending.to_owned();
    }

    let started_at = UNIX_EPOCH + Duration::from_millis(line.started_at);
    let age = format_age(started_at, context.now);
    if age.len() > 3 { "1y".to_owned() } else { age }
}

/// `── Activity ───` drawn in `rule_style`, with `note` on its right, then the subagents'
/// calls, dropped from the right when they do not fit.
fn title_rule(
    glyphs: &Glyphs,
    note: Option<&'static str>,
    subagents: &[SubagentCalls],
    rule_style: Style,
    width: usize,
) -> Line<'static> {
    let rule = glyphs.border.horizontal_top;
    let title = " Activity ";
    let note = note.unwrap_or_default();
    let mut summary = summary_spans(subagents);
    let fixed_width = 2 + title.len() + note.len() + 2;
    while !summary.is_empty()
        && fixed_width + summary.iter().map(Span::width).sum::<usize>() + 1 > width
    {
        summary.pop();
    }
    if !summary.is_empty() {
        summary.push(Span::raw(" "));
    }
    let used = fixed_width + summary.iter().map(Span::width).sum::<usize>();
    let fill = rule.repeat(width.saturating_sub(used));

    let mut spans = vec![
        Span::styled(rule.repeat(2), rule_style),
        Span::styled(title, theme::HELP_HEADING),
        Span::styled(fill, rule_style),
        Span::styled(note, theme::MUTED),
    ];
    spans.extend(summary);
    spans.push(Span::styled(rule.repeat(2), rule_style));
    Line::from(spans)
}

/// ` 1 active  explore 14  general 3`: the active count, then each subagent's calls, active
/// ones in the accent.
fn summary_spans(subagents: &[SubagentCalls]) -> Vec<Span<'static>> {
    if subagents.is_empty() {
        return Vec::new();
    }
    let active = subagents.iter().filter(|subagent| subagent.active).count();
    let mut spans = vec![Span::styled(format!(" {active} active"), theme::MUTED)];
    spans.extend(subagents.iter().map(|subagent| {
        let style = if subagent.active {
            Style::new().fg(theme::ACCENT)
        } else {
            theme::MUTED
        };
        Span::styled(format!("  {} {}", subagent.label, subagent.calls), style)
    }));
    spans
}

/// What the call did, in the past tense: its outcome when it did not succeed, then its git
/// action, then its write, then its kind.
fn verb(line: &FeedLine) -> &'static str {
    if let Some(verb) = outcome_or_git_verb(line) {
        return verb;
    }

    // A shell call's kind comes from its first record and its writes join later, so the
    // write names it: `rm foo` deleted.
    match (line.write_kind, line.kind) {
        (Some(WriteKind::Created), _) => "created",
        (Some(WriteKind::Deleted), _) => "deleted",
        (Some(WriteKind::Modified | WriteKind::Moved), _) | (None, Kind::Write) => "edited",
        (None, Kind::Read) => "read",
        (None, Kind::Search) => "searched",
        (None, Kind::Shell | Kind::Git | Kind::Other) => "ran",
    }
}

/// The verb a call's outcome or git action gives it; `None` when only its write or kind can.
fn outcome_or_git_verb(line: &FeedLine) -> Option<&'static str> {
    match &line.outcome {
        Outcome::Denied { .. } => Some("denied"),
        Outcome::Failed { .. } => Some("failed"),
        _ if line.git_actions.contains(&GitAction::Push) => Some("pushed"),
        _ if line.git_actions.contains(&GitAction::Commit) => Some("committed"),
        _ => None,
    }
}

/// Whether the call ran git: its kind says so, or a shell call that took a git action.
fn is_git(line: &FeedLine) -> bool {
    line.kind == Kind::Git || !line.git_actions.is_empty()
}

/// Whether the line names its command rather than its path.
fn names_command(line: &FeedLine) -> bool {
    is_git(line)
        || match line.kind {
            Kind::Shell | Kind::Git | Kind::Other => true,
            Kind::Read | Kind::Write | Kind::Search => false,
        }
}

/// The paths `line` names other than the root and its ancestors, which have no tree row.
pub(crate) fn shown_paths<'a>(
    line: &'a FeedLine,
    root: &'a Path,
) -> impl Iterator<Item = &'a PathBuf> {
    line.paths
        .iter()
        .filter(move |path| !root.starts_with(path))
}

/// The command a shell or git call ran, else its first shown path relative to the root, else
/// its tool; a read, write or search the other way round.
fn target(line: &FeedLine, root: &Path) -> String {
    let path = shown_paths(line, root)
        .next()
        .map(|path| printable(path.strip_prefix(root).unwrap_or(path).as_os_str()));
    let command = command_summary(line);
    let text = if names_command(line) {
        command.or(path)
    } else {
        path.or(command)
    };

    text.unwrap_or_else(|| printable(OsStr::new(&line.tool)))
}

/// The commands' first lines joined with `&&`, only the `git` and `gh` ones for a git call
/// that ran any.
fn command_summary(line: &FeedLine) -> Option<String> {
    let first_lines: Vec<&str> = line
        .commands
        .iter()
        .map(|command| command.lines().next().unwrap_or_default())
        .collect();
    let git_lines: Vec<&str> = first_lines
        .iter()
        .copied()
        .filter(|command| matches!(command.split_whitespace().next(), Some("git" | "gh")))
        .collect();
    let summarized = if is_git(line) && !git_lines.is_empty() {
        git_lines
    } else {
        first_lines
    };

    (!summarized.is_empty()).then(|| printable(OsStr::new(&summarized.join(" && "))))
}

/// The verb's style: muted until the call ends well or badly, error when denied or failed.
fn verb_style(outcome: &Outcome) -> Style {
    match outcome {
        Outcome::Succeeded => Style::new(),
        Outcome::InProgress | Outcome::Unknown => theme::MUTED,
        Outcome::Denied { .. } | Outcome::Failed { .. } => theme::ERROR,
    }
}

/// The kind glyph's style: working while the call runs, error when denied or failed, else
/// the colour of its line's badge, which a call cut off by a Gap keeps.
fn glyph_style(line: &FeedLine) -> Style {
    match line.outcome {
        Outcome::InProgress => Style::new().fg(theme::WORKING),
        Outcome::Denied { .. } | Outcome::Failed { .. } => theme::ERROR,
        Outcome::Succeeded | Outcome::Unknown => line.badge.map_or(Style::new(), |badge| {
            Style::new().fg(theme::badge_color(badge))
        }),
    }
}

/// A denied call's reason or a failed call's error, first line only.
fn reason(outcome: &Outcome) -> Option<String> {
    let text = match outcome {
        Outcome::Denied { reason } => reason.as_deref()?,
        Outcome::Failed { error } => error.as_deref()?,
        _ => return None,
    };
    Some(printable(OsStr::new(
        text.lines().next().unwrap_or_default(),
    )))
}

/// The label of a subagent's line: its type, else `subagent`; `None` on the root agent's own.
fn subagent_label(line: &FeedLine) -> Option<String> {
    line.subagent.as_ref()?;

    Some(line.agent_type.as_deref().map_or_else(
        || "subagent".to_owned(),
        |agent_type| printable(OsStr::new(agent_type)),
    ))
}

/// One feed line `width` columns wide: age, kind glyph, verb, target and reason, then the
/// subagent tag right-aligned, dropped first when the line is narrow.
fn feed_line(line: &FeedLine, context: LineContext, width: usize) -> Line<'static> {
    let LineContext { root, glyphs, .. } = context;
    let style = verb_style(&line.outcome);
    let mut spans = vec![
        Span::styled(format!("{:>3} ", age_text(line, context)), theme::MUTED),
        Span::styled(glyphs.kind(line.kind), glyph_style(line)),
        Span::raw(" "),
        Span::styled(format!("{:<VERB_WIDTH$}", verb(line)), style),
    ];

    let shown_count = shown_paths(line, root).count();
    let more_paths =
        (!names_command(line) && shown_count > 1).then(|| format!(" +{}", shown_count - 1));
    let reason = reason(&line.outcome).map(|reason| format!(": {reason}"));
    let tag = subagent_label(line);
    let target = target(line, root);
    let prefix: usize = spans.iter().map(Span::width).sum();
    let suffix = more_paths.as_deref().map_or(0, str::len)
        + reason.as_deref().map_or(0, |r| Span::raw(r).width());
    let tag_room = tag.as_deref().map_or(0, |tag| Span::raw(tag).width() + 2);
    let tag = tag.filter(|_| width >= prefix + suffix + tag_room + MIN_TARGET);
    // The target keeps its floor; a reason too long for the rest is cut on the right.
    let target_floor = MIN_TARGET.min(Span::raw(target.as_str()).width());
    let target_width = width
        .saturating_sub(prefix + suffix)
        .saturating_sub(if tag.is_some() { tag_room } else { 0 })
        .max(target_floor);

    spans.push(Span::raw(fit(&target, target_width, glyphs.ellipsis)));
    if let Some(more_paths) = more_paths {
        spans.push(Span::styled(more_paths, theme::MUTED));
    }
    if let Some(reason) = reason {
        spans.push(Span::styled(reason, style));
    }
    if let Some(tag) = tag {
        let used: usize = spans.iter().map(Span::width).sum();
        let pad = width.saturating_sub(used + Span::raw(tag.as_str()).width());
        spans.push(Span::raw(" ".repeat(pad)));
        spans.push(Span::styled(tag, theme::MUTED));
    }

    Line::from(spans)
}

/// One subagent's calls in the feed: its label, how many, and whether it looks active.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SubagentCalls {
    label: String,
    calls: usize,
    active: bool,
}

/// How long after its newest call a subagent still counts as active.
const ACTIVE_FOR: Duration = Duration::from_secs(60);

/// The feed's subagents in the order they first called, each with its call count; active
/// while it has a call in progress or called within the last minute.
// ponytail: counts only calls still in the feed (500); per-family counters in core::Family
// if exact totals matter.
// ponytail: "active" is a 60 s heuristic, as no child-session lifecycle event reaches the
// store, and like every age it refreshes only when something redraws, since no timer ticks
// while idle; use a lifecycle event once the adapter reports one.
fn subagents(feed: &VecDeque<FeedLine>, now: SystemTime) -> Vec<SubagentCalls> {
    let mut by_subagent: Vec<(&str, SubagentCalls)> = Vec::new();
    for line in feed {
        let (Some(id), Some(label)) = (line.subagent.as_deref(), subagent_label(line)) else {
            continue;
        };
        let active = line.outcome == Outcome::InProgress
            || now
                .duration_since(UNIX_EPOCH + Duration::from_millis(line.at))
                .is_ok_and(|age| age < ACTIVE_FOR);
        match by_subagent.iter_mut().find(|(seen, _)| *seen == id) {
            Some((_, entry)) => {
                entry.calls += 1;
                entry.active |= active;
            }
            None => by_subagent.push((
                id,
                SubagentCalls {
                    label,
                    calls: 1,
                    active,
                },
            )),
        }
    }

    by_subagent.into_iter().map(|(_, entry)| entry).collect()
}

/// The newest git or gh call as the branch row's last segment, such as ` · committed 16m ago`:
/// a separator, its verb in its outcome's style, and a muted age, or the pending glyph while it
/// runs. The verb is `ran` unless the call was denied, failed, committed or pushed. `None`
/// before the agent's first such call.
pub(super) fn last_git_call(
    feed: &VecDeque<FeedLine>,
    glyphs: &Glyphs,
    now: SystemTime,
) -> Option<Line<'static>> {
    let line = feed.iter().rev().find(|line| is_git(line))?;

    let age = if line.outcome == Outcome::InProgress {
        format!(" {}", glyphs.pending)
    } else {
        match format_age(UNIX_EPOCH + Duration::from_millis(line.at), now).as_str() {
            "now" => " now".to_owned(),
            age => format!(" {age} ago"),
        }
    };

    Some(Line::from(vec![
        Span::styled(format!(" {} ", glyphs.separator), theme::MUTED),
        Span::styled(
            outcome_or_git_verb(line).unwrap_or("ran"),
            verb_style(&line.outcome),
        ),
        Span::styled(age, theme::MUTED),
    ]))
}

/// The fewest target columns a line keeps before it drops its subagent tag.
const MIN_TARGET: usize = 16;

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use agent_filetree::theme::{self, GlyphSet};
    use agent_filetree_core::{Activity, Badge, GitAction, Kind, Phase, Store, WriteKind};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::style::{Color, Modifier, Style};

    use super::{
        FeedCursor, FeedView, LineContext, SubagentCalls, last_git_call, subagents, target, verb,
    };
    use crate::test_fs::{self, ROOT};

    const AT: u64 = 1_699_999_000_000;

    /// A guard's denial, as long as the guards plugin's real ones.
    const GUARD_REASON: &str =
        "agent-filetree: /work/src/secret/key.pem is guarded; ask the user before changing it";

    fn call(id: &str, kind: Kind, phase: Phase) -> Activity {
        Activity {
            at: AT,
            ..test_fs::activity(id, kind, phase)
        }
    }

    fn at(path: &str) -> Vec<PathBuf> {
        vec![Path::new(ROOT).join(path)]
    }

    fn folded(calls: &[Activity]) -> Store {
        let mut store = Store::default();
        for activity in calls {
            store.apply(activity);
        }
        store
    }

    fn context() -> LineContext<'static> {
        LineContext {
            root: Path::new(ROOT),
            glyphs: GlyphSet::Text.glyphs(),
            now: test_fs::now(),
        }
    }

    fn draw(
        store: &Store,
        cursor: Option<FeedCursor>,
        width: u16,
        height: u16,
    ) -> Terminal<TestBackend> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| {
                frame.render_widget(
                    FeedView {
                        family: store.family("ses_a"),
                        context: context(),
                        cursor,
                    },
                    frame.area(),
                );
            })
            .unwrap();
        terminal
    }

    fn render(calls: &[Activity], width: u16, height: u16) -> Terminal<TestBackend> {
        draw(&folded(calls), None, width, height)
    }

    fn every_verb() -> Vec<Activity> {
        let ok = Phase::Succeeded;
        let mut calls = Vec::new();

        let mut read = call("1", Kind::Read, ok);
        read.paths = at("README.md");
        calls.push(read);

        let mut edited = call("2", Kind::Write, ok);
        edited.write_kind = Some(WriteKind::Modified);
        edited.paths = at("src/app.rs");
        calls.push(edited);

        let mut created = call("3", Kind::Write, ok);
        created.write_kind = Some(WriteKind::Created);
        created.paths = at("src/new.rs");
        calls.push(created);

        let mut deleted = call("4", Kind::Write, ok);
        deleted.write_kind = Some(WriteKind::Deleted);
        deleted.paths = at("src/old.rs");
        calls.push(deleted);

        let mut searched = call("5", Kind::Search, ok);
        searched.paths = at("crates");
        calls.push(searched);

        let mut ran = call("6", Kind::Shell, ok);
        ran.commands = vec!["cargo test -p core".into()];
        calls.push(ran);

        let mut committed = call("7", Kind::Git, ok);
        committed.git_action = Some(GitAction::Commit);
        committed.commands = vec!["git commit -m wip".into()];
        committed.paths = [at("src/app.rs"), at("src/new.rs")].concat();
        calls.push(committed);

        let mut pushed = call("8", Kind::Git, ok);
        pushed.git_action = Some(GitAction::Push);
        pushed.commands = vec!["git push".into()];
        calls.push(pushed);

        calls.push(denied());

        let mut failed = call("10", Kind::Shell, Phase::Failed);
        failed.commands = vec!["cargo build".into()];
        failed.error = Some("exit status 101\nmore".into());
        calls.push(failed);

        for (n, activity) in calls.iter_mut().enumerate() {
            activity.at = AT + 60_000 * u64::try_from(n).unwrap();
        }
        calls
    }

    fn denied() -> Activity {
        let mut denied = call("9", Kind::Write, Phase::Denied);
        denied.paths = at(".env");
        denied.reason = Some("guarded path".into());
        denied.at = AT + 540_000;
        denied
    }

    /// `rm foo`: a shell call's start, then the write it turned out to make.
    fn shell_deletion() -> [Activity; 2] {
        let mut ran = call("1", Kind::Shell, Phase::Started);
        ran.commands = vec!["rm foo".into()];

        let mut effect = call("1", Kind::Write, Phase::Succeeded);
        effect.write_kind = Some(WriteKind::Deleted);
        effect.paths = at("foo");

        [ran, effect]
    }

    #[test]
    fn draws_every_verb() {
        let terminal = render(&every_verb(), 64, 11);

        insta::assert_snapshot!(format!("{:?}", terminal.backend().buffer()));
    }

    #[test]
    fn a_running_lines_glyph_is_working_and_its_age_is_pending() {
        let mut edit = call("1", Kind::Write, Phase::Started);
        edit.write_kind = Some(WriteKind::Modified);
        edit.paths = at("src/app.rs");
        let search = call("2", Kind::Search, Phase::Started);

        for running in [edit, search] {
            let terminal = render(&[running], 64, 2);

            let buffer = terminal.backend().buffer();
            assert_eq!(buffer[(2, 1)].symbol(), GlyphSet::Text.glyphs().pending);
            assert_eq!(buffer[(4, 1)].fg, theme::WORKING);
        }
    }

    #[test]
    fn a_cut_off_calls_glyph_takes_the_badge_its_line_kept() {
        let mut edit = call("1", Kind::Write, Phase::Started);
        edit.paths = at("src/app.rs");
        let mut after_gap = folded(&[edit.clone()]);
        after_gap.events_lost(edit.agent);
        let mut after_turn_end = folded(&[edit]);
        after_turn_end.turn_ended("ses_a", AT);

        let glyph_color = |store| draw(store, None, 64, 2).backend().buffer()[(4, 1)].fg;

        assert_eq!(glyph_color(&after_gap), theme::badge_color(Badge::Edited));
        assert_eq!(glyph_color(&after_turn_end), Color::Reset);
    }

    #[test]
    fn a_shell_writes_glyph_takes_its_badges_colour() {
        let terminal = render(&shell_deletion(), 64, 2);

        let glyph = &terminal.backend().buffer()[(4, 1)];
        assert_eq!(glyph.symbol(), GlyphSet::Text.glyphs().kind(Kind::Shell));
        assert_eq!(glyph.fg, theme::badge_color(Badge::Deleted));
    }

    #[test]
    fn a_shell_write_names_its_write() {
        let store = folded(&shell_deletion());
        let line = &store.family("ses_a").unwrap().feed[0];

        assert_eq!(verb(line), "deleted");
        assert_eq!(target(line, Path::new(ROOT)), "rm foo");
    }

    #[test]
    fn draws_a_denied_line_with_its_reason() {
        let terminal = render(&[denied()], 64, 2);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn a_long_reason_leaves_the_target_room_and_keeps_its_start() {
        let mut denied = call("1", Kind::Write, Phase::Denied);
        denied.paths = at("src/secret/key.pem");
        denied.reason = Some(GUARD_REASON.into());

        let terminal = render(&[denied], 48, 2);

        let text = terminal.backend().to_string();
        let line = text.lines().nth(1).unwrap();
        assert!(line.contains("key.pem: agent-filetree"), "{line}");
    }

    #[test]
    fn draws_a_subagent_line() {
        let mut read = call("1", Kind::Read, Phase::Succeeded);
        read.session_id = "ses_child".into();
        read.agent_type = Some("explore".into());
        read.paths = at("src/lib.rs");

        let terminal = render(&[read], 64, 2);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn draws_the_active_feed_with_its_cursor() {
        let calls: Vec<Activity> = (0..5u64)
            .map(|n| {
                let mut read = call(&n.to_string(), Kind::Read, Phase::Succeeded);
                read.paths = at(&format!("src/file{n}.rs"));
                read.at = AT + 60_000 * n;
                read
            })
            .collect();
        let cursor = FeedCursor {
            offset: 1,
            cursor: 2,
        };

        let terminal = draw(&folded(&calls), Some(cursor), 64, 4);

        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[(0, 0)].fg, theme::ACTIVE_BORDER.fg.unwrap());
        let reversed = |y| buffer[(10, y)].modifier.contains(Modifier::REVERSED);
        assert_eq!(
            [reversed(1), reversed(2), reversed(3)],
            [false, true, false]
        );
        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn draws_the_empty_state() {
        let terminal = render(&[], 64, 3);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn draws_older_activity_not_loaded() {
        let mut read = call("1", Kind::Read, Phase::Started);
        read.paths = at("README.md");
        let mut store = folded(&[read]);
        store.mark_truncated("ses_a");

        let terminal = draw(&store, None, 64, 2);

        insta::assert_snapshot!(terminal.backend());
    }

    /// `n` successful reads by the subagent `session`, typed `agent_type`, the last at `last`.
    fn reads_by(session: &str, agent_type: Option<&str>, n: u64, last: u64) -> Vec<Activity> {
        (0..n)
            .map(|i| {
                let mut read = call(&format!("{session}{i}"), Kind::Read, Phase::Succeeded);
                read.session_id = session.into();
                read.agent_type = agent_type.map(Into::into);
                read.paths = at("src/lib.rs");
                read.at = last - (n - 1 - i) * 1_000;
                read
            })
            .collect()
    }

    /// Milliseconds since the epoch `secs` before the tests' `now`.
    fn ago(secs: u64) -> u64 {
        1_700_000_000_000 - secs * 1_000
    }

    #[test]
    fn counts_each_subagents_calls() {
        let mut calls = reads_by("ses_explore", Some("explore"), 3, ago(10));
        calls.extend(reads_by("ses_general", None, 2, ago(120)));
        let mut own = call("own", Kind::Read, Phase::Succeeded);
        own.paths = at("README.md");
        calls.push(own);
        let store = folded(&calls);

        let counted = subagents(&store.family("ses_a").unwrap().feed, test_fs::now());

        assert_eq!(
            counted,
            [
                SubagentCalls {
                    label: "explore".into(),
                    calls: 3,
                    active: true,
                },
                SubagentCalls {
                    label: "subagent".into(),
                    calls: 2,
                    active: false,
                },
            ]
        );
    }

    #[test]
    fn a_subagent_with_a_call_in_progress_is_active() {
        let mut calls = reads_by("ses_child", None, 1, ago(600));
        let mut running = call("run", Kind::Shell, Phase::Started);
        running.session_id = "ses_child".into();
        running.at = ago(600);
        calls.push(running);
        let store = folded(&calls);

        let counted = subagents(&store.family("ses_a").unwrap().feed, test_fs::now());

        assert!(counted[0].active);
    }

    #[test]
    fn draws_the_subagent_count() {
        let mut calls = reads_by("ses_explore", Some("explore"), 14, ago(5));
        calls.extend(reads_by("ses_general", Some("general"), 3, ago(300)));

        let terminal = render(&calls, 64, 3);

        insta::assert_snapshot!(terminal.backend());
    }

    /// A read of `path` by the `OpenCode` session `session`, `secs` before the tests' `now`.
    fn opencode_read(session: &str, path: &str, secs: u64) -> Activity {
        Activity {
            session_id: session.into(),
            paths: at(path),
            at: ago(secs),
            ..call(path, Kind::Read, Phase::Succeeded)
        }
    }

    /// The feed's lines as drawn in Text glyphs, without the title rule.
    fn drawn(
        calls: &[Activity],
        cursor: Option<FeedCursor>,
        (width, height): (u16, u16),
    ) -> Vec<String> {
        let terminal = draw(&folded(calls), cursor, width, height);
        let buffer = terminal.backend().buffer();
        (1..height)
            .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect())
            .collect()
    }

    #[test]
    fn ages_count_from_each_calls_start_and_run_in_order() {
        let mut started = call("long", Kind::Shell, Phase::Started);
        started.at = ago(960);
        let mut ended = call("long", Kind::Shell, Phase::Succeeded);
        ended.at = ago(120);

        let rows = drawn(
            &[started, opencode_read("ses_a", "a.rs", 600), ended],
            None,
            (64, 3),
        );

        assert!(rows[0].starts_with("16m "), "{}", rows[0]);
        assert!(rows[1].starts_with("10m "), "{}", rows[1]);
    }

    #[test]
    fn every_age_takes_three_cells() {
        const DAY: u64 = 24 * 60 * 60;

        for (secs, age) in [
            (0, "now"),
            (299 * DAY, "9mo"),
            (300 * DAY, " 1y"),
            (330 * DAY, " 1y"),
            (364 * DAY, " 1y"),
            (365 * DAY, " 1y"),
        ] {
            let rows = drawn(&[opencode_read("ses_a", "a.rs", secs)], None, (64, 2));

            assert_eq!(rows[0].get(..6), Some(format!("{age} < ").as_str()));
        }
    }

    #[test]
    fn a_git_calls_age_on_the_branch_row_counts_from_its_end() {
        let mut started = push("1", Phase::Started);
        started.at = ago(960);
        let mut ended = push("1", Phase::Succeeded);
        ended.at = ago(120);

        assert_eq!(
            last_git_call_text(&[started, ended]).as_deref(),
            Some(" - pushed 2m ago")
        );
    }

    fn git(id: &str, phase: Phase, commands: &[&str]) -> Activity {
        let mut git = call(id, Kind::Git, phase);
        git.commands = commands.iter().map(|&c| c.into()).collect();
        git
    }

    fn push(id: &str, phase: Phase) -> Activity {
        Activity {
            git_action: Some(GitAction::Push),
            ..git(id, phase, &["git push"])
        }
    }

    fn last_git_call_text(calls: &[Activity]) -> Option<String> {
        let store = folded(calls);
        let feed = &store.family("ses_a").unwrap().feed;
        last_git_call(feed, GlyphSet::Text.glyphs(), test_fs::now()).map(|line| line.to_string())
    }

    #[test]
    fn the_last_git_call_is_the_newest_git_or_gh_one() {
        let mut ran = call("3", Kind::Shell, Phase::Succeeded);
        ran.commands = vec!["cargo test".into()];
        let calls = [
            git("1", Phase::Succeeded, &["git status"]),
            push("2", Phase::Failed),
            ran,
        ];

        assert_eq!(
            last_git_call_text(&calls).as_deref(),
            Some(" - failed 16m ago")
        );
    }

    #[test]
    fn a_git_call_takes_its_outcomes_style_and_age() {
        let table = [
            (
                git("1", Phase::Started, &["git push"]),
                " - ran .",
                theme::MUTED,
            ),
            (
                push("1", Phase::Succeeded),
                " - pushed 16m ago",
                Style::new(),
            ),
            (push("1", Phase::Failed), " - failed 16m ago", theme::ERROR),
            (push("1", Phase::Denied), " - denied 16m ago", theme::ERROR),
        ];

        for (activity, text, verb_style) in table {
            let store = folded(&[activity]);
            let feed = &store.family("ses_a").unwrap().feed;

            let line = last_git_call(feed, GlyphSet::Text.glyphs(), test_fs::now()).unwrap();

            assert_eq!(line.to_string(), text);
            assert_eq!(line.spans[1].style, verb_style, "{text}");
        }
    }

    #[test]
    fn a_git_call_with_no_end_by_its_turns_end_is_muted_with_its_age() {
        let mut store = folded(&[git("1", Phase::Started, &["git push"])]);
        store.turn_ended("ses_a", AT + 1_000);
        let feed = &store.family("ses_a").unwrap().feed;

        let line = last_git_call(feed, GlyphSet::Text.glyphs(), test_fs::now()).unwrap();

        assert_eq!(line.to_string(), " - ran 16m ago");
        assert_eq!(line.spans[1].style, theme::MUTED);
    }

    #[test]
    fn a_git_call_that_also_wrote_a_file_reads_ran() {
        let started = git("1", Phase::Started, &["rm old.rs", "git add -A"]);
        let mut effect = call("1", Kind::Write, Phase::Succeeded);
        effect.write_kind = Some(WriteKind::Deleted);
        effect.paths = at("old.rs");

        assert_eq!(
            last_git_call_text(&[started, effect]).as_deref(),
            Some(" - ran 16m ago")
        );
    }

    #[test]
    fn a_git_call_under_a_minute_old_reads_now() {
        let mut push = push("1", Phase::Succeeded);
        push.at = test_fs::NOW_MS - 1_000;

        assert_eq!(
            last_git_call_text(&[push]).as_deref(),
            Some(" - pushed now")
        );
    }

    #[test]
    fn a_git_calls_target_keeps_only_its_git_and_gh_sub_commands() {
        let store = folded(&[git(
            "1",
            Phase::Succeeded,
            &["cd crates", "git add -A", "gh pr view"],
        )]);
        let line = &store.family("ses_a").unwrap().feed[0];

        assert_eq!(target(line, Path::new(ROOT)), "git add -A && gh pr view");
    }

    #[test]
    fn there_is_no_last_git_call_before_a_git_command() {
        let mut ran = call("1", Kind::Shell, Phase::Succeeded);
        ran.commands = vec!["cargo test".into()];

        assert_eq!(last_git_call_text(&[ran]), None);
    }

    #[test]
    fn a_search_names_its_folder_but_never_the_root() {
        let mut scoped = call("1", Kind::Search, Phase::Started);
        scoped.paths = at("crates");
        let mut whole = call("2", Kind::Search, Phase::Started);
        whole.paths = vec![PathBuf::from(ROOT)];
        let mut found = call("2", Kind::Search, Phase::Succeeded);
        found.paths = [at("README.md"), at("src/lib.rs")].concat();

        let running = folded(&[scoped, whole.clone()]);
        let feed = &running.family("ses_a").unwrap().feed;
        assert_eq!(target(&feed[0], Path::new(ROOT)), "crates");
        assert_eq!(target(&feed[1], Path::new(ROOT)), "tool");

        let text = render(&[whole, found], 64, 2).backend().to_string();
        let line = text.lines().nth(1).unwrap();
        assert!(line.contains("README.md +1"), "{line}");
    }

    #[test]
    fn a_scoped_search_names_its_folder_and_counts_what_it_found() {
        let mut started = call("1", Kind::Search, Phase::Started);
        started.paths = at("crates");
        let mut found = call("1", Kind::Search, Phase::Succeeded);
        found.paths = [at("crates/a.rs"), at("crates/b.rs")].concat();

        let text = render(&[started, found], 64, 2).backend().to_string();
        let line = text.lines().nth(1).unwrap();
        assert!(line.contains("crates +2"), "{line}");
    }

    #[test]
    fn a_search_above_the_root_names_what_it_found() {
        let mut searched = call("1", Kind::Search, Phase::Succeeded);
        searched.paths = vec![PathBuf::from(ROOT), Path::new(ROOT).join("crates/a.rs")];

        let store = folded(&[searched]);
        let line = &store.family("ses_a").unwrap().feed[0];

        assert_eq!(target(line, &Path::new(ROOT).join("crates")), "a.rs");
    }

    #[test]
    fn renders_a_hostile_command_inert() {
        let mut ran = call("1", Kind::Shell, Phase::Denied);
        ran.commands = vec!["echo \x1b]0;pwned\x07\x1b[2J".into()];
        ran.reason = Some("no \x1b]0;pwned\x07\x1b[2Jway".into());
        let mut read = call("2", Kind::Read, Phase::Succeeded);
        read.paths = at("evil\x1b]0;pwned\x07\x1b[2J.rs");

        let terminal = render(&[ran, read], 64, 3);

        let text = terminal.backend().to_string();
        assert!(!text.contains('\x1b') && !text.contains('\x07'), "{text}");
        insta::assert_snapshot!(terminal.backend());
    }
}
