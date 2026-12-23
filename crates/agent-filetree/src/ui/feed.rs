//! The activity feed: a title rule, then one line per agent call, newest at the bottom; also
//! words the header's last git call.

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agent_filetree::guards::decide::guarded_path;
use agent_filetree::theme::{self, Glyphs, Ground, Shades};
use agent_filetree_core::{Family, FeedLine, GitAction, Kind, Outcome, WriteKind};
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;

use super::ground;
use super::jump::fit;
use super::lanes::{Lanes, Rail};
use super::tree_view::format_age;
use super::{printable, saturate};
use crate::app::FeedFilter;

/// The widest age, such as `16m`.
const AGE_WIDTH: usize = 3;

/// The widest verb, `committed`, and the space after it.
const VERB_WIDTH: usize = 10;

/// The kind glyph and its space, then the verb.
const CALL_PREFIX_WIDTH: usize = 2 + VERB_WIDTH;

/// The columns a call with no reason keeps beside its subagent's label: 8 of them for its
/// target.
const LABELLED_CALL_WIDTH: usize = CALL_PREFIX_WIDTH + 8;

/// The space between a call and its subagent's label.
const LABEL_GAP: &str = "  ";

/// What every feed line is drawn against: the root its paths are shown relative to, the
/// glyphs, and the instant its age counts back from.
#[derive(Debug, Clone, Copy)]
pub(super) struct LineContext<'a> {
    pub root: &'a Path,
    pub glyphs: &'static Glyphs,
    pub now: SystemTime,
}

/// The title rule, then the lines that fit: the newest, or from the cursor's offset while the
/// feed holds the keys; a muted notice when it has none to show.
#[derive(Debug)]
pub(super) struct FeedView<'a> {
    pub family: Option<&'a Family>,
    /// Which lines show, and which of them are marked as outside edits.
    pub filter: FeedFilter<'a>,
    pub context: LineContext<'a>,
    /// Some while the feed holds the keys.
    pub cursor: Option<FeedCursor>,
    /// What the cursor row draws on; `None` draws it in reverse video.
    pub shades: Shades,
    pub cursor_ground: Ground,
}

/// The active feed's first shown line and cursor, as indices into the lines `filter` shows.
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
        let lines: Vec<&FeedLine> = self
            .family
            .into_iter()
            .flat_map(|family| self.filter.shown_lines(&family.feed))
            .map(|(_, line)| line)
            .collect();
        let hidden_edit_count = self
            .family
            .map_or(0, |family| self.filter.hidden_edits(&family.feed));
        let notes = TitleNotes {
            truncated: self.family.is_some_and(|family| family.truncated),
            hidden_edits: self.filter.hides_outside.then_some(hidden_edit_count),
        };
        let subagents = subagents(lines.iter().copied(), self.context.now);
        title_rule(self.context.glyphs, notes, &subagents, rule_style, width)
            .render(Rect { height: 1, ..area }, buf);

        let body = Rect {
            y: area.y + 1,
            height: area.height - 1,
            ..area
        };
        if lines.is_empty() {
            let text = if hidden_edit_count > 0 {
                "Only outside edits, hidden"
            } else if self.family.is_some_and(|family| !family.feed.is_empty()) {
                "Only other kinds, hidden"
            } else {
                "No activity yet"
            };
            return Line::styled(text, theme::MUTED).render(body, buf);
        }
        let first_shown = match self.cursor {
            Some(cursor) => cursor.offset,
            None => lines.len().saturating_sub(usize::from(body.height)),
        };
        let feed_lanes = Lanes::new(subagents.iter().map(|subagent| subagent.rail));
        let rows = lines.iter().copied().enumerate().skip(first_shown);
        for (y, (index, line)) in (body.y..body.bottom()).zip(rows) {
            let row = Rect {
                y,
                height: 1,
                ..body
            };

            let caller = subagents
                .iter()
                .find(|subagent| line.subagent.as_deref() == Some(subagent.id));
            let labelled_above = lines[first_shown..index]
                .iter()
                .any(|above| above.subagent == line.subagent);

            let shown = ShownLine {
                line,
                context: self.context,
                gutter: feed_lanes.gutter(
                    index,
                    caller.map(|subagent| subagent.rail),
                    self.context.glyphs,
                ),
                label: caller
                    .filter(|_| !labelled_above)
                    .map(|subagent| subagent.label.as_str()),
                mark: self
                    .filter
                    .marks(line)
                    .then(|| format!("{} ", self.context.glyphs.outside)),
                reason: reason(&line.outcome).map(|reason| format!(": {reason}")),
            };
            shown.render(row, buf);

            if self.cursor.is_some_and(|cursor| cursor.cursor == index) {
                ground::lay(buf, row, &self.shades, self.cursor_ground);
            }
        }
    }
}

