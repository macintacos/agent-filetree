//! The activity feed: a rule, then one line per agent call, newest at the bottom; also words the
//! header's last git call.

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agent_filetree::guards::decide::guarded_path;
use agent_filetree::theme::{self, Glyphs, Ground, Ink, Shades};
use agent_filetree_core::{Badge, Family, FeedLine, GitAction, Kind, Outcome, WriteKind};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;

use super::command::{CommandName, commit_subject};
use super::lanes::{Lanes, Rail, most_lanes};
use super::tree_view::{ShownName, format_age};
use super::{cut_end, ground, printable, saturate};
use crate::app::{CursorState, FeedFilter};

/// The widest age, such as `16m`.
const AGE_WIDTH: usize = 3;

/// The blank cells between a name and what stands beside it.
const GAP: usize = 2;

/// The fewest cells a name keeps beside a long trouble.
const LEAST_NAME: usize = 8;

/// The fewest cells worth giving a subagent's label.
const LEAST_LABEL: usize = 6;

/// What a subagent of unknown type is called.
const UNTYPED: &str = "subagent";

/// What every feed line is drawn against: the root its paths are shown relative to, the
/// glyphs, the greys, and the instant its age counts back from.
#[derive(Debug, Clone, Copy)]
pub(super) struct LineContext<'a> {
    pub root: &'a Path,
    pub glyphs: &'static Glyphs,
    pub shades: Shades,
    pub now: SystemTime,
}

impl LineContext<'_> {
    pub fn ink(&self, ink: Ink) -> Style {
        Style::new().fg(self.shades.ink(ink))
    }
}

/// The rule, then the lines that fit from `offset`; a quiet notice when it has none to show. Lines
/// are counted among those `filter` shows.
#[derive(Debug)]
pub(super) struct FeedView<'a> {
    pub family: Option<&'a Family>,
    /// Which lines show, and which of them are marked as outside edits.
    pub filter: FeedFilter<'a>,
    pub context: LineContext<'a>,
    /// The first line on screen.
    pub offset: usize,
    /// Whether the feed holds the keys.
    pub is_active: bool,
    /// The line to draw the cursor on, if any.
    pub cursor: Option<usize>,
    /// The line the pointer rests on.
    pub hovered: Option<usize>,
    /// Whether the pointer rests on the rule or holds it.
    pub is_rule_lit: bool,
    pub cursor_state: CursorState,
}

/// The rows of a feed drawn in `area` that hold its lines, under its rule.
pub(super) fn lines_area(area: Rect) -> Rect {
    Rect {
        y: area.y.saturating_add(1),
        height: area.height.saturating_sub(1),
        ..area
    }
}

impl Widget for FeedView<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        let lines: Vec<&FeedLine> = self
            .family
            .into_iter()
            .flat_map(|family| self.filter.shown_lines(&family.feed))
            .map(|(_, line)| line)
            .collect();
        let body = lines_area(area);
        let subagents = subagents(lines.iter().copied(), self.context.now);

        let width = usize::from(area.width);
        self.rule(self.notes(&subagents, width), width)
            .render(Rect { height: 1, ..area }, buf);

        if lines.is_empty() {
            let quiet = self.context.ink(Ink::Quiet);
            Span::styled(self.empty_text(), quiet).render(body, buf);
        } else {
            self.draw_lines(&lines, &subagents, body, buf);
        }
    }
}

impl FeedView<'_> {
    fn hidden_edits(&self) -> usize {
        self.family
            .map_or(0, |family| self.filter.hidden_edits(&family.feed))
    }

    fn empty_text(&self) -> &'static str {
        if self.hidden_edits() > 0 {
            "Only outside edits, hidden"
        } else if self.family.is_some_and(|family| !family.feed.is_empty()) {
            "Only other kinds, hidden"
        } else {
            "No activity yet"
        }
    }

    /// What a rule `width` columns wide has to say, the most wanted last: that calls older than the
    /// first line were not loaded, which subagent is at work or how many are, and how many outside
    /// edits are hidden.
    fn notes(&self, subagents: &[Subagent], width: usize) -> Vec<String> {
        let is_truncated = self.family.is_some_and(|family| family.truncated);
        let older =
            (is_truncated && self.offset == 0).then(|| "older activity not loaded".to_owned());

        // Beside the type the rule draws a blank and at least one cell of itself on either side.
        let at_work = only_at_work(subagents)
            .and_then(|subagent| subagent.agent_type.as_deref())
            .map(|agent_type| {
                let room = width.saturating_sub(4);
                cut_end(agent_type, room, self.context.glyphs.ellipsis)
            })
            .or_else(|| agent_count(count_active(subagents)));

        let hidden = self
            .filter
            .hides_outside
            .then(|| match self.hidden_edits() {
                1 => "1 outside edit hidden".to_owned(),
                count => format!("{count} outside edits hidden"),
            });

        [older, at_work, hidden].into_iter().flatten().collect()
    }

    /// A bare rule `width` columns wide, with as many of the last `notes` as fit near its right
    /// end.
    fn rule(&self, mut notes: Vec<String>, width: usize) -> Line<'static> {
        let glyphs = self.context.glyphs;
        let edge = glyphs.border.horizontal_top;
        let quiet = self.context.ink(Ink::Quiet);
        let style = if self.is_rule_lit {
            self.context.ink(Ink::Rest)
        } else if self.is_active {
            theme::ACTIVE_BORDER
        } else {
            self.context.ink(Ink::Faint)
        };

        let separator = format!(" {} ", glyphs.separator);
        while !notes.is_empty() {
            let text = format!(" {} ", notes.join(&separator));
            let lead = width.saturating_sub(Span::raw(text.as_str()).width() + 1);
            if lead > 0 {
                return Line::from(vec![
                    Span::styled(edge.repeat(lead), style),
                    Span::styled(text, quiet),
                    Span::styled(edge, style),
                ]);
            }
            notes.remove(0);
        }

        Line::from(Span::styled(edge.repeat(width), style))
    }

    fn draw_lines(
        &self,
        lines: &[&FeedLine],
        subagents: &[Subagent],
        body: Rect,
        buf: &mut Buffer,
    ) {
        let shown = lines
            .iter()
            .enumerate()
            .skip(self.offset)
            .take(usize::from(body.height));
        let rails = Lanes::new(
            subagents.iter().map(|subagent| subagent.rail),
            most_lanes(usize::from(body.width)),
        );
        let has_gutter = shown.clone().any(|(_, line)| line.subagent.is_some());
        let named_by_the_rule = only_at_work(subagents).map(|subagent| subagent.id);

        let mut labelled: Vec<&str> = Vec::new();
        for (row, (index, line)) in body.rows().zip(shown) {
            let caller = subagents
                .iter()
                .find(|subagent| line.subagent.as_deref() == Some(subagent.id));
            let rail = caller.map(|subagent| subagent.rail);
            let gutter = has_gutter.then(|| rails.gutter(index, rail, self.context.glyphs));
            let is_hovered = self.hovered == Some(index);
            let has_cursor = self.cursor == Some(index);
            let ground = if has_cursor {
                self.cursor_state.ground()
            } else if is_hovered {
                Ground::Hover
            } else {
                Ground::Plain
            };

            let view = LineView {
                line,
                context: self.context,
                gutter: gutter.unwrap_or_default(),
                label: caller
                    .filter(|subagent| named_by_the_rule != Some(subagent.id))
                    .filter(|subagent| !labelled.contains(&subagent.id))
                    .map(|subagent| subagent.agent_type.as_deref().unwrap_or(UNTYPED)),
                is_outside: self.filter.marks(line),
                stands_out: is_hovered || (has_cursor && self.cursor_state == CursorState::Keys),
            };
            let fitted = view.fit(usize::from(row.width));
            fitted.line.render(row, buf);
            view.age().right_aligned().render(row, buf);

            if let Some(subagent) = caller
                && fitted.shows_label
            {
                labelled.push(subagent.id);
            }
            ground::lay(buf, row, &self.context.shades, ground);
        }
    }
}

