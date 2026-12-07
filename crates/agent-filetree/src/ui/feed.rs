//! The activity feed: a title rule, then one line per agent call, newest at the bottom.

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agent_filetree::theme::{self, Glyphs};
use agent_filetree_core::{FeedLine, GitAction, Kind, Outcome, WriteKind};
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

/// The title rule, then the newest `lines` that fit, or a muted empty state.
#[derive(Debug)]
pub(super) struct FeedView<'a> {
    pub lines: &'a VecDeque<FeedLine>,
    pub root: &'a Path,
    pub glyphs: &'static Glyphs,
    pub now: SystemTime,
    /// The family's Backfill left older calls out.
    pub truncated: bool,
    /// Some while the feed holds the keys; it then scrolls by its own offset rather than
    /// tailing.
    pub focus: Option<Focus>,
}

/// The focused feed's first shown line and cursor, as indices into `lines`.
#[derive(Debug, Clone, Copy)]
pub(super) struct Focus {
    pub offset: usize,
    pub cursor: usize,
}

impl Widget for FeedView<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.height == 0 {
            return;
        }
        let width = usize::from(area.width);
        let rule_style = if self.focus.is_some() {
            theme::ACTIVE_BORDER
        } else {
            theme::MUTED
        };
        let subagents = subagents(self.lines, self.now);
        title_rule(self.glyphs, self.truncated, &subagents, rule_style, width)
            .render(Rect { height: 1, ..area }, buf);

        let body = Rect {
            y: area.y + 1,
            height: area.height - 1,
            ..area
        };
        if self.lines.is_empty() {
            return Line::styled("No activity yet", theme::MUTED).render(body, buf);
        }
        let first = match self.focus {
            Some(focus) => focus.offset,
            None => self.lines.len().saturating_sub(usize::from(body.height)),
        };
        let rows = self.lines.iter().enumerate().skip(first);
        for (y, (index, line)) in (body.y..body.bottom()).zip(rows) {
            let row = Rect {
                y,
                height: 1,
                ..body
            };
            feed_line(line, self.root, self.glyphs, self.now, width).render(row, buf);
            if self.focus.is_some_and(|focus| focus.cursor == index) {
                buf.set_style(row, theme::CURSOR_ROW);
            }
        }
    }
}