/// A feed line on screen, with the rails that cross it: the age, the gutter and the call, then
/// the label at the row's right edge, cut on its right to the room the call leaves.
#[derive(Debug)]
struct ShownLine<'a> {
    line: &'a FeedLine,
    context: LineContext<'a>,
    gutter: String,
    /// Its subagent's label, on that subagent's first line on screen.
    label: Option<&'a str>,
    /// An outside edit's glyph, with the space after it.
    mark: Option<String>,
    /// Its call's reason, with the colon before it.
    reason: Option<String>,
}

impl Widget for ShownLine<'_> {
    fn render(self, row: Rect, buf: &mut Buffer) {
        let age = age_text(self.line, self.context);
        let age = Line::styled(format!("{age:>AGE_WIDTH$}"), theme::MUTED);
        let gutter = Line::styled(self.gutter.as_str(), theme::MUTED);
        let label = self.label.map_or_else(Line::default, |label| {
            Line::styled(format!("{LABEL_GAP}{label}"), theme::MUTED)
        });

        let label_room = usize::from(row.width)
            .saturating_sub(AGE_WIDTH + 1 + gutter.width() + self.kept_call_width());
        let label_width = if label_room > LABEL_GAP.len() {
            label.width().min(label_room)
        } else {
            0
        };
        let [age_area, gutter_area, call_area, label_area] = Layout::horizontal([
            Constraint::Length(saturate(AGE_WIDTH + 1)),
            Constraint::Length(saturate(gutter.width())),
            Constraint::Fill(1),
            Constraint::Length(saturate(label_width)),
        ])
        .areas(row);

        age.render(age_area, buf);
        gutter.render(gutter_area, buf);
        self.call_line(usize::from(call_area.width))
            .render(call_area, buf);
        label.render(label_area, buf);
    }
}

impl ShownLine<'_> {
    /// The columns the call keeps before the label gets any: all of its reason, when it has one.
    fn kept_call_width(&self) -> usize {
        let unmarked_width = self
            .reason
            .as_deref()
            .map_or(LABELLED_CALL_WIDTH, |reason| {
                let more_paths_width = self.more_paths().map_or(0, |more_paths| more_paths.len());
                CALL_PREFIX_WIDTH + MIN_TARGET + more_paths_width + Span::raw(reason).width()
            });

        unmarked_width + self.mark_width()
    }

    fn mark_width(&self) -> usize {
        self.mark
            .as_deref()
            .map_or(0, |mark| Span::raw(mark).width())
    }

    /// ` +2`: how many paths the call names beyond the one shown.
    fn more_paths(&self) -> Option<String> {
        let shown_count = shown_paths(self.line, self.context.root).count();

        (!names_command(self.line) && shown_count > 1).then(|| format!(" +{}", shown_count - 1))
    }

    /// One feed line's call, its target fitted to `width` columns: kind glyph, verb, outside
    /// mark, target and reason. A long reason runs past `width`, for the drawing area to cut.
    fn call_line(&self, width: usize) -> Line<'_> {
        let LineContext { root, glyphs, .. } = self.context;
        let style = verb_style(&self.line.outcome);
        let mut spans = vec![
            Span::styled(glyphs.kind(self.line.kind), glyph_style(self.line)),
            Span::raw(" "),
            Span::styled(format!("{:<VERB_WIDTH$}", verb(self.line)), style),
        ];

        let more_paths = self.more_paths();
        let reason = self.reason.as_deref();
        let more_paths_width = more_paths.as_deref().map_or(0, str::len);
        let room = width.saturating_sub(CALL_PREFIX_WIDTH + self.mark_width() + more_paths_width);
        let reason_width = reason.map_or(0, |reason| Span::raw(reason).width());
        let target_width = room.saturating_sub(reason_width).max(MIN_TARGET).min(room);

        if let Some(mark) = self.mark.as_deref() {
            spans.push(Span::raw(mark));
        }
        spans.push(Span::raw(fit(
            &target(self.line, root),
            target_width,
            glyphs.ellipsis,
        )));
        if let Some(more_paths) = more_paths {
            spans.push(Span::styled(more_paths, theme::MUTED));
        }
        if let Some(reason) = reason {
            spans.push(Span::styled(reason, style));
        }

        Line::from(spans)
    }
}

/// How long ago the call started, or the pending glyph while it runs. At most three cells,
/// which leaves a space before the gutter: ten months up to a year reads `1y`.
fn age_text(line: &FeedLine, context: LineContext) -> String {
    if line.outcome == Outcome::InProgress {
        return context.glyphs.pending.to_owned();
    }

    let started_at = UNIX_EPOCH + Duration::from_millis(line.started_at);
    let age = format_age(started_at, context.now);
    if age.len() > AGE_WIDTH {
        "1y".to_owned()
    } else {
        age
    }
}