/// One feed line: the rails that cross it, a glyph for what happened, what it happened to, then
/// what went wrong, who called or where the file is, and the age at the right.
#[derive(Debug)]
struct LineView<'a> {
    line: &'a FeedLine,
    context: LineContext<'a>,
    gutter: String,
    /// Its subagent's label, while no line above it on screen shows it.
    label: Option<&'a str>,
    /// Whether it edited files only outside the project.
    is_outside: bool,
    /// Whether the pointer or the focused cursor is on it, which brightens its name.
    stands_out: bool,
}

/// A line without its age, fitted to its row.
#[derive(Debug)]
struct Fitted {
    line: Line<'static>,
    shows_label: bool,
}

impl LineView<'_> {
    /// Trouble keeps its room and shortens the name; a label or a folder gets what the name
    /// leaves.
    fn fit(&self, width: usize) -> Fitted {
        let LineContext { root, glyphs, .. } = self.context;
        let quiet = self.context.ink(Ink::Quiet);
        let faint = self.context.ink(Ink::Faint);
        let text = CallText::of(self.line, root);
        let mark = if self.is_outside {
            format!("{} ", glyphs.outside)
        } else {
            String::new()
        };

        let mut spans = vec![
            Span::styled(self.gutter.clone(), faint),
            Span::styled(glyph(self.line, glyphs), glyph_style(self.line)),
            Span::raw(" "),
            Span::raw(mark),
        ];
        let more = text.more_paths();
        let used = cells(&spans) + Span::raw(more.as_str()).width() + 1 + AGE_WIDTH;
        let room = width.saturating_sub(used);

        let trouble = trouble(&self.line.outcome).map(|trouble| {
            let most = room.saturating_sub(LEAST_NAME + GAP);
            cut_end(&trouble, most, glyphs.ellipsis)
        });
        let trouble_width = trouble
            .as_deref()
            .map_or(0, |trouble| GAP + Span::raw(trouble).width());
        let name_room = room.saturating_sub(trouble_width);
        let name = text.fit(name_room, glyphs.ellipsis);
        let spare = room.saturating_sub(Span::raw(name.as_str()).width() + GAP);
        let name_style = if self.line.outcome == Outcome::InProgress {
            Style::new().fg(Color::Reset).add_modifier(Modifier::BOLD)
        } else if self.stands_out {
            Style::new().fg(Color::Reset)
        } else {
            Style::new()
        };

        let label = self
            .label
            .filter(|_| trouble.is_none() && spare >= LEAST_LABEL)
            .map(|label| cut_end(label, spare, glyphs.ellipsis));
        let shows_label = label.is_some();
        let beside = match trouble {
            Some(trouble) => Some(Span::styled(trouble, theme::ERROR)),
            None => label
                .or_else(|| fit_folder(text.folder.as_deref()?, spare, glyphs.ellipsis))
                .map(|text| Span::styled(text, quiet)),
        };

        spans.extend([Span::styled(name, name_style), Span::styled(more, quiet)]);
        if let Some(beside) = beside {
            spans.extend([Span::raw(" ".repeat(GAP)), beside]);
        }

        Fitted {
            line: Line::from(spans).style(self.context.ink(Ink::Rest)),
            shows_label,
        }
    }

    /// How long ago the call started, or how long it has run, in the working colour. At most
    /// three cells: ten months up to a year reads `1y`.
    fn age(&self) -> Line<'static> {
        if self.line.outcome == Outcome::InProgress {
            let running = elapsed(self.line.started_at, self.context.now);
            return Line::from(Span::styled(running, Style::new().fg(theme::WORKING)));
        }

        let started_at = UNIX_EPOCH + Duration::from_millis(self.line.started_at);
        let age = match format_age(started_at, self.context.now) {
            age if age == "now" => "<1m".to_owned(),
            age if age.len() > AGE_WIDTH => "1y".to_owned(),
            age => age,
        };

        Line::from(Span::styled(age, self.context.ink(Ink::Quiet)))
    }
}

fn cells(spans: &[Span]) -> usize {
    spans.iter().map(Span::width).sum()
}