/// `── Activity ───` drawn in `rule_style`, with a note on its right when older activity was
/// left out, then the subagents' calls, dropped from the right when they do not fit.
fn title_rule(
    glyphs: &Glyphs,
    truncated: bool,
    subagents: &[SubagentCalls],
    rule_style: Style,
    width: usize,
) -> Line<'static> {
    let rule = glyphs.border.horizontal_top;
    let title = " Activity ";
    let note = if truncated {
        " older activity not loaded "
    } else {
        ""
    };
    let mut summary = summary_spans(subagents);
    let fixed = 2 + title.len() + note.len() + 2;
    while !summary.is_empty() && fixed + summary.iter().map(Span::width).sum::<usize>() + 1 > width
    {
        summary.pop();
    }
    if !summary.is_empty() {
        summary.push(Span::raw(" "));
    }
    let used = fixed + summary.iter().map(Span::width).sum::<usize>();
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
pub(super) fn verb(line: &FeedLine) -> &'static str {
    match &line.outcome {
        Outcome::Denied { .. } => return "denied",
        Outcome::Failed { .. } => return "failed",
        _ => {}
    }
    if line.git_actions.contains(&GitAction::Push) {
        return "pushed";
    }
    if line.git_actions.contains(&GitAction::Commit) {
        return "committed";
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

/// Whether the line names its command rather than its path.
fn names_command(line: &FeedLine) -> bool {
    matches!(line.kind, Kind::Shell | Kind::Git | Kind::Other) || !line.git_actions.is_empty()
}

/// The command a shell or git call ran, else the root-relative path it touched, else its tool;
/// a read, write or search the other way round.
pub(super) fn target(line: &FeedLine, root: &Path) -> String {
    let path = line
        .paths
        .first()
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
    let firsts: Vec<&str> = line
        .commands
        .iter()
        .map(|command| command.lines().next().unwrap_or_default())
        .collect();
    let gitty = line.kind == Kind::Git || !line.git_actions.is_empty();
    let git: Vec<&str> = firsts
        .iter()
        .copied()
        .filter(|command| matches!(command.split_whitespace().next(), Some("git" | "gh")))
        .collect();
    let chosen = if gitty && !git.is_empty() {
        git
    } else {
        firsts
    };

    (!chosen.is_empty()).then(|| printable(OsStr::new(&chosen.join(" && "))))
}

/// The verb's style: muted until the call ends well or badly, warning when denied, error when
/// failed.
fn verb_style(outcome: &Outcome) -> Style {
    match outcome {
        Outcome::Succeeded => Style::new(),
        Outcome::InProgress | Outcome::Unknown => theme::MUTED,
        Outcome::Denied { .. } => theme::WARNING,
        Outcome::Failed { .. } => theme::ERROR,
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

/// The subagent that made the call: its type, else `subagent`.
fn subagent_tag(line: &FeedLine) -> Option<String> {
    match (&line.agent_type, &line.subagent) {
        (Some(agent_type), _) => Some(printable(OsStr::new(agent_type))),
        (None, Some(_)) => Some("subagent".to_owned()),
        (None, None) => None,
    }
}

/// One feed line `width` columns wide: age, kind glyph, verb, target and reason, then the
/// subagent tag right-aligned, dropped first when the line is narrow.
pub(super) fn feed_line(
    line: &FeedLine,
    root: &Path,
    glyphs: &Glyphs,
    now: SystemTime,
    width: usize,
) -> Line<'static> {
    let age = if line.outcome == Outcome::InProgress {
        glyphs.pending.to_owned()
    } else {
        format_age(UNIX_EPOCH + Duration::from_millis(line.at), now)
    };
    let style = verb_style(&line.outcome);
    let mut spans = vec![
        Span::styled(format!("{age:>3} "), theme::MUTED),
        Span::styled(
            glyphs.kind(line.kind),
            Style::new().fg(theme::activity_color(line.kind)),
        ),
        Span::raw(" "),
        Span::styled(format!("{:<VERB_WIDTH$}", verb(line)), style),
    ];

    let more = (!names_command(line) && line.paths.len() > 1)
        .then(|| format!(" +{}", line.paths.len() - 1));
    let reason = reason(&line.outcome).map(|reason| format!(": {reason}"));
    let tag = subagent_tag(line);
    let prefix: usize = spans.iter().map(Span::width).sum();
    let suffix =
        more.as_deref().map_or(0, str::len) + reason.as_deref().map_or(0, |r| Span::raw(r).width());
    let tag_room = tag.as_deref().map_or(0, |tag| Span::raw(tag).width() + 2);
    let tag = tag.filter(|_| width >= prefix + suffix + tag_room + MIN_TARGET);
    let target_width = width
        .saturating_sub(prefix + suffix)
        .saturating_sub(if tag.is_some() { tag_room } else { 0 });

    spans.push(Span::raw(fit(
        &target(line, root),
        target_width,
        glyphs.ellipsis,
    )));
    if let Some(more) = more {
        spans.push(Span::styled(more, theme::MUTED));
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
pub(super) struct SubagentCalls {
    pub label: String,
    pub calls: usize,
    pub active: bool,
}

/// How long after its newest call a subagent still counts as active.
const ACTIVE_FOR: Duration = Duration::from_secs(60);

/// The feed's subagents in the order they first called, each with its call count; active
/// while it has a call in progress or called within the last minute.
// ponytail: counts only calls still in the feed (500); per-family counters in core::Family
// if exact totals matter.
// ponytail: "active" is a 60 s heuristic, as no child-session lifecycle event reaches the
// store; use one once the adapter reports it.
pub(super) fn subagents(feed: &VecDeque<FeedLine>, now: SystemTime) -> Vec<SubagentCalls> {
    let mut found: Vec<(&str, SubagentCalls)> = Vec::new();
    for line in feed {
        let Some(id) = line.subagent.as_deref() else {
            continue;
        };
        let active = line.outcome == Outcome::InProgress
            || now
                .duration_since(UNIX_EPOCH + Duration::from_millis(line.at))
                .is_ok_and(|age| age < ACTIVE_FOR);
        match found.iter_mut().find(|(seen, _)| *seen == id) {
            Some((_, entry)) => {
                entry.calls += 1;
                entry.active |= active;
            }
            None => found.push((
                id,
                SubagentCalls {
                    label: printable(OsStr::new(line.agent_type.as_deref().unwrap_or(id))),
                    calls: 1,
                    active,
                },
            )),
        }
    }

    found.into_iter().map(|(_, entry)| entry).collect()
}

/// The newest git or gh call drawn as a feed line `width` columns wide, before the agent's
/// first one `None`.
pub(super) fn git_status(
    feed: &VecDeque<FeedLine>,
    root: &Path,
    glyphs: &Glyphs,
    now: SystemTime,
    width: usize,
) -> Option<Line<'static>> {
    let line = feed
        .iter()
        .rev()
        .find(|line| line.kind == Kind::Git || !line.git_actions.is_empty())?;

    Some(feed_line(line, root, glyphs, now, width))
}

/// The fewest target columns a line keeps before it drops its subagent tag.
const MIN_TARGET: usize = 16;

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use agent_filetree::theme::{self, GlyphSet};
    use agent_filetree_core::{Activity, Agent, GitAction, Kind, Phase, Store, WriteKind};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::style::Modifier;

    use super::{FeedView, Focus, SubagentCalls, git_status, subagents, target, verb};
    use crate::test_fs::{self, ROOT};

    const AT: u64 = 1_699_999_000_000;

    fn call(id: &str, kind: Kind, phase: Phase) -> Activity {
        Activity {
            agent: Agent::Opencode,
            session_id: "ses_a".into(),
            root_session_id: "ses_a".into(),
            parent_session_id: None,
            agent_id: None,
            agent_type: None,
            call_id: id.into(),
            tool: "tool".into(),
            kind,
            write_kind: None,
            git_action: None,
            commit: None,
            paths: Vec::new(),
            location: PathBuf::from(ROOT),
            commands: Vec::new(),
            phase,
            reason: None,
            error: None,
            truncated: None,
            at: AT,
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

    fn render(
        calls: &[Activity],
        truncated: bool,
        width: u16,
        height: u16,
    ) -> Terminal<TestBackend> {
        let store = folded(calls);
        let empty = std::collections::VecDeque::new();
        let lines = store.family("ses_a").map_or(&empty, |family| &family.feed);
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| {
                frame.render_widget(
                    FeedView {
                        lines,
                        root: Path::new(ROOT),
                        glyphs: GlyphSet::Text.glyphs(),
                        now: test_fs::now(),
                        truncated,
                        focus: None,
                    },
                    frame.area(),
                );
            })
            .unwrap();
        terminal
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

    #[test]
    fn draws_every_verb() {
        let terminal = render(&every_verb(), false, 64, 11);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn a_shell_write_names_its_write() {
        let mut ran = call("1", Kind::Shell, Phase::Started);
        ran.commands = vec!["rm foo".into()];
        let mut effect = call("1", Kind::Write, Phase::Succeeded);
        effect.write_kind = Some(WriteKind::Deleted);
        effect.paths = at("foo");
        let store = folded(&[ran, effect]);
        let line = &store.family("ses_a").unwrap().feed[0];

        assert_eq!(verb(line), "deleted");
        assert_eq!(target(line, Path::new(ROOT)), "rm foo");
    }

    #[test]
    fn draws_a_denied_line_with_its_reason() {
        let terminal = render(&[denied()], false, 64, 2);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn draws_a_subagent_line() {
        let mut read = call("1", Kind::Read, Phase::Succeeded);
        read.session_id = "ses_child".into();
        read.agent_type = Some("explore".into());
        read.paths = at("src/lib.rs");

        let terminal = render(&[read], false, 64, 2);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn draws_the_focused_feed_with_its_cursor() {
        let calls: Vec<Activity> = (0..5u64)
            .map(|n| {
                let mut read = call(&n.to_string(), Kind::Read, Phase::Succeeded);
                read.paths = at(&format!("src/file{n}.rs"));
                read.at = AT + 60_000 * n;
                read
            })
            .collect();
        let store = folded(&calls);
        let mut terminal = Terminal::new(TestBackend::new(64, 4)).unwrap();

        terminal
            .draw(|frame| {
                frame.render_widget(
                    FeedView {
                        lines: &store.family("ses_a").unwrap().feed,
                        root: Path::new(ROOT),
                        glyphs: GlyphSet::Text.glyphs(),
                        now: test_fs::now(),
                        truncated: false,
                        focus: Some(Focus {
                            offset: 1,
                            cursor: 2,
                        }),
                    },
                    frame.area(),
                );
            })
            .unwrap();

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
        let terminal = render(&[], false, 64, 3);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn draws_older_activity_not_loaded() {
        let mut read = call("1", Kind::Read, Phase::Started);
        read.paths = at("README.md");

        let terminal = render(&[read], true, 64, 2);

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
                    label: "ses_general".into(),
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

        let terminal = render(&calls, false, 64, 3);

        insta::assert_snapshot!(terminal.backend());
    }

    fn git(id: &str, phase: Phase, commands: &[&str]) -> Activity {
        let mut git = call(id, Kind::Git, phase);
        git.commands = commands.iter().map(|&c| c.into()).collect();
        git
    }

    fn git_status_text(calls: &[Activity]) -> Option<String> {
        let store = folded(calls);
        let feed = &store.family("ses_a").unwrap().feed;
        git_status(
            feed,
            Path::new(ROOT),
            GlyphSet::Text.glyphs(),
            test_fs::now(),
            64,
        )
        .map(|line| line.to_string())
    }

    #[test]
    fn the_git_status_line_shows_the_last_git_command() {
        let mut ran = call("2", Kind::Shell, Phase::Succeeded);
        ran.commands = vec!["cargo test".into()];
        let mut push = git("3", Phase::Failed, &["git push"]);
        push.git_action = Some(GitAction::Push);
        push.error = Some("rejected".into());
        let calls = [git("1", Phase::Succeeded, &["git status"]), ran, push];

        let text = git_status_text(&calls).unwrap();

        assert!(text.contains("failed    git push: rejected"), "{text}");
    }

    #[test]
    fn the_git_status_line_keeps_only_git_and_gh_sub_commands() {
        let calls = [git(
            "1",
            Phase::Succeeded,
            &["cd crates", "git add -A", "gh pr view"],
        )];

        let text = git_status_text(&calls).unwrap();

        assert!(text.contains("git add -A && gh pr view"), "{text}");
        assert!(!text.contains("cd crates"), "{text}");
    }

    #[test]
    fn there_is_no_git_status_line_before_a_git_command() {
        let mut ran = call("1", Kind::Shell, Phase::Succeeded);
        ran.commands = vec!["cargo test".into()];

        assert_eq!(git_status_text(&[ran]), None);
    }

    #[test]
    fn renders_a_hostile_command_inert() {
        let mut ran = call("1", Kind::Shell, Phase::Denied);
        ran.commands = vec!["echo \x1b]0;pwned\x07\x1b[2J".into()];
        ran.reason = Some("no \x1b]0;pwned\x07\x1b[2Jway".into());
        let mut read = call("2", Kind::Read, Phase::Succeeded);
        read.paths = at("evil\x1b]0;pwned\x07\x1b[2J.rs");

        let terminal = render(&[ran, read], false, 64, 3);

        let text = terminal.backend().to_string();
        assert!(!text.contains('\x1b') && !text.contains('\x07'), "{text}");
        insta::assert_snapshot!(terminal.backend());
    }
}