/// What the title rule says about the lines the feed does not show.
#[derive(Debug, Clone, Copy)]
struct TitleNotes {
    /// Whether the family has older activity that was not loaded.
    truncated: bool,
    /// How many outside edits are hidden; `None` while they show.
    hidden_edits: Option<usize>,
}

/// `── Activity ───` drawn in `rule_style`, with `notes` on its right, then the subagents'
/// calls. The calls drop from the right when they do not fit, then the older activity's note
/// makes room for the hidden edits' count.
fn title_rule(
    glyphs: &Glyphs,
    notes: TitleNotes,
    subagents: &[SubagentCalls],
    rule_style: Style,
    width: usize,
) -> Line<'static> {
    let rule = glyphs.border.horizontal_top;
    let title = " Activity ";
    let title_width = 2 + title.len() + 2;
    let older_note = if notes.truncated {
        " older activity not loaded "
    } else {
        ""
    };
    let hidden_note = notes.hidden_edits.map_or_default(|count| {
        let edits = if count == 1 { "edit" } else { "edits" };
        format!(" {count} outside {edits} hidden ")
    });
    let both_notes_fit = title_width + older_note.len() + hidden_note.len() <= width;
    let note = if hidden_note.is_empty() || both_notes_fit {
        format!("{older_note}{hidden_note}")
    } else {
        hidden_note
    };

    let mut summary = if both_notes_fit {
        summary_spans(subagents)
    } else {
        Vec::new()
    };
    let fixed_width = title_width + note.len();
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
        Span::styled(title, theme::HEADING),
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
    let active = subagents
        .iter()
        .filter(|subagent| subagent.rail.active)
        .count();
    let mut spans = vec![Span::styled(format!(" {active} active"), theme::MUTED)];
    spans.extend(subagents.iter().map(|subagent| {
        let style = if subagent.rail.active {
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
pub(super) fn glyph_style(line: &FeedLine) -> Style {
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

/// What went wrong with a call, in at most 16 cells; `None` when nothing did.
pub(super) fn trouble(outcome: &Outcome) -> Option<String> {
    let word = match outcome {
        Outcome::Denied { reason } if reason.as_deref().and_then(guarded_path).is_some() => {
            "guarded".to_owned()
        }
        Outcome::Denied { .. } => "denied".to_owned(),
        Outcome::Failed { error } => error
            .as_deref()
            .and_then(short_error)
            .unwrap_or_else(|| "failed".to_owned()),
        Outcome::InProgress | Outcome::Succeeded | Outcome::Unknown => return None,
    };

    Some(word)
}

/// `exit 101` for an error that gives an exit code, otherwise as many of its first words as fit;
/// `None` when not even one does.
fn short_error(error: &str) -> Option<String> {
    const ROOM: usize = 16;
    let first_line = printable(OsStr::new(error.lines().next()?));

    let lower = first_line.to_ascii_lowercase();
    let code: Option<String> = ["exit code ", "exit status ", "exited with code "]
        .into_iter()
        .find_map(|marker| lower.split_once(marker))
        .map(|(_, rest)| rest.chars().take_while(char::is_ascii_digit).collect());
    if let Some(code) = code.filter(|code| !code.is_empty()) {
        return Some(format!("exit {code}"));
    }

    let mut words = String::new();
    for word in first_line.split_whitespace() {
        let gap = if words.is_empty() { "" } else { " " };
        if Span::raw(words.as_str()).width() + gap.len() + Span::raw(word).width() > ROOM {
            break;
        }
        words.push_str(gap);
        words.push_str(word);
    }

    (!words.is_empty()).then_some(words)
}

/// How long a call that started at `started_at`, in milliseconds since the epoch, has run: `14s`,
/// then `2m`.
pub(super) fn elapsed(started_at: u64, now: SystemTime) -> String {
    let started = UNIX_EPOCH + Duration::from_millis(started_at);
    match now.duration_since(started).unwrap_or_default().as_secs() {
        secs @ 0..60 => format!("{secs}s"),
        _ => format_age(started, now),
    }
}

/// How many subagents among `lines` are active.
pub(super) fn active_agents<'a>(
    lines: impl IntoIterator<Item = &'a FeedLine>,
    now: SystemTime,
) -> usize {
    subagents(lines, now)
        .iter()
        .filter(|subagent| subagent.rail.active)
        .count()
}

/// The label of a subagent's line: its type, else `subagent`.
pub(super) fn subagent_label(line: &FeedLine) -> String {
    line.agent_type.as_deref().map_or_else(
        || "subagent".to_owned(),
        |agent_type| printable(OsStr::new(agent_type)),
    )
}

/// One subagent's calls in the feed: its id, its label, how many, and the rail they sit on.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SubagentCalls<'a> {
    id: &'a str,
    label: String,
    calls: usize,
    rail: Rail,
}

/// How long after its newest call a subagent still counts as active.
const ACTIVE_FOR: Duration = Duration::from_secs(60);

/// The feed's subagents in the order they first called, each with its call count and rail;
/// active while it has a call in progress or called within the last minute.
// ponytail: counts only calls still in the feed (500); per-family counters in core::Family
// if exact totals matter.
// ponytail: "active" is a 60 s heuristic, as no child-session lifecycle event reaches the
// store, and like every age it refreshes only when something redraws, since no timer ticks
// while idle; use a lifecycle event once the adapter reports one.
fn subagents<'a>(
    lines: impl IntoIterator<Item = &'a FeedLine>,
    now: SystemTime,
) -> Vec<SubagentCalls<'a>> {
    let mut subagents: Vec<SubagentCalls> = Vec::new();
    for (index, line) in lines.into_iter().enumerate() {
        let Some(id) = line.subagent.as_deref() else {
            continue;
        };
        let active = line.outcome == Outcome::InProgress
            || now
                .duration_since(UNIX_EPOCH + Duration::from_millis(line.at))
                .is_ok_and(|age| age < ACTIVE_FOR);
        match subagents.iter_mut().find(|subagent| subagent.id == id) {
            Some(subagent) => {
                subagent.calls += 1;
                subagent.rail.last = index;
                subagent.rail.active |= active;
            }
            None => subagents.push(SubagentCalls {
                id,
                label: subagent_label(line),
                calls: 1,
                rail: Rail {
                    first: index,
                    last: index,
                    active,
                },
            }),
        }
    }

    subagents
}

/// The newest git or gh call as the header's hint names it, such as `committed 16m ago`: its
/// verb, then its age, or the pending glyph while it runs. The verb is `ran` unless the call was
/// denied, failed, committed or pushed, and red after a denial or a failure; the rest is `quiet`.
/// `None` before the agent's first such call.
pub(super) fn last_git_call(
    feed: &VecDeque<FeedLine>,
    glyphs: &Glyphs,
    now: SystemTime,
    quiet: Style,
) -> Option<Line<'static>> {
    let line = feed.iter().rev().find(|line| is_git(line))?;

    let age = if line.outcome == Outcome::InProgress {
        glyphs.pending.to_owned()
    } else {
        time_ago(line.at, now)
    };

    let verb_style = match line.outcome {
        Outcome::Denied { .. } | Outcome::Failed { .. } => theme::ERROR,
        _ => quiet,
    };

    Some(Line::from(vec![
        Span::styled(outcome_or_git_verb(line).unwrap_or("ran"), verb_style),
        Span::styled(format!(" {age}"), quiet),
    ]))
}