/// `folder`, or its longest end cut at a slash behind `ellipsis` that fits `room` columns; `None`
/// when not even its last part does.
pub(super) fn fit_folder(folder: &str, room: usize, ellipsis: &str) -> Option<String> {
    let fits = |text: &String| Span::raw(text.as_str()).width() <= room;
    let shorter = folder
        .match_indices('/')
        .filter(|&(slash, _)| slash > 0)
        .map(|(slash, _)| format!("{ellipsis}{}", &folder[slash..]));

    std::iter::once(folder.to_owned()).chain(shorter).find(fits)
}

/// What `line` names its call by, in at most `width` cells, behind what the call is doing while it
/// runs: `session.rs`, or `editing session.rs`.
pub(super) fn call_title(line: &FeedLine, root: &Path, width: usize, ellipsis: &str) -> String {
    let text = CallText::of(line, root);
    let doing = if line.outcome == Outcome::InProgress {
        format!("{} ", doing(line, text.named))
    } else {
        String::new()
    };
    let name_width = width.saturating_sub(Span::raw(doing.as_str()).width());

    doing + &text.fit(name_width, ellipsis)
}

/// What a running call is doing to what its line names.
fn doing(line: &FeedLine, named: Named) -> &'static str {
    match (named, line.write_kind, line.kind) {
        (Named::Subject, ..) => "committing",
        (Named::Command | Named::Tool, ..) => "running",
        (Named::Path, Some(WriteKind::Created), _) => "creating",
        (Named::Path, Some(WriteKind::Deleted), _) => "deleting",
        (Named::Path, Some(WriteKind::Modified | WriteKind::Moved), _)
        | (Named::Path, None, Kind::Write) => "editing",
        (Named::Path, None, Kind::Read) => "reading",
        (Named::Path, None, Kind::Search) => "searching",
        (Named::Path, None, Kind::Shell | Kind::Git | Kind::Other) => "working on",
    }
}

/// What a line takes its call's name from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Named {
    /// The path's last part.
    Path,
    Command,
    /// A commit's subject, prose that reads from its start.
    Subject,
    Tool,
}

/// What a line's call was about.
#[derive(Debug, PartialEq, Eq)]
struct CallText {
    name: String,
    named: Named,
    /// The folder of the path `name` comes from, relative to the root when under it; `None` for
    /// the root itself.
    folder: Option<String>,
    /// How many paths the call names beyond that one.
    more: usize,
}

impl CallText {
    fn of(line: &FeedLine, root: &Path) -> Self {
        let alone = |source, name| Self {
            name,
            named: source,
            folder: None,
            more: 0,
        };
        if commits(line)
            && trouble(&line.outcome).is_none()
            && let Some(name) = commit_name(line)
        {
            return alone(Named::Subject, name);
        }

        let command = command_name(line);
        let path = shown_paths(line, root)
            .next()
            .map(|path| path.strip_prefix(root).unwrap_or(path));

        match (command, path) {
            (Some(command), _) if names_command(line) => alone(Named::Command, command),
            (_, Some(path)) => Self {
                name: printable(path.file_name().unwrap_or(path.as_os_str())),
                named: Named::Path,
                folder: path
                    .parent()
                    .filter(|folder| !folder.as_os_str().is_empty())
                    .map(|folder| printable(folder.as_os_str())),
                more: if names_command(line) {
                    0
                } else {
                    shown_paths(line, root).count() - 1
                },
            },
            (Some(command), None) => alone(Named::Command, command),
            (None, None) => alone(Named::Tool, printable(OsStr::new(&line.tool))),
        }
    }

    /// The name in at most `room` cells: a subject loses its end, anything else its middle.
    fn fit(&self, room: usize, ellipsis: &str) -> String {
        match self.named {
            Named::Subject => cut_end(&self.name, room, ellipsis),
            Named::Path | Named::Command | Named::Tool => {
                ShownName::new(&self.name, saturate(room), ellipsis).text
            }
        }
    }

    /// ` +2`; empty when the call names no other path.
    fn more_paths(&self) -> String {
        match self.more {
            0 => String::new(),
            more => format!(" +{more}"),
        }
    }
}

fn commits(line: &FeedLine) -> bool {
    line.git_actions.contains(&GitAction::Commit)
}

/// A commit's subject, or `commit 1a2b3c4` when its command does not give one.
fn commit_name(line: &FeedLine) -> Option<String> {
    commit_subject(&line.commands).or_else(|| {
        let sha: String = line.commit.as_deref()?.chars().take(7).collect();
        Some(format!("commit {}", printable(OsStr::new(&sha))))
    })
}

/// The call's commands joined with `&&`, only the `git` and `gh` ones for a git call that ran
/// any; `None` when it ran none.
fn command_name(line: &FeedLine) -> Option<String> {
    let names: Vec<String> = CommandName::all(&line.commands)
        .iter()
        .map(CommandName::whole)
        .collect();
    let git_names: Vec<String> = names
        .iter()
        .filter(|name| matches!(name.split_whitespace().next(), Some("git" | "gh")))
        .cloned()
        .collect();
    let shown = if is_git(line) && !git_names.is_empty() {
        git_names
    } else {
        names
    };

    (!shown.is_empty()).then(|| shown.join(" && "))
}