/// How long before `now` the instant `at`, in milliseconds since the epoch, was: `16m ago`,
/// or `now`.
pub(super) fn time_ago(at: u64, now: SystemTime) -> String {
    match format_age(UNIX_EPOCH + Duration::from_millis(at), now).as_str() {
        "now" => "now".to_owned(),
        age => format!("{age} ago"),
    }
}

/// The fewest target columns a line keeps before its reason is cut.
const MIN_TARGET: usize = 16;

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};
    use std::sync::LazyLock;

    use agent_filetree::theme::{self, GlyphSet, Ground, Shades};
    use agent_filetree_core::{Activity, Agent, Badge, GitAction, Kind, Phase, Store, WriteKind};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::style::{Color, Modifier, Style};

    use super::{
        FeedCursor, FeedView, LineContext, Rail, SubagentCalls, last_git_call, subagents, target,
        verb,
    };
    use crate::app::{ActivitySection, FeedFilter};
    use crate::test_fs::{self, ROOT};
    use crate::ui::tests::van_helsing_shades;

    const AT: u64 = 1_699_999_000_000;

    static EVERY_KIND: LazyLock<ActivitySection> = LazyLock::new(ActivitySection::default);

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

    fn draw(
        store: &Store,
        cursor: Option<FeedCursor>,
        width: u16,
        height: u16,
    ) -> Terminal<TestBackend> {
        draw_in(GlyphSet::Text, store, cursor, (width, height))
    }

    fn draw_in(
        set: GlyphSet,
        store: &Store,
        cursor: Option<FeedCursor>,
        size: (u16, u16),
    ) -> Terminal<TestBackend> {
        draw_view(
            FeedView {
                cursor,
                ..view(set, store)
            },
            size,
        )
    }

    fn view(set: GlyphSet, store: &Store) -> FeedView<'_> {
        FeedView {
            family: store.family("ses_a"),
            filter: FeedFilter {
                activity: &EVERY_KIND,
                outside: None,
                hides_outside: false,
            },
            context: LineContext {
                root: Path::new(ROOT),
                glyphs: set.glyphs(),
                now: test_fs::now(),
            },
            cursor: None,
            shades: Shades::default(),
            cursor_ground: Ground::Band,
        }
    }

    fn draw_view(view: FeedView<'_>, (width, height): (u16, u16)) -> Terminal<TestBackend> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| frame.render_widget(view, frame.area()))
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
    fn the_feed_cursor_is_bold_on_the_band() {
        let mut edit = call("1", Kind::Write, Phase::Succeeded);
        edit.paths = at("src/main.rs");
        let store = folded(&[edit, denied()]);
        let shades = van_helsing_shades();

        let terminal = draw_view(
            FeedView {
                cursor: Some(FeedCursor {
                    offset: 0,
                    cursor: 0,
                }),
                shades,
                cursor_ground: Ground::Band,
                ..view(GlyphSet::Text, &store)
            },
            (48, 3),
        );

        insta::assert_debug_snapshot!(terminal.backend().buffer());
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
                    id: "ses_explore",
                    label: "explore".into(),
                    calls: 3,
                    rail: Rail {
                        first: 0,
                        last: 2,
                        active: true,
                    },
                },
                SubagentCalls {
                    id: "ses_general",
                    label: "subagent".into(),
                    calls: 2,
                    rail: Rail {
                        first: 3,
                        last: 4,
                        active: false,
                    },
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

        assert!(counted[0].rail.active);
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

    /// A read of `path` by the Claude Code subagent `id`, an `explore`.
    fn claude_read(id: &str, path: &str, secs: u64) -> Activity {
        Activity {
            agent: Agent::ClaudeCode,
            agent_id: Some(id.into()),
            agent_type: Some("explore".into()),
            ..opencode_read(&format!("ses_a/{id}"), path, secs)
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
    fn draws_two_claude_code_subagents_at_once() {
        let store = folded(&[
            Activity {
                agent: Agent::ClaudeCode,
                ..opencode_read("ses_a", "README.md", 900)
            },
            claude_read("a1", "src/app.rs", 600),
            claude_read("b2", "src/ui.rs", 540),
            claude_read("a1", "src/tree.rs", 480),
            claude_read("b2", "src/theme.rs", 420),
            claude_read("b2", "src/main.rs", 360),
            Activity {
                agent: Agent::ClaudeCode,
                ..opencode_read("ses_a", "Cargo.toml", 300)
            },
        ]);

        let terminal = draw_in(GlyphSet::Plain, &store, None, (64, 8));

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn draws_two_opencode_subagents_at_once() {
        let terminal = render(
            &[
                opencode_read("ses_a", "README.md", 900),
                opencode_read("ses_b", "src/app.rs", 600),
                opencode_read("ses_c", "src/ui.rs", 540),
                opencode_read("ses_b", "src/tree.rs", 480),
                opencode_read("ses_c", "src/theme.rs", 30),
                opencode_read("ses_a", "Cargo.toml", 10),
            ],
            64,
            7,
        );

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn every_glyph_set_draws_its_own_rail() {
        let store = folded(&[
            opencode_read("ses_b", "a.rs", 600),
            opencode_read("ses_a", "b.rs", 540),
            opencode_read("ses_b", "c.rs", 480),
            opencode_read("ses_a", "d.rs", 420),
        ]);

        for set in [GlyphSet::Nerd, GlyphSet::Plain, GlyphSet::Text] {
            let terminal = draw_in(set, &store, None, (64, 5));

            let buffer = terminal.backend().buffer();
            let glyphs = set.glyphs();
            assert_eq!(
                [1, 2, 3, 4].map(|y| buffer[(4, y)].symbol()),
                [
                    glyphs.rail_start,
                    glyphs.rail_through,
                    glyphs.rail_call,
                    glyphs.rail_end
                ],
                "{set:?}"
            );
        }
    }

    #[test]
    fn a_rail_runs_on_until_its_subagents_last_call_is_a_minute_old() {
        let rail_below = |secs| {
            let calls = [
                opencode_read("ses_b", "a.rs", secs),
                opencode_read("ses_a", "b.rs", 5),
                opencode_read("ses_a", "c.rs", 5),
            ];
            let rows = drawn(&calls, None, (64, 4));
            [1, 2].map(|row: usize| rows[row].chars().nth(4).unwrap())
        };

        assert_eq!(rail_below(59), ['|', '|']);
        assert_eq!(rail_below(60), ['`', ' ']);
    }

    #[test]
    fn a_label_shows_once_on_its_subagents_first_line_on_screen() {
        let calls = [
            claude_read("a1", "a.rs", 600),
            opencode_read("ses_a", "b.rs", 540),
            claude_read("a1", "c.rs", 480),
            claude_read("a1", "d.rs", 420),
        ];
        let labelled = |cursor, height| -> Vec<bool> {
            drawn(&calls, cursor, (64, height))
                .iter()
                .map(|row| row.ends_with("  explore"))
                .collect()
        };
        let scrolled = FeedCursor {
            offset: 1,
            cursor: 3,
        };

        assert_eq!(labelled(None, 5), [true, false, false, false]);
        assert_eq!(labelled(Some(scrolled), 4), [false, true, false]);
        assert_eq!(labelled(None, 3), [true, false]);
    }

    #[test]
    fn a_fourth_subagent_shares_the_third_lane_and_keeps_its_label() {
        let calls: Vec<Activity> = ["w", "x", "y", "z", "w", "x", "y", "z"]
            .iter()
            .zip(0u64..)
            .map(|(id, n)| Activity {
                agent_type: Some(format!("type-{id}")),
                ..claude_read(id, &format!("{n}.rs"), 600 - n)
            })
            .collect();

        let rows = drawn(&calls, None, (64, 9));

        assert_eq!(rows[2].get(4..10), Some("| | , "));
        assert_eq!(rows[3].get(4..10), Some("| | , "));
        assert!(rows[2].ends_with("  type-y"), "{}", rows[2]);
        assert!(rows[3].ends_with("  type-z"), "{}", rows[3]);
    }

    #[test]
    fn a_narrow_pane_cuts_the_label_and_keeps_the_end_of_the_target() {
        let read = Activity {
            agent_type: Some("general-purpose".into()),
            ..claude_read("a1", "src/a/long/way/down/lib.rs", 600)
        };

        assert_eq!(
            drawn(&[read], None, (42, 2)),
            ["10m , < read      ~/lib.rs  general-purpos"]
        );
    }

    #[test]
    fn a_pane_with_no_room_for_a_label_gives_its_columns_to_the_target() {
        let read = claude_read("a1", "src/a/long/way/down/lib.rs", 600);

        assert_eq!(
            drawn(&[read], None, (28, 2)),
            ["10m , < read      ~wn/lib.rs"]
        );
    }

    #[test]
    fn a_denied_calls_reason_comes_before_its_subagents_label() {
        let denied = Activity {
            phase: Phase::Denied,
            reason: Some("guarded path".into()),
            ..claude_read("a1", "src/secret/key.pem", 600)
        };
        let row = |width| drawn(std::slice::from_ref(&denied), None, (width, 2)).remove(0);

        let narrow = row(42);
        assert!(narrow.ends_with("key.pem: guarde"), "{narrow}");

        let wide = row(64);
        assert!(wide.contains("key.pem: guarded path"), "{wide}");
        assert!(wide.ends_with("  explore"), "{wide}");
    }

    #[test]
    fn a_call_cut_off_by_its_turns_end_stays_on_its_rail() {
        let mut cut_off = claude_read("a1", "a.rs", 600);
        cut_off.phase = Phase::Started;
        let mut store = folded(&[claude_read("a1", "b.rs", 660), cut_off]);
        store.turn_ended("ses_a", ago(540));

        let text = draw(&store, None, 64, 3).backend().to_string();

        assert!(text.contains("10m + < read      a.rs"), "{text}");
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
            let rows = drawn(&[opencode_read("ses_b", "a.rs", secs)], None, (64, 2));

            assert_eq!(rows[0].get(..6), Some(format!("{age} , ").as_str()));
        }
    }

    #[test]
    fn the_last_git_calls_age_counts_from_its_end() {
        let mut started = push("1", Phase::Started);
        started.at = ago(960);
        let mut ended = push("1", Phase::Succeeded);
        ended.at = ago(120);

        assert_eq!(
            last_git_call_text(&[started, ended]).as_deref(),
            Some("pushed 2m ago")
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

    const QUIET: Style = Style::new().fg(Color::Indexed(8));

    fn last_git_call_text(calls: &[Activity]) -> Option<String> {
        let store = folded(calls);
        let feed = &store.family("ses_a").unwrap().feed;
        last_git_call(feed, GlyphSet::Text.glyphs(), test_fs::now(), QUIET)
            .map(|line| line.to_string())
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
            Some("failed 16m ago")
        );
    }

    #[test]
    fn a_git_call_takes_its_outcomes_style_and_age() {
        let table = [
            (git("1", Phase::Started, &["git push"]), "ran .", QUIET),
            (push("1", Phase::Succeeded), "pushed 16m ago", QUIET),
            (push("1", Phase::Failed), "failed 16m ago", theme::ERROR),
            (push("1", Phase::Denied), "denied 16m ago", theme::ERROR),
        ];

        for (activity, text, verb_style) in table {
            let store = folded(&[activity]);
            let feed = &store.family("ses_a").unwrap().feed;

            let line = last_git_call(feed, GlyphSet::Text.glyphs(), test_fs::now(), QUIET).unwrap();

            assert_eq!(line.to_string(), text);
            assert_eq!(line.spans[0].style, verb_style, "{text}");
        }
    }

    #[test]
    fn a_git_call_with_no_end_by_its_turns_end_is_quiet_with_its_age() {
        let mut store = folded(&[git("1", Phase::Started, &["git push"])]);
        store.turn_ended("ses_a", AT + 1_000);
        let feed = &store.family("ses_a").unwrap().feed;

        let line = last_git_call(feed, GlyphSet::Text.glyphs(), test_fs::now(), QUIET).unwrap();

        assert_eq!(line.to_string(), "ran 16m ago");
        assert_eq!(line.spans[0].style, QUIET);
    }

    #[test]
    fn a_git_call_that_also_wrote_a_file_reads_ran() {
        let started = git("1", Phase::Started, &["rm old.rs", "git add -A"]);
        let mut effect = call("1", Kind::Write, Phase::Succeeded);
        effect.write_kind = Some(WriteKind::Deleted);
        effect.paths = at("old.rs");

        assert_eq!(
            last_git_call_text(&[started, effect]).as_deref(),
            Some("ran 16m ago")
        );
    }

    #[test]
    fn a_git_call_under_a_minute_old_reads_now() {
        let mut push = push("1", Phase::Succeeded);
        push.at = test_fs::NOW_MS - 1_000;

        assert_eq!(last_git_call_text(&[push]).as_deref(), Some("pushed now"));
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

    /// Paths outside the project, as a `FeedFilter` holds them.
    fn outside_files() -> BTreeSet<PathBuf> {
        ["/home/me/.config/tool/config.toml", "/tmp/notes.md"]
            .map(PathBuf::from)
            .into()
    }

    /// An edit of `path`, `secs` before the tests' `now`.
    fn edit_of(path: &str, secs: u64) -> Activity {
        Activity {
            write_kind: Some(WriteKind::Modified),
            paths: at(path),
            at: ago(secs),
            ..call(path, Kind::Write, Phase::Succeeded)
        }
    }

    /// Two edits in the project, around three outside it: one succeeded, one denied and one that
    /// also edits a project file.
    fn edits_in_and_out() -> Store {
        folded(&[
            edit_of("src/app.rs", 300),
            edit_of("/home/me/.config/tool/config.toml", 240),
            Activity {
                phase: Phase::Denied,
                reason: Some("guarded path".into()),
                ..edit_of("/tmp/notes.md", 180)
            },
            Activity {
                paths: [at("src/lib.rs"), at("/tmp/notes.md")].concat(),
                ..edit_of("patch", 120)
            },
            edit_of("src/ui.rs", 60),
        ])
    }

    fn draw_outside(
        set: GlyphSet,
        store: &Store,
        hide_outside: bool,
        size: (u16, u16),
    ) -> Terminal<TestBackend> {
        draw_listing(set, store, hide_outside, &EVERY_KIND, size)
    }

    /// Draws `store`'s feed with only the `activity` kinds listed.
    fn draw_listing(
        set: GlyphSet,
        store: &Store,
        hide_outside: bool,
        activity: &ActivitySection,
        size: (u16, u16),
    ) -> Terminal<TestBackend> {
        let files = outside_files();
        let filter = FeedFilter {
            activity,
            outside: Some(&files),
            hides_outside: hide_outside,
        };

        draw_view(
            FeedView {
                filter,
                ..view(set, store)
            },
            size,
        )
    }

    #[test]
    fn draws_marked_outside_edits() {
        let terminal = draw_outside(GlyphSet::Plain, &edits_in_and_out(), false, (64, 6));

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn draws_hidden_outside_edits() {
        for width in [64, 40] {
            let terminal = draw_outside(GlyphSet::Plain, &edits_in_and_out(), true, (width, 6));

            insta::assert_snapshot!(
                format!("hidden_outside_edits_at_{width}"),
                terminal.backend()
            );
        }
    }

    #[test]
    fn every_glyph_set_marks_an_outside_edit_before_its_path() {
        let store = folded(&[edit_of("/tmp/notes.md", 60)]);

        for (set, mark) in [
            (GlyphSet::Nerd, "\u{f08e}"),
            (GlyphSet::Plain, "\u{2197}"),
            (GlyphSet::Text, "!"),
        ] {
            let terminal = draw_outside(set, &store, false, (64, 2));

            let text = terminal.backend().to_string();
            assert!(text.contains(&format!("{mark} /tmp/notes.md")), "{text}");
        }
    }

    #[test]
    fn a_denied_outside_edits_mark_is_plain_and_its_kind_glyph_red() {
        let store = folded(&[Activity {
            phase: Phase::Denied,
            ..edit_of("/tmp/notes.md", 60)
        }]);

        let terminal = draw_outside(GlyphSet::Text, &store, false, (64, 2));

        let buffer = terminal.backend().buffer();
        assert_eq!(Some(buffer[(4, 1)].fg), theme::ERROR.fg);
        assert_eq!(buffer[(16, 1)].symbol(), GlyphSet::Text.glyphs().outside);
        assert_eq!(buffer[(16, 1)].fg, Color::Reset);
    }

    #[test]
    fn a_marks_cells_come_out_of_its_targets_room() {
        let long = "/home/me/.config/tool/config.toml";
        let edit = Activity {
            agent_id: Some("a1".into()),
            agent_type: Some("general-purpose".into()),
            ..edit_of(long, 600)
        };

        let terminal = draw_outside(GlyphSet::Text, &folded(&[edit]), false, (42, 2));

        let text = terminal.backend().to_string();
        assert!(
            text.contains("edited    ! ~ig.toml  general-purp"),
            "{text}"
        );
    }

    #[test]
    fn a_feed_of_only_hidden_edits_says_so() {
        let store = folded(&[edit_of("/tmp/notes.md", 60)]);

        let terminal = draw_outside(GlyphSet::Text, &store, true, (64, 2));

        let text = terminal.backend().to_string();
        assert!(text.contains("1 outside edit hidden"), "{text}");
        assert!(text.contains("Only outside edits, hidden"), "{text}");
    }

    #[test]
    fn an_empty_feed_says_whether_its_calls_are_outside_edits_or_other_kinds() {
        let read = Activity {
            paths: at("README.md"),
            ..call("read", Kind::Read, Phase::Succeeded)
        };
        let outside = edit_of("/tmp/notes.md", 60);

        for (calls, kinds, hide_outside, title, body) in [
            (
                vec![read.clone(), outside.clone()],
                vec![Kind::Write],
                true,
                Some("1 outside edit hidden"),
                "Only outside edits, hidden",
            ),
            (
                vec![outside],
                vec![Kind::Read],
                true,
                Some("0 outside edits hidden"),
                "Only other kinds, hidden",
            ),
            (vec![read], vec![], false, None, "Only other kinds, hidden"),
        ] {
            let section = ActivitySection { kinds };

            let terminal = draw_listing(
                GlyphSet::Text,
                &folded(&calls),
                hide_outside,
                &section,
                (64, 2),
            );

            let text = terminal.backend().to_string();
            assert!(text.contains(body), "{section:?}: {text}");
            match title {
                Some(title) => assert!(text.contains(title), "{section:?}: {text}"),
                None => assert!(!text.contains("outside"), "{section:?}: {text}"),
            }
        }
    }

    #[test]
    fn hiding_with_nothing_to_hide_counts_zero() {
        let store = folded(&[edit_of("src/app.rs", 60)]);

        let terminal = draw_outside(GlyphSet::Text, &store, true, (64, 2));

        let text = terminal.backend().to_string();
        assert!(text.contains("0 outside edits hidden"), "{text}");
    }

    #[test]
    fn a_narrow_title_drops_the_subagents_then_the_older_note_and_keeps_the_hidden_count() {
        let mut calls = reads_by("ses_explore", Some("explore"), 3, ago(5));
        calls.push(edit_of("/tmp/notes.md", 60));
        let mut store = folded(&calls);
        store.mark_truncated("ses_a");
        let shown = |width| {
            let terminal = draw_outside(GlyphSet::Text, &store, true, (width, 2));
            let title = terminal.backend().to_string();
            [
                "explore 3",
                "older activity not loaded",
                "1 outside edit hidden",
            ]
            .map(|part| title.lines().next().unwrap().contains(part))
        };

        assert_eq!(shown(90), [true, true, true]);
        assert_eq!(shown(66), [false, true, true]);
        assert_eq!(shown(60), [false, false, true]);
        assert_eq!(shown(40), [false, false, true]);
    }

    #[test]
    fn hidden_edits_leave_the_subagents_rails_and_counts() {
        let hidden = Activity {
            session_id: "ses_child".into(),
            agent_type: Some("explore".into()),
            ..edit_of("/tmp/notes.md", 5)
        };
        let calls = [
            hidden,
            opencode_read("ses_a", "a.rs", 600),
            Activity {
                agent_type: Some("explore".into()),
                ..opencode_read("ses_child", "b.rs", 5)
            },
        ];

        let terminal = draw_outside(GlyphSet::Text, &folded(&calls), true, (64, 3));

        let text = terminal.backend().to_string();
        assert!(text.contains("explore 1"), "{text}");
        let buffer = terminal.backend().buffer();
        assert_eq!([1, 2].map(|y| buffer[(4, y)].symbol()), [" ", ","]);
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