/// The glyph for what happened: its trouble, else its git action or write, else its kind.
pub(super) fn glyph(line: &FeedLine, glyphs: &Glyphs) -> &'static str {
    match &line.outcome {
        Outcome::Denied { .. } => return glyphs.denied,
        Outcome::Failed { .. } => return glyphs.failed,
        Outcome::InProgress | Outcome::Succeeded | Outcome::Unknown => {}
    }

    if line.git_actions.contains(&GitAction::Push) {
        glyphs.badge(Badge::Pushed)
    } else if commits(line) {
        glyphs.badge(Badge::Committed)
    } else {
        match (line.write_kind, line.kind) {
            (Some(WriteKind::Created), _) => glyphs.badge(Badge::Created),
            (Some(WriteKind::Deleted), _) => glyphs.badge(Badge::Deleted),
            (Some(WriteKind::Modified | WriteKind::Moved), _) => glyphs.badge(Badge::Edited),
            (None, kind) => glyphs.kind(kind),
        }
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

/// Whether the line names its command rather than its path: a command that wrote a known file, such
/// as `git rm`, names the file unless it failed.
fn names_command(line: &FeedLine) -> bool {
    let wrote = line.write_kind.is_some() && trouble(&line.outcome).is_none();

    !line.git_actions.is_empty()
        || match line.kind {
            Kind::Shell | Kind::Git | Kind::Other => !wrote,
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

/// The glyph's style: working while the call runs, error when denied or failed, else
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

/// How many subagents among `lines` are at work.
pub(super) fn active_agents<'a>(
    lines: impl IntoIterator<Item = &'a FeedLine>,
    now: SystemTime,
) -> usize {
    count_active(&subagents(lines, now))
}

fn count_active(subagents: &[Subagent]) -> usize {
    subagents
        .iter()
        .filter(|subagent| subagent.rail.active)
        .count()
}

/// The one subagent at work; `None` when none is, or several.
fn only_at_work<'a, 'b>(subagents: &'b [Subagent<'a>]) -> Option<&'b Subagent<'a>> {
    let mut at_work = subagents.iter().filter(|subagent| subagent.rail.active);

    at_work.next().filter(|_| at_work.next().is_none())
}

/// `3 subagents`; `None` for none.
pub(super) fn agent_count(agents: usize) -> Option<String> {
    match agents {
        0 => None,
        1 => Some("1 subagent".to_owned()),
        _ => Some(format!("{agents} subagents")),
    }
}

/// The label of a subagent's line: its type, else `subagent`.
pub(super) fn subagent_label(line: &FeedLine) -> String {
    agent_type(line).unwrap_or_else(|| UNTYPED.to_owned())
}

fn agent_type(line: &FeedLine) -> Option<String> {
    let agent_type = line.agent_type.as_deref()?;
    Some(printable(OsStr::new(agent_type)))
}

/// A subagent with calls in the feed, and the rail they sit on.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Subagent<'a> {
    id: &'a str,
    /// Printable; `None` when it is unknown.
    agent_type: Option<String>,
    rail: Rail,
}

/// How long after its newest call a subagent still counts as active.
const ACTIVE_FOR: Duration = Duration::from_secs(60);

/// The feed's subagents in the order they first called; active while one has a call in progress or
/// called within the last minute.
// ponytail: "active" is a 60 s heuristic, as no child-session lifecycle event reaches the
// store, and like every age it refreshes only when something redraws, since no timer ticks
// while idle; use a lifecycle event once the adapter reports one.
fn subagents<'a>(
    lines: impl IntoIterator<Item = &'a FeedLine>,
    now: SystemTime,
) -> Vec<Subagent<'a>> {
    let mut subagents: Vec<Subagent> = Vec::new();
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
                subagent.rail.last = index;
                subagent.rail.active |= active;
            }
            None => subagents.push(Subagent {
                id,
                agent_type: agent_type(line),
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};
    use std::sync::LazyLock;

    use agent_filetree::theme::{self, GlyphSet, Ground, Ink, Shades};
    use agent_filetree_core::{Activity, Agent, Badge, GitAction, Kind, Phase, Store, WriteKind};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::style::{Color, Modifier, Style};

    use super::{CallText, FeedView, LineContext, Rail, Subagent, last_git_call, subagents};
    use crate::app::{ActivitySection, CursorState, FeedFilter};
    use crate::test_fs::{self, ROOT};
    use crate::ui::tests::{row_text, van_helsing_shades};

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

    /// Where a feed that holds the keys is scrolled to, and its cursor.
    #[derive(Debug, Clone, Copy)]
    struct FeedCursor {
        offset: usize,
        cursor: usize,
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
        let view = view(set, store);
        let view = match cursor {
            Some(FeedCursor { offset, cursor }) => FeedView {
                offset,
                is_active: true,
                cursor: Some(cursor),
                ..view
            },
            None => FeedView {
                offset: newest_offset(&view, size.1),
                ..view
            },
        };

        draw_view(view, size)
    }

    /// The first line on screen of a feed `height` rows tall that shows its newest.
    fn newest_offset(view: &FeedView<'_>, height: u16) -> usize {
        let len = view
            .family
            .map_or(0, |family| view.filter.shown_lines(&family.feed).count());

        (len + 1).saturating_sub(usize::from(height))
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
                shades: Shades::default(),
                now: test_fs::now(),
            },
            offset: 0,
            is_active: false,
            cursor: None,
            hovered: None,
            is_rule_lit: false,
            cursor_state: CursorState::Keys,
        }
    }

    fn draw_view(view: FeedView<'_>, (width, height): (u16, u16)) -> Terminal<TestBackend> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| frame.render_widget(view, frame.area()))
            .unwrap();
        terminal
    }

    #[test]
    fn the_name_under_the_pointer_or_the_focused_cursor_is_bright() {
        let store = folded(&every_call());
        let shades = van_helsing_shades();
        let name_colour = |hovered, cursor, cursor_state| {
            let view = view(GlyphSet::Text, &store);
            let view = FeedView {
                context: LineContext {
                    shades,
                    ..view.context
                },
                hovered,
                cursor,
                cursor_state,
                ..view
            };
            // Under the rule, past the glyph and its blank.
            draw_view(view, (60, 20)).backend().buffer()[(2, 1)].fg
        };
        let grey_on = |ground| {
            let style = shades.on(ground, shades.ink(Ink::Rest));
            style.and_then(|style| style.fg).unwrap()
        };
        let bright = Color::Rgb(0xf8, 0xf8, 0xf2);

        assert_eq!(name_colour(Some(0), None, CursorState::Keys), bright);
        assert_eq!(name_colour(None, Some(0), CursorState::Keys), bright);
        assert_eq!(
            name_colour(None, Some(0), CursorState::Away),
            grey_on(Ground::Hover)
        );
        assert_eq!(
            name_colour(None, None, CursorState::Keys),
            shades.ink(Ink::Rest)
        );
    }

    fn render(calls: &[Activity], width: u16, height: u16) -> Terminal<TestBackend> {
        draw(&folded(calls), None, width, height)
    }

    /// A call of every kind and with every end, a minute apart, the first 16 minutes old.
    fn every_call() -> Vec<Activity> {
        let ok = Phase::Succeeded;
        let wrote = |id, kind, path| Activity {
            write_kind: Some(kind),
            paths: at(path),
            ..call(id, Kind::Write, ok)
        };
        let ran = |id, kind, command: &str| Activity {
            commands: vec![command.into()],
            ..call(id, kind, ok)
        };

        let mut calls = [
            Activity {
                paths: at("README.md"),
                ..call("1", Kind::Read, ok)
            },
            wrote("2", WriteKind::Modified, "src/app.rs"),
            wrote("3", WriteKind::Created, "src/new.rs"),
            wrote("4", WriteKind::Deleted, "src/old.rs"),
            Activity {
                paths: at("crates"),
                ..call("5", Kind::Search, ok)
            },
            ran("6", Kind::Shell, "cargo test -p core"),
            ran("7", Kind::Git, "git status"),
            Activity {
                git_action: Some(GitAction::Commit),
                paths: [at("src/app.rs"), at("src/new.rs")].concat(),
                ..ran("8", Kind::Git, "git commit -m wip")
            },
            push("9", ok),
            denied(),
            Activity {
                phase: Phase::Failed,
                error: Some("exit status 101\nmore".into()),
                ..ran("11", Kind::Shell, "cargo build")
            },
            call("12", Kind::Other, ok),
        ];
        for (activity, minutes) in calls.iter_mut().zip(0u64..) {
            activity.at = AT + 60_000 * minutes;
        }

        calls.into()
    }

    fn denied() -> Activity {
        let mut denied = call("10", Kind::Write, Phase::Denied);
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
    fn a_line_says_what_happened_and_to_what() {
        let rows = drawn(&every_call(), None, (34, 13));

        assert_eq!(
            rows,
            [
                row("R README.md", "16m"),
                row("E app.rs  src", "15m"),
                row("N new.rs  src", "14m"),
                row("D old.rs  src", "13m"),
                row("? crates", "12m"),
                row("$ cargo test -p core", "11m"),
                row("@ git status", "10m"),
                row("C wip", "9m"),
                row("P git push", "8m"),
                row("! .env  denied", "7m"),
                row("x cargo build  exit 101", "6m"),
                row("* tool", "5m"),
            ]
        );
    }

    #[test]
    fn only_trouble_and_what_the_agent_touched_are_coloured() {
        let quiet = Shades::default().ink(Ink::Quiet);
        let [red, plain] = [theme::ERROR.fg.unwrap(), Color::Reset];
        let terminal = render(&every_call(), 34, 13);
        let buffer = terminal.backend().buffer();

        for (y, glyph, side) in [
            (2, theme::badge_color(Badge::Edited), Some((10, quiet))),
            (3, theme::badge_color(Badge::Created), Some((10, quiet))),
            (4, theme::badge_color(Badge::Deleted), Some((10, quiet))),
            (6, plain, None),
            (8, plain, None),
            (10, red, Some((8, red))),
            (11, red, Some((15, red))),
        ] {
            let colour = |x| buffer[(x, y)].fg;
            assert_eq!(
                [colour(0), colour(2), colour(33)],
                [glyph, plain, quiet],
                "{y}"
            );
            if let Some((x, expected)) = side {
                assert_eq!(colour(x), expected, "{y}");
            }
        }
    }

    #[test]
    fn a_finished_calls_name_and_plain_glyph_rest_while_a_running_ones_stands_out() {
        let shell = |id, phase| Activity {
            commands: vec!["cargo test".into()],
            at: ago(7),
            ..call(id, Kind::Shell, phase)
        };
        let store = folded(&[shell("1", Phase::Succeeded), shell("2", Phase::Started)]);
        let view = view(GlyphSet::Text, &store);
        let shades = van_helsing_shades();

        let terminal = draw_view(
            FeedView {
                context: LineContext {
                    shades,
                    ..view.context
                },
                ..view
            },
            (34, 3),
        );

        let buffer = terminal.backend().buffer();
        let rest = shades.ink(Ink::Rest);
        assert_eq!([0, 2].map(|x| buffer[(x, 1)].fg), [rest; 2]);
        assert_eq!(buffer[(2, 2)].fg, Color::Reset);
    }

    #[test]
    fn a_running_line_is_bold_and_counts_its_seconds_in_the_working_colour() {
        let edit = Activity {
            phase: Phase::Started,
            at: ago(7),
            ..edit_of("src/app.rs", 0)
        };
        let shell = Activity {
            commands: vec!["cargo test".into()],
            at: ago(130),
            ..call("2", Kind::Shell, Phase::Started)
        };

        let terminal = render(&[edit, shell], 34, 3);

        let buffer = terminal.backend().buffer();
        assert_eq!(row_text(&terminal, 1), row("E app.rs  src", "7s"));
        assert_eq!(row_text(&terminal, 2), row("$ cargo test", "2m"));
        for y in [1, 2] {
            assert_eq!([0, 32, 33].map(|x| buffer[(x, y)].fg), [theme::WORKING; 3]);
            assert!(buffer[(2, y)].modifier.contains(Modifier::BOLD));
        }
        assert!(!buffer[(10, 1)].modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn a_cut_off_calls_glyph_takes_the_badge_its_line_kept() {
        let mut edit = call("1", Kind::Write, Phase::Started);
        edit.agent = Agent::ClaudeCode;
        edit.paths = at("src/app.rs");
        let mut after_gap = folded(&[edit.clone()]);
        after_gap.events_lost(edit.agent);
        let mut after_turn_end = folded(&[edit]);
        after_turn_end.turn_ended("ses_a", AT);

        let glyph_color = |store| draw(store, None, 64, 2).backend().buffer()[(0, 1)].fg;

        assert_eq!(glyph_color(&after_gap), theme::badge_color(Badge::Edited));
        assert_eq!(glyph_color(&after_turn_end), Color::Reset);
    }

    #[test]
    fn a_shell_command_that_deleted_a_file_draws_as_a_deletion() {
        let terminal = render(&shell_deletion(), 34, 2);

        let glyph = &terminal.backend().buffer()[(0, 1)];
        assert_eq!(
            glyph.symbol(),
            GlyphSet::Text.glyphs().badge(Badge::Deleted)
        );
        assert_eq!(glyph.fg, theme::badge_color(Badge::Deleted));
        assert_eq!(row_text(&terminal, 1), row("D foo", "16m"));
    }

    #[test]
    fn a_failed_shell_write_names_its_command() {
        let [ran, effect] = shell_deletion();
        let failed = Activity {
            phase: Phase::Failed,
            ..effect
        };

        assert_eq!(
            drawn(&[ran, failed], None, (34, 2)),
            [row("x rm foo  failed", "16m")]
        );
    }

    #[test]
    fn trouble_keeps_its_room_and_the_name_gives_way() {
        let guarded = Activity {
            phase: Phase::Denied,
            reason: Some(GUARD_REASON.into()),
            ..edit_of("src/secret/key.pem", 60)
        };
        let failed = |error: &str| Activity {
            phase: Phase::Failed,
            error: Some(error.into()),
            commands: vec!["cargo test -p orbit-api --test auth".into()],
            at: ago(60),
            ..call("run", Kind::Shell, Phase::Failed)
        };
        for (activity, width, expected) in [
            (guarded, 34, "! key.pem  guarded"),
            (
                failed("exit code 101"),
                34,
                "x cargo tes~est auth  exit 101",
            ),
            (failed("exit code 101"), 28, "x cargo ~ auth  exit 101"),
            (
                failed("No such file or directory"),
                34,
                "x cargo~ auth  No such file or",
            ),
            (
                failed("No such file or directory"),
                28,
                "x carg~uth  No such fil~",
            ),
            (failed(""), 34, "x cargo test~test auth  failed"),
        ] {
            let rows = drawn(&[activity], None, (width, 2));

            let cells = usize::from(width) - 3;
            assert_eq!(rows, [format!("{expected:<cells$}{:>3}", "1m")], "{width}");
        }
    }

    #[test]
    fn a_folder_is_cut_at_a_slash_and_never_shortens_the_name() {
        let edit = edit_of("crates/api/src/auth/session.rs", 60);
        for (width, expected) in [
            (37, "E session.rs  crates/api/src/auth"),
            (36, "E session.rs  ~/api/src/auth"),
            (32, "E session.rs  ~/api/src/auth"),
            (31, "E session.rs  ~/src/auth"),
            (28, "E session.rs  ~/src/auth"),
            (27, "E session.rs  ~/auth"),
            (24, "E session.rs  ~/auth"),
            (23, "E session.rs"),
            (16, "E session.rs"),
            (15, "E sess~n.rs"),
        ] {
            let rows = drawn(std::slice::from_ref(&edit), None, (width, 2));

            let cells = usize::from(width) - 3;
            assert_eq!(rows, [format!("{expected:<cells$}{:>3}", "1m")], "{width}");
        }
    }

    #[test]
    fn a_line_in_a_pane_of_any_width_draws_without_panicking() {
        for width in 1..20 {
            for height in 1..4 {
                render(&every_call(), width, height);
            }
        }
    }

    #[test]
    fn a_file_outside_the_root_shows_where_it_is() {
        let edit = edit_of("/home/me/.config/tool/config.toml", 60);

        let rows = drawn(&[edit], None, (48, 2));

        assert_eq!(
            rows[0].trim_end_matches(" 1m").trim_end(),
            "E config.toml  /home/me/.config/tool"
        );
    }

    #[test]
    fn a_long_commit_subject_keeps_its_start() {
        let commit = Activity {
            git_action: Some(GitAction::Commit),
            at: ago(60),
            ..git(
                "1",
                Phase::Succeeded,
                &["git commit -m 'Document the refresh window'"],
            )
        };

        assert_eq!(
            drawn(&[commit], None, (28, 2)),
            [format!("{:<25}{:>3}", "C Document the refresh ~", "1m")]
        );
    }

    #[test]
    fn more_paths_follow_the_name() {
        let edit = Activity {
            paths: [at("src/a.rs"), at("src/b.rs"), at("c.rs")].concat(),
            ..edit_of("patch", 60)
        };

        assert_eq!(drawn(&[edit], None, (34, 2)), [row("E a.rs +2  src", "1m")]);
    }

    #[test]
    fn a_commit_shows_its_subject_else_its_sha_and_a_refused_one_its_command() {
        let commit = |id, command: &str, sha: Option<&str>, phase| Activity {
            git_action: Some(GitAction::Commit),
            commit: sha.map(Into::into),
            at: ago(60),
            ..git(id, phase, &["git add -A", command])
        };
        let calls = [
            commit(
                "1",
                "git commit -m 'fix: hold a lock'",
                Some("1a2b3c4d5e"),
                Phase::Succeeded,
            ),
            commit("2", "git commit", Some("1a2b3c4d5e"), Phase::Succeeded),
            commit("3", "git commit", None, Phase::Succeeded),
            commit("4", "git commit -m no", None, Phase::Failed),
        ];

        assert_eq!(
            drawn(&calls, None, (48, 5)).map_trimmed(),
            [
                "C fix: hold a lock",
                "C commit 1a2b3c4",
                "C git add -A && git commit",
                "x git add -A && git commit -m no  failed",
            ]
        );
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
        let view = view(GlyphSet::Text, &store);

        let terminal = draw_view(
            FeedView {
                is_active: true,
                cursor: Some(0),
                context: LineContext {
                    shades: van_helsing_shades(),
                    ..view.context
                },
                cursor_state: CursorState::Keys,
                ..view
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
    fn the_rule_says_when_older_activity_was_not_loaded_above_the_first_line() {
        let calls = [
            opencode_read("ses_a", "a.rs", 600),
            opencode_read("ses_a", "b.rs", 540),
        ];
        let mut store = folded(&calls);
        store.mark_truncated("ses_a");

        let rule = |height| row_text(&draw(&store, None, 40, height), 0);

        assert_eq!(rule(3), "------------ older activity not loaded -");
        assert_eq!(rule(2), "-".repeat(40));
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
    fn a_subagent_has_the_type_its_calls_name_and_is_active_for_a_minute() {
        let mut calls = reads_by("ses_explore", Some("explore"), 3, ago(10));
        calls.extend(reads_by("ses_general", None, 2, ago(120)));
        let mut own = call("own", Kind::Read, Phase::Succeeded);
        own.paths = at("README.md");
        calls.push(own);
        let store = folded(&calls);

        let found = subagents(&store.family("ses_a").unwrap().feed, test_fs::now());

        assert_eq!(
            found,
            [
                Subagent {
                    id: "ses_explore",
                    agent_type: Some("explore".into()),
                    rail: Rail {
                        first: 0,
                        last: 2,
                        active: true,
                    },
                },
                Subagent {
                    id: "ses_general",
                    agent_type: None,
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

        let found = subagents(&store.family("ses_a").unwrap().feed, test_fs::now());

        assert!(found[0].rail.active);
    }

    #[test]
    fn the_rule_tells_only_of_the_subagents_at_work() {
        let rule = |ages: &[(&str, u64)]| {
            let calls: Vec<Activity> = ages
                .iter()
                .map(|&(id, secs)| claude_read(id, id, secs))
                .collect();
            row_text(&render(&calls, 34, 3), 0)
        };

        assert_eq!(rule(&[("a1", 300)]), "-".repeat(34));
        assert_eq!(
            rule(&[("a1", 5), ("b2", 300)]),
            format!("{} explore -", "-".repeat(24))
        );
        assert_eq!(
            rule(&[("a1", 5), ("b2", 6)]),
            format!("{} 2 subagents -", "-".repeat(20))
        );
    }

    #[test]
    fn the_only_subagent_at_work_gives_the_rule_its_type_and_its_lines_their_folders() {
        let read = |id: &str, agent_type: Option<&str>, secs| Activity {
            call_id: id.into(),
            agent_type: agent_type.map(Into::into),
            ..claude_read(id, "src/a.rs", secs)
        };
        let long = "a-reviewer-of-every-line-in-a-change";
        for (calls, expected) in [
            (
                vec![read("a1", Some("general-purpose"), 5)],
                ["---------------- general-purpose -", ", R a.rs  src"],
            ),
            (
                vec![read("a1", Some(long), 5)],
                ["- a-reviewer-of-every-line-in-a~ -", ", R a.rs  src"],
            ),
            (
                vec![read("a1", None, 5)],
                ["--------------------- 1 subagent -", ", R a.rs  src"],
            ),
            (
                vec![read("a1", Some("explore"), 5), read("b2", Some("plan"), 5)],
                ["-------------------- 2 subagents -", ", R a.rs  explore"],
            ),
            (
                vec![
                    read("b2", Some("plan"), 300),
                    read("a1", Some("explore"), 5),
                ],
                ["------------------------ explore -", ", R a.rs  plan"],
            ),
        ] {
            let terminal = render(&calls, 34, 3);

            let line = row_text(&terminal, 1);
            let line = line[..line.len() - 3].trim_end();
            assert_eq!([row_text(&terminal, 0).as_str(), line], expected);
        }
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

    /// A line 34 columns wide: `call` at its start and `age` at its end.
    fn row(call: &str, age: &str) -> String {
        format!("{call:<31}{age:>3}")
    }

    /// Drawn rows without their ages and the blanks before them.
    trait Trimmed {
        fn map_trimmed(self) -> Vec<String>;
    }

    impl Trimmed for Vec<String> {
        fn map_trimmed(self) -> Vec<String> {
            self.iter()
                .map(|row| row[..row.len() - 3].trim_end().to_owned())
                .collect()
        }
    }

    /// The feed's lines as drawn in Text glyphs, without the rule.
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
            opencode_read("ses_b", "d.rs", 420),
        ]);

        for set in [GlyphSet::Nerd, GlyphSet::Plain, GlyphSet::Text] {
            let terminal = draw_in(set, &store, None, (64, 5));

            let buffer = terminal.backend().buffer();
            let glyphs = set.glyphs();
            assert_eq!(
                [1, 2, 3, 4].map(|y| buffer[(0, y)].symbol()),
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
            [1, 2].map(|row: usize| rows[row].chars().next().unwrap())
        };

        assert_eq!(rail_below(59), ['|', '|']);
        assert_eq!(rail_below(60), [' ', ' ']);
    }

    #[test]
    fn a_label_shows_once_on_its_subagents_first_line_on_screen_with_room_for_it() {
        let calls = [
            claude_read("a1", "a.rs", 600),
            opencode_read("ses_a", "b.rs", 540),
            claude_read("a1", "c.rs", 480),
            claude_read("a1", "a-name-too-long-to-leave-room.rs", 420),
            claude_read("a1", "e.rs", 360),
        ];
        let labelled = |cursor, height| -> Vec<bool> {
            drawn(&calls, cursor, (34, height))
                .iter()
                .map(|row| row.contains("  explore"))
                .collect()
        };
        let scrolled = FeedCursor {
            offset: 1,
            cursor: 3,
        };

        assert_eq!(labelled(None, 6), [true, false, false, false, false]);
        assert_eq!(labelled(Some(scrolled), 4), [false, true, false]);
        assert_eq!(labelled(None, 3), [false, true]);
    }

    #[test]
    fn the_gutter_shows_only_with_a_subagents_line_on_screen() {
        let calls = [
            claude_read("a1", "a.rs", 600),
            opencode_read("ses_a", "b.rs", 540),
            opencode_read("ses_a", "c.rs", 480),
        ];

        assert_eq!(
            drawn(&calls, None, (34, 4)).map_trimmed(),
            [", R a.rs  explore", "  R b.rs", "  R c.rs"]
        );
        assert_eq!(
            drawn(&calls, None, (34, 3)).map_trimmed(),
            ["R b.rs", "R c.rs"]
        );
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

        let rows = drawn(&calls, None, (64, 9)).map_trimmed();

        assert_eq!(rows[2], "| | , R 2.rs  type-y");
        assert_eq!(rows[3], "| | , R 3.rs  type-z");
    }

    #[test]
    fn a_label_is_cut_to_its_room_and_left_out_under_six_cells() {
        let read = |path| Activity {
            agent_type: Some("general-purpose".into()),
            ..claude_read("a1", path, 600)
        };
        for (path, expected) in [
            ("src/a.rs", ", R a.rs  general-purpose"),
            ("src/a-name-of-eight.rs", ", R a-name-of-eight.rs  gener~"),
            ("src/a-name-of-nines2.rs", ", R a-name-of-nines2.rs  src"),
        ] {
            assert_eq!(drawn(&[read(path)], None, (34, 2)), [row(expected, "10m")]);
        }
    }

    #[test]
    fn a_call_cut_off_by_its_turns_end_stays_on_its_rail() {
        let mut cut_off = claude_read("a1", "a.rs", 600);
        cut_off.phase = Phase::Started;
        let mut store = folded(&[claude_read("a1", "b.rs", 660), cut_off]);
        store.turn_ended("ses_a", ago(540));

        let text = draw(&store, None, 64, 3).backend().to_string();

        assert!(text.contains("` R a.rs"), "{text}");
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

        assert!(rows[0].ends_with(" 16m"), "{}", rows[0]);
        assert!(rows[1].ends_with(" 10m"), "{}", rows[1]);
    }

    #[test]
    fn every_age_takes_three_cells() {
        const DAY: u64 = 24 * 60 * 60;

        for (secs, age) in [
            (0, "<1m"),
            (59, "<1m"),
            (60, " 1m"),
            (299 * DAY, "9mo"),
            (300 * DAY, " 1y"),
            (330 * DAY, " 1y"),
            (364 * DAY, " 1y"),
            (365 * DAY, " 1y"),
        ] {
            let rows = drawn(&[opencode_read("ses_a", "a.rs", secs)], None, (34, 2));

            assert_eq!(rows, [row("R a.rs", age.trim_start())]);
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
        let mut store = folded(&[Activity {
            agent: Agent::ClaudeCode,
            ..git("1", Phase::Started, &["git push"])
        }]);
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
    fn a_git_calls_name_keeps_only_its_git_and_gh_sub_commands() {
        let ran = |kind| Activity {
            kind,
            ..git(
                "1",
                Phase::Succeeded,
                &["cd crates", "make x > log", "git add -A", "gh pr view"],
            )
        };

        assert_eq!(name_of(&ran(Kind::Git)), "git add -A && gh pr view");
        assert_eq!(
            name_of(&ran(Kind::Shell)),
            "make x && git add -A && gh pr view"
        );
    }

    /// What the feed calls `activity`'s line.
    fn name_of(activity: &Activity) -> String {
        let store = folded(std::slice::from_ref(activity));

        CallText::of(&store.family("ses_a").unwrap().feed[0], Path::new(ROOT)).name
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

        assert_eq!(name_of(&scoped), "crates");
        assert_eq!(name_of(&whole), "tool");
        assert_eq!(
            drawn(&[whole, found], None, (34, 2)),
            [row("? README.md +1", "16m")]
        );
    }

    #[test]
    fn a_scoped_search_names_its_folder_and_counts_what_it_found() {
        let mut started = call("1", Kind::Search, Phase::Started);
        started.paths = at("crates");
        let mut found = call("1", Kind::Search, Phase::Succeeded);
        found.paths = [at("crates/a.rs"), at("crates/b.rs")].concat();

        assert_eq!(
            drawn(&[started, found], None, (34, 2)),
            [row("? crates +2", "16m")]
        );
    }

    #[test]
    fn a_search_above_the_root_names_what_it_found() {
        let mut searched = call("1", Kind::Search, Phase::Succeeded);
        searched.paths = vec![PathBuf::from(ROOT), Path::new(ROOT).join("crates/a.rs")];

        let store = folded(&[searched]);
        let line = &store.family("ses_a").unwrap().feed[0];

        let text = CallText::of(line, &Path::new(ROOT).join("crates"));
        assert_eq!((text.name.as_str(), text.folder), ("a.rs", None));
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
    fn every_glyph_set_marks_an_outside_edit_before_its_name() {
        let store = folded(&[edit_of("/tmp/notes.md", 60)]);

        for (set, mark) in [
            (GlyphSet::Nerd, "\u{f08e}"),
            (GlyphSet::Plain, "\u{2197}"),
            (GlyphSet::Text, "!"),
        ] {
            let terminal = draw_outside(set, &store, false, (64, 2));

            let text = terminal.backend().to_string();
            assert!(text.contains(&format!("{mark} notes.md  /tmp")), "{text}");
        }
    }

    #[test]
    fn a_denied_outside_edits_mark_is_plain_and_its_glyph_red() {
        let store = folded(&[Activity {
            phase: Phase::Denied,
            ..edit_of("/tmp/notes.md", 60)
        }]);

        let terminal = draw_outside(GlyphSet::Text, &store, false, (34, 2));

        let buffer = terminal.backend().buffer();
        assert_eq!(row_text(&terminal, 1), row("! ! notes.md  denied", "1m"));
        assert_eq!(
            [0, 2].map(|x| buffer[(x, 1)].fg),
            [theme::ERROR.fg.unwrap(), Color::Reset]
        );
    }

    #[test]
    fn a_marks_cells_come_out_of_its_names_room() {
        let store = folded(&[edit_of("/tmp/notes.md", 60)]);

        let row = |width| {
            let terminal = draw_outside(GlyphSet::Text, &store, false, (width, 2));
            row_text(&terminal, 1)
        };

        assert_eq!(row(16), "E ! notes.md  1m");
        assert_eq!(row(15), "E ! not~.md  1m");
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
    fn a_narrow_rule_drops_the_older_note_then_the_agents_and_keeps_the_hidden_count() {
        let mut calls = reads_by("ses_explore", Some("explore"), 3, ago(5));
        calls.push(edit_of("/tmp/notes.md", 60));
        let mut store = folded(&calls);
        store.mark_truncated("ses_a");
        let rule = |width| row_text(&draw_outside(GlyphSet::Text, &store, true, (width, 6)), 0);

        assert_eq!(
            rule(64),
            "-- older activity not loaded - explore - 1 outside edit hidden -"
        );
        assert_eq!(
            rule(60),
            format!("{} explore - 1 outside edit hidden -", "-".repeat(26))
        );
        assert_eq!(rule(35), "- explore - 1 outside edit hidden -");
        assert_eq!(rule(34), "---------- 1 outside edit hidden -");
        assert_eq!(rule(20), "-".repeat(20));
    }

    #[test]
    fn hidden_edits_leave_the_subagents_rails() {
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

        let buffer = terminal.backend().buffer();
        assert_eq!([1, 2].map(|y| buffer[(0, y)].symbol()), [" ", ","]);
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
