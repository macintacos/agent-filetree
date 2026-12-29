//! The footer's corner: an icon that opens and closes the activity, and beside it what the agent
//! is doing, or where the file it works on is.

use std::ffi::OsStr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agent_filetree::theme::{self, Glyphs, Ink};
use agent_filetree_core::{Agent, FeedLine, Kind, Outcome};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span};

use super::command::CommandName;
use super::{feed, ground, help, join, pointer, printable, raise_text, saturate};
use crate::app::{
    AgentState, App, CornerIcon, CornerRest, GO_TO_AGENT_FILE, LONG_CALL, NEXT_CHANGED,
    TOGGLE_FEED, Target, signs,
};

/// The blank cells between the words and the icon, and between two signs: an icon can be drawn wider
/// than its cell, so one blank would let two touch.
const GAP: u16 = 2;

/// Draws the corner at the right end of `area`, in its longest words that fit, or what a click
/// does while the pointer is on it. Its target covers whichever of the two is wider, so it stays
/// under a resting pointer, or only the icon beside words with a click of their own; a palette
/// takes the clicks on both, and the keys sheet the words' place.
pub(super) fn draw(frame: &mut Frame, app: &mut App, area: Rect, now: SystemTime) {
    if area.is_empty() {
        return;
    }
    let room = area.width - 1;
    let words_room = room.saturating_sub(GAP);
    let mut corner = Corner::of(app, words_room, now);
    if let Some(line) = help::footer(app) {
        corner.signs.clear();
        corner.subject.clear();
        corner.forms = vec![line];
    }
    let Corner {
        signs,
        forms,
        subject,
        words_target,
        icon,
    } = corner;

    let (signs, words) = fitting(signs, forms, words_room);
    let words_width = cells_before_icon(&signs, &words);
    let hint = longest(hints(app), room);
    if !app.is_palette_open() {
        let width = if let Some(target) = words_target {
            let words_cells = Rect {
                width: words_width.saturating_sub(GAP),
                ..right_end(area, 1 + words_width)
            };
            app.place_target(words_cells, target);
            1
        } else {
            1 + words_width.max(saturate(hint.width()))
        };
        app.place_target(right_end(area, width), Target::Corner);
    }

    if app.is_hovered(Target::Corner) {
        let cells = right_end(area, 1 + saturate(hint.width()));
        let icons = &app.glyphs().corner;
        let mut hint = hint;
        hint.push_span(Span::raw(if app.is_feed_shown() {
            icons.open
        } else {
            icons.closed
        }));
        frame.render_widget(hint, cells);
        let ground = app.control_ground(Target::Corner);
        ground::lay_control(frame.buffer_mut(), cells, &app.shades(), ground);
    } else {
        let icons = placed(&signs, icon, saturate(words.width()));
        let rest = CornerRest {
            pane_width: frame.area().width,
            icons: icons.iter().map(|(icon, _)| icon.clone()).collect(),
            subject,
        };
        let drawn = app.settle_corner(rest, now);

        // Oldest first, then the words, so that a sign slides out from behind what is new.
        for (at, (_, glyph)) in drawn.icons.into_iter().zip(icons) {
            let cell = right_end(area, 1 + at.from_end);
            if at.from_end < area.width {
                let span = glyph.fg(at.colour);
                frame.render_widget(span, Rect { width: 1, ..cell });
            }
        }
        let cells = Rect {
            width: saturate(words.width()),
            ..right_end(area, 1 + GAP + saturate(words.width()))
        };
        frame.render_widget(words, cells);
        raise_text(frame.buffer_mut(), &app.shades(), cells, drawn.words_up);
        ground::raise_control(frame, app, right_end(area, 1));
    }
}

/// The cells the corner takes at rest where a row leaves it `room`: its icon, and the words that
/// fit beside it.
pub(super) fn width(app: &App, room: u16, now: SystemTime) -> u16 {
    let words_room = room.saturating_sub(1 + GAP);
    let corner = Corner::of(app, words_room, now);
    let (signs, words) = fitting(corner.signs, corner.forms, words_room);

    1 + cells_before_icon(&signs, &words)
}

/// The cells `signs` and `words` take beside the icon, the blank ones between them included.
fn cells_before_icon(signs: &[Sign], words: &Line) -> u16 {
    match strip_width(signs, words) + saturate(words.width()) {
        0 => 0,
        width => width + GAP,
    }
}

/// The cells `signs` take before `words`, the blank ones after each included.
fn strip_width(signs: &[Sign], words: &Line) -> u16 {
    let after_last = u16::from(words.width() > 0);

    match saturate(signs.len()) {
        0 => 0,
        count => count + (count - 1) * GAP + after_last,
    }
}

/// `signs`, then `icon`, each with where it rests beside words that take `words_width` cells.
fn placed(
    signs: &[Sign],
    icon: Span<'static>,
    words_width: u16,
) -> Vec<(CornerIcon, Span<'static>)> {
    let beside_icon = 1 + GAP;
    let newest = match words_width {
        0 => beside_icon,
        width => beside_icon + width + 1,
    };
    let places = (0..signs.len())
        .rev()
        .map(|later| newest + saturate(later) * (1 + GAP));
    let of_calls = signs.iter().zip(places).map(|(sign, from_end)| {
        let call_id = Some(sign.call_id.clone());
        (call_id, from_end, sign.icon.clone())
    });

    of_calls
        .chain([(None, 0, icon)])
        .map(|(call_id, from_end, glyph)| {
            let colour = glyph.style.fg.unwrap_or_default();
            let icon = CornerIcon {
                call_id,
                from_end,
                colour,
            };
            (icon, glyph)
        })
        .collect()
}

/// `signs` and the longest of `forms` that fit `room` together, else the longest that fits alone.
fn fitting(signs: Vec<Sign>, forms: Vec<Line<'static>>, room: u16) -> (Vec<Sign>, Line<'static>) {
    let beside_signs = forms
        .iter()
        .find(|form| strip_width(&signs, form) + saturate(form.width()) <= room);

    match beside_signs.cloned() {
        Some(form) => (signs, form),
        None => (Vec::new(), longest(forms, room)),
    }
}

/// The last `width` cells of `area`.
fn right_end(area: Rect, width: u16) -> Rect {
    let width = width.min(area.width);
    Rect {
        x: area.right() - width,
        width,
        ..area
    }
}

/// The first of `forms`, longest first, that fits `room`; blank when none does.
fn longest(forms: Vec<Line<'static>>, room: u16) -> Line<'static> {
    forms
        .into_iter()
        .find(|form| form.width() <= usize::from(room))
        .unwrap_or_default()
}

/// What a click on the corner does and its key, ending in the blank before the icon.
fn hints(app: &App) -> Vec<Line<'static>> {
    let effect = if app.is_feed_shown() { "hide" } else { "show" };
    let words = [format!(" {effect} activity "), " activity ".to_owned()];
    let key = app.key_for(&TOGGLE_FEED).map(|key| format!("{key} "));
    let quiet = Style::new().fg(app.shades().ink(Ink::Quiet));

    let mut hints: Vec<Line> = words
        .into_iter()
        .map(|words| {
            let mut hint = Line::raw(words);
            hint.extend(key.clone().map(|key| Span::styled(key, quiet)));
            hint
        })
        .collect();
    hints.extend(key.map(|key| Line::styled(format!(" {key}"), quiet)));

    hints
}

/// What the corner says at rest.
#[derive(Debug)]
struct Corner {
    /// The turn's newest calls, oldest first.
    signs: Vec<Sign>,
    /// Its words, from their longest form to their shortest.
    forms: Vec<Line<'static>>,
    /// What the words are about: a call's id, else the words.
    subject: String,
    /// What the words are to a click, when that is not what the icon is.
    words_target: Option<Target>,
    icon: Span<'static>,
}

/// What stands for a call.
#[derive(Debug)]
struct Sign {
    call_id: String,
    /// One cell wide.
    icon: Span<'static>,
}

impl Corner {
    /// The corner at `now`, whose words have `room` cells.
    fn of(app: &App, room: u16, now: SystemTime) -> Self {
        let room = usize::from(room);
        if app.is_feed_shown() {
            return Self {
                signs: Vec::new(),
                forms: Vec::new(),
                subject: String::new(),
                words_target: None,
                icon: Span::raw(app.glyphs().corner.open),
            };
        }

        let state = app.agent_state(now);
        let pointer = match state {
            AgentState::Waiting(_)
            | AgentState::Exited(_)
            | AgentState::ServiceDown
            | AgentState::Reconnecting
            | AgentState::Stopped(_)
            | AgentState::Finished { .. } => None,
            AgentState::Running(_)
            | AgentState::Working
            | AgentState::Ready { .. }
            | AgentState::Idle => pointer::line(app, room, now),
        };
        let (forms, icon) = said(app, state, room, now);
        let words_target = match state {
            _ if pointer.is_some() => Some(Target::Key(&GO_TO_AGENT_FILE)),
            AgentState::Finished { .. } => Some(Target::Key(&NEXT_CHANGED)),
            AgentState::Running(line) | AgentState::Stopped(line) => {
                app.feed_line_of(&line.call_id).map(Target::CornerCall)
            }
            _ => None,
        };

        let (signs, forms) = match pointer {
            Some(line) => (Vec::new(), vec![line]),
            None => (recent_signs(app, now), forms),
        };
        let subject = match state {
            AgentState::Running(line) if !signs.is_empty() => line.call_id.clone(),
            _ => forms.first().map_or_default(Line::to_string),
        };

        Self {
            signs,
            forms,
            subject,
            words_target,
            icon,
        }
    }
}

/// What the corner says of `state` in words, from their longest form to their shortest, where
/// they have `room` cells, and the icon beside them.
fn said(
    app: &App,
    state: AgentState<'_>,
    room: usize,
    now: SystemTime,
) -> (Vec<Line<'static>>, Span<'static>) {
    let glyphs = app.glyphs();
    let icons = &glyphs.corner;
    let quiet = Style::new().fg(app.shades().ink(Ink::Quiet));
    let busy = Style::new().fg(theme::WORKING);
    let wording = Wording::new(app, room);
    let agents = app
        .shown_family()
        .map_or(0, |family| feed::active_agents(&family.feed, now));

    match state {
        AgentState::Waiting(agent) => (
            wording.plain([format!("waiting for {}", name(agent)), "waiting".to_owned()]),
            Span::styled(icons.away, quiet),
        ),
        AgentState::Exited(agent) => (
            wording.plain([format!("{} has exited", name(agent)), "exited".to_owned()]),
            Span::styled(icons.away, quiet),
        ),
        AgentState::ServiceDown => (
            wording.plain(["OpenCode isn't running", "not running"]),
            Span::styled(icons.away, quiet),
        ),
        AgentState::Reconnecting => (
            wording.plain(["reconnecting to OpenCode", "reconnecting"]),
            Span::styled(icons.away, quiet),
        ),
        AgentState::Running(line) => (
            wording.running(line, agents, now),
            Span::styled(icons.working, busy),
        ),
        AgentState::Working => {
            let count = wording.plain(feed::agent_count(agents));
            let forms = count.into_iter().chain([Line::default()]).collect();
            (forms, Span::styled(icons.working, busy))
        }
        AgentState::Stopped(line) => (
            wording.trouble(line),
            Span::styled(glyphs.failed, theme::ERROR),
        ),
        AgentState::Ready { agent, untested } => (
            match untested {
                Some(version) => wording.plain([
                    format!(
                        "{} {} untested",
                        name(agent),
                        printable(OsStr::new(version))
                    ),
                    "untested".to_owned(),
                ]),
                None => wording.plain([format!("{} ready", name(agent)), name(agent).to_owned()]),
            },
            Span::styled(icons.closed, quiet),
        ),
        AgentState::Finished { changed } => (
            wording.changed(changed, app),
            Span::styled(icons.closed, quiet),
        ),
        AgentState::Idle => (vec![Line::default()], Span::styled(icons.closed, quiet)),
    }
}

/// The signs of the turn's newest calls, oldest first, each older one fainter.
fn recent_signs(app: &App, now: SystemTime) -> Vec<Sign> {
    let shades = app.shades();
    let calls = app.recent_calls(now);
    let ages = (0..calls.len()).rev();

    calls
        .iter()
        .zip(ages)
        .map(|(call, age)| {
            let sign = feed::sign(call, app.signs());
            let colour = sign.style.fg.unwrap_or_default();
            Sign {
                call_id: call.call_id.clone(),
                icon: sign.fg(shades.receded(colour, age)),
            }
        })
        .collect()
}

/// How the corner puts words together.
#[derive(Debug, Clone, Copy)]
struct Wording<'a> {
    glyphs: &'a Glyphs,
    quiet: Style,
    /// The cells the words have.
    room: usize,
}

impl<'a> Wording<'a> {
    fn new(app: &'a App, room: usize) -> Self {
        Self {
            glyphs: app.glyphs(),
            quiet: Style::new().fg(app.shades().ink(Ink::Quiet)),
            room,
        }
    }

    fn plain(self, forms: impl IntoIterator<Item = impl Into<String>>) -> Vec<Line<'static>> {
        forms
            .into_iter()
            .map(|form| Line::from(Span::styled(form.into(), self.quiet)))
            .collect()
    }

    /// `cargo test · 9s · 2 subagents`: the program is named even where the agents have no room. The
    /// time shows once it is long, and a call that has ended keeps the time it took.
    fn running(self, line: &FeedLine, agents: usize, now: SystemTime) -> Vec<Line<'static>> {
        let names = subjects(line, self.room);
        let until = if line.outcome == Outcome::InProgress {
            now
        } else {
            UNIX_EPOCH + Duration::from_millis(line.at)
        };
        let started = UNIX_EPOCH + Duration::from_millis(line.started_at);
        let is_long = until
            .duration_since(started)
            .is_ok_and(|ran| ran >= LONG_CALL);
        let time = is_long.then(|| feed::elapsed(line.started_at, until));
        let agents = feed::agent_count(agents);

        let with_agents = agents
            .iter()
            .flat_map(|agents| names.iter().map(move |name| (name, Some(agents))));
        with_agents
            .chain(names.iter().map(|name| (name, None)))
            .map(|(name, agents)| {
                let facts = [Some(name), time.as_ref(), agents].into_iter().flatten();
                join(
                    facts.map(|fact| Span::styled(fact.clone(), self.quiet)),
                    self.glyphs,
                    self.quiet,
                )
            })
            .collect()
    }

    /// `4 files changed  w`, where the key goes to the next of them.
    fn changed(self, files: usize, app: &App) -> Vec<Line<'static>> {
        let noun = if files == 1 { "file" } else { "files" };
        let key = app
            .key_for(&NEXT_CHANGED)
            .map_or_default(|key| format!("  {key}"));

        self.plain([
            format!("{files} {noun} changed{key}"),
            format!("{files} {noun}{key}"),
        ])
    }

    /// `cargo test · exit 101`, down to what went wrong alone.
    fn trouble(self, line: &FeedLine) -> Vec<Line<'static>> {
        let word = Span::styled(
            feed::trouble(&line.outcome).unwrap_or_default(),
            theme::ERROR,
        );
        let mut forms: Vec<Line> = subjects(line, self.room)
            .into_iter()
            .map(|subject| {
                let subject = Span::styled(subject, self.quiet);
                join([subject, word.clone()], self.glyphs, self.quiet)
            })
            .collect();
        forms.push(Line::from(word));

        forms
    }
}

/// What `line`'s call was about, from its longest form to its shortest: its command, in those that
/// fit `room` cells, else its file's name, but for an MCP server's tool the tool's own.
fn subjects(line: &FeedLine, room: usize) -> Vec<String> {
    if let Some(command) = CommandName::all(&line.commands).first() {
        return command.forms(room);
    }

    if line.kind == Kind::Other
        && let Some((_, tool)) = signs::server_and_tool(&line.tool)
    {
        return vec![printable(OsStr::new(&tool.replace('_', " ")))];
    }

    line.paths
        .first()
        .and_then(|path| path.file_name())
        .map(printable)
        .into_iter()
        .collect()
}

fn name(agent: Agent) -> &'static str {
    match agent {
        Agent::Opencode => "OpenCode",
        Agent::ClaudeCode => "Claude Code",
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Duration;

    use agent_filetree::follow::{ConnectionState, Followed};
    use agent_filetree::opencode::TESTED_VERSION;
    use agent_filetree::theme::{GlyphSet, Ink};
    use agent_filetree_core::{Activity, Agent, Kind, Phase, WriteKind};
    use crossterm::event::{MouseButton, MouseEventKind};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Cell;
    use ratatui::style::{Color, Modifier};

    use crate::app::{App, AppEvent, Flow, flow_for_event};
    use crate::test_fs::{self, NOW_MS};
    use crate::ui::tests::{
        LOOK, app_with_config, app_with_glyphs, click_at, land_diff, mouse_at, press, render_after,
        render_pane, row_text, type_in_nvim, typed, van_helsing_shades,
    };

    fn follow(app: &mut App, followed: Followed) {
        flow_for_event(app, AppEvent::Followed(followed), &test_fs::fixture_fs());
    }

    /// An app that follows a session after `calls`.
    fn after(calls: impl IntoIterator<Item = Activity>) -> App {
        let mut app = typed("");
        follow(&mut app, test_fs::shows("ses_a", test_fs::ROOT));
        for call in calls {
            follow(&mut app, Followed::Activity(vec![call]));
        }
        app
    }

    /// A shell call at `NOW_MS` that runs `command`.
    fn command(command: &str, phase: Phase) -> Activity {
        Activity {
            commands: vec![command.into()],
            at: NOW_MS,
            ..test_fs::activity("1", Kind::Shell, phase)
        }
    }

    /// `app` drawn `width` columns wide, `secs` after `NOW_MS`.
    fn drawn(app: &mut App, width: u16, secs: u64) -> Terminal<TestBackend> {
        render_after(app, (width, 12), Duration::from_secs(secs))
    }

    fn footer(app: &mut App, width: u16, secs: u64) -> String {
        row_text(&drawn(app, width, secs), 11)
    }

    /// What the footer says between its help key and its last column, and the icon there.
    fn words(app: &mut App, width: u16, secs: u64) -> (String, String) {
        let row = footer(app, width, secs);
        let row = row.trim_start_matches('?').trim_start();
        let icon = row.len() - 1;
        (row[..icon].trim_end().to_owned(), row[icon..].to_owned())
    }

    #[test]
    fn a_long_command_shows_as_much_of_its_name_as_fits_and_its_time() {
        let mut call = command(
            "cargo nextest run --workspace --all-features",
            Phase::Started,
        );
        call.commands.insert(0, "cd /w".into());
        let mut app = after([call]);
        for (width, expected) in [
            (57, "$ cargo nextest run --workspace --all-features - 14s"),
            (56, "$ cargo nextest run --workspace - 14s"),
            (30, "$ cargo nextest run - 14s"),
            (29, "$ cargo nextest - 14s"),
            (18, "$ cargo - 14s"),
            (17, "cargo - 14s"),
            (16, "cargo - 14s"),
            (15, ""),
            (1, ""),
        ] {
            let expected = (expected.to_owned(), "*".to_owned());

            assert_eq!(words(&mut app, width, 14), expected, "{width}");
        }
        assert_eq!(footer(&mut app, 30, 14), "? $ cargo nextest run - 14s  *");
        assert_eq!(footer(&mut app, 30, 61), "?  $ cargo nextest run - 1m  *");
    }

    #[test]
    fn a_command_that_ends_while_its_words_stay_keeps_its_last_time() {
        let mut app = after([command("cargo test", Phase::Started)]);
        let ms = |ms| test_fs::now() + Duration::from_millis(ms);
        app.advance(ms(2_000), &test_fs::fixture_fs());
        let mut ended = command("cargo test", Phase::Succeeded);
        ended.at += 2_400;
        follow(&mut app, Followed::Activity(vec![ended]));

        assert_eq!(words(&mut app, 34, 3).0, "$ cargo test - 2s");
    }

    #[test]
    fn a_kept_search_leaves_the_words_the_rest_of_the_row() {
        let mut app = after([command("cargo nextest run", Phase::Started)]);
        press(&mut app, "/ses<CR>");

        assert_eq!(
            footer(&mut app, 34, 14),
            "/ses . 0  $ cargo nextest - 14s  *"
        );
    }

    #[test]
    fn the_words_stay_over_a_page_whose_line_gives_way_to_them() {
        let edit = Activity {
            paths: vec![Path::new(test_fs::ROOT).join("Cargo.lock")],
            at: NOW_MS,
            ..test_fs::activity("1", Kind::Write, Phase::Failed)
        };
        let command = command("cargo test -p orbit", Phase::Failed);
        for (call, width, expected) in [
            (edit.clone(), 33, "?  line 1  Cargo.lock - failed  x"),
            (edit, 32, "?         Cargo.lock - failed  x"),
            (
                command.clone(),
                42,
                "?  line 1  cargo test -p orbit - failed  x",
            ),
            (command, 30, "?       cargo test - failed  x"),
        ] {
            let mut app = after([call]);
            press(&mut app, "7j<CR>");
            land_diff(&mut app, 2);

            assert_eq!(footer(&mut app, width, 1), expected);
        }
    }

    #[test]
    fn the_last_calls_signs_lead_the_words_and_fade_with_age() {
        let call = |id: &str, kind, phase| Activity {
            at: NOW_MS,
            ..test_fs::activity(id, kind, phase)
        };
        let mut app = after([
            call("a", Kind::Search, Phase::Succeeded),
            call("b", Kind::Read, Phase::Succeeded),
            call("c", Kind::Search, Phase::Succeeded),
            command("cargo test", Phase::Started),
        ]);
        for (width, expected) in [
            (34, "?  R  ?  $ cargo test"),
            (24, "?  R  ?  $ cargo"),
            (15, "cargo test"),
        ] {
            assert_eq!(words(&mut app, width, 1).0, expected, "{width}");
        }

        app.set_shades(&van_helsing_shades());
        let terminal = drawn(&mut app, 34, 1);
        let row = row_text(&terminal, 11);
        let start = u16::try_from(row.find("?  R  ?  $").unwrap()).unwrap();
        let colour = |x: u16| terminal.backend().buffer()[(start + x, 11)].fg;
        let shades = van_helsing_shades();
        assert_eq!(colour(9), Color::Cyan);
        assert_eq!(colour(6), shades.receded(Color::Reset, 1));
        assert_eq!(colour(3), shades.receded(Color::Reset, 2));
        assert_eq!(colour(0), shades.receded(Color::Reset, 3));
    }

    /// An app that has drawn the corner 34 columns wide after a read and a search, and then hears
    /// `next`.
    fn turning(config: &str, next: Activity) -> App {
        let mut app = app_with_config(test_fs::fixture(), config);
        app.set_shades(&van_helsing_shades());
        follow(&mut app, test_fs::shows("ses_a", test_fs::ROOT));
        for (id, kind) in [("a", Kind::Read), ("b", Kind::Search)] {
            let call = Activity {
                at: NOW_MS,
                ..test_fs::activity(id, kind, Phase::Succeeded)
            };
            follow(&mut app, Followed::Activity(vec![call]));
        }
        corner_after(&mut app, 34, 0);
        follow(&mut app, Followed::Activity(vec![next]));
        app
    }

    /// The last 24 cells of the footer of `app`, `ms` after `NOW_MS`, and their colours.
    fn corner_after(app: &mut App, width: u16, ms: u64) -> (String, Vec<Color>) {
        let terminal = render_after(app, (width, 12), Duration::from_millis(ms));
        let row = row_text(&terminal, 11);
        let start = width - 24;
        let colours = (start..width).map(|x| terminal.backend().buffer()[(x, 11)].fg);

        (row[usize::from(start)..].to_owned(), colours.collect())
    }

    #[test]
    fn a_new_calls_sign_comes_up_and_the_ones_before_it_slide_out_from_behind_it() {
        let read = Activity {
            at: NOW_MS + 10,
            ..test_fs::activity("c", Kind::Read, Phase::Succeeded)
        };
        let mut app = turning("", read);
        for (ms, expected) in [
            (10, "                 R  R  *"),
            (30, "                R  ?R  *"),
            (60, "               R  ? R  *"),
            (100, "              R  ?  R  *"),
            (160, "              R  ?  R  *"),
        ] {
            assert_eq!(corner_after(&mut app, 34, ms).0, expected, "{ms} ms");
        }

        let mut app = turning("", command("cargo test", Phase::Started));
        let colours = |app: &mut App, ms| {
            let (row, colours) = corner_after(app, 34, ms);
            [
                colours[row.find('$').unwrap()],
                colours[row.find("cargo").unwrap()],
            ]
        };
        let first = colours(&mut app, 0);
        let half_way = colours(&mut app, 50);
        let at_rest = colours(&mut app, 150);
        let shades = van_helsing_shades();
        assert_eq!(at_rest, [Color::Cyan, shades.ink(Ink::Quiet)]);
        for part in 0..2 {
            assert_ne!(first[part], half_way[part], "part {part}");
            assert_ne!(half_way[part], at_rest[part], "part {part}");
        }
    }

    #[test]
    fn the_corner_moves_for_a_change_but_never_for_the_seconds_or_a_resize() {
        let running = || command("cargo test", Phase::Started);
        let off = "[shimmer]\nenabled = false\n";
        for (case, config, next_width, ms, moves) in [
            ("a new call", "", 34, 0, true),
            ("a new call, with motion off", off, 34, 0, false),
            ("a new call in a pane of another width", "", 40, 0, false),
        ] {
            let mut app = turning(config, running());
            corner_after(&mut app, next_width, ms);

            assert_eq!(app.is_stroking(test_fs::now()), moves, "{case}");
        }

        for config in ["", "[activity]\nkinds = [\"read\"]\n"] {
            let mut app = turning(config, running());
            for ms in [0, 9_000, 10_000] {
                corner_after(&mut app, 34, ms);
            }

            let now = test_fs::now() + Duration::from_secs(10);
            assert!(!app.is_stroking(now), "{config}");
        }
    }

    #[test]
    fn a_turn_that_waits_keeps_its_last_signs_until_it_ends() {
        let mut app = after([Activity {
            at: NOW_MS,
            ..test_fs::activity("1", Kind::Read, Phase::Succeeded)
        }]);
        assert_eq!(words(&mut app, 34, 60).0, "R");

        let ends = Followed::TurnEnds {
            root: "ses_a".into(),
            ats: vec![NOW_MS + 1],
        };
        follow(&mut app, ends);
        assert_eq!(words(&mut app, 34, 60).0, "");
    }

    #[test]
    fn the_agents_active_with_it_are_counted_nearest_the_icon() {
        let by = |id: &str, agent: &str| Activity {
            agent_id: Some(agent.into()),
            session_id: format!("ses_a/{agent}"),
            at: NOW_MS,
            ..test_fs::activity(id, Kind::Read, Phase::Succeeded)
        };
        let mut one = after([by("2", "x")]);
        let mut two = after([
            command("cargo nextest run", Phase::Started),
            by("2", "x"),
            by("3", "y"),
        ]);

        assert_eq!(words(&mut one, 34, 1).0, "R 1 subagent");
        for (width, expected) in [
            (49, "R  R  $ cargo nextest run - 9s - 2 subagents"),
            (47, "R  R  $ cargo nextest - 9s - 2 subagents"),
            (39, "R  R  $ cargo - 9s - 2 subagents"),
            (34, "R  R  $ cargo nextest - 9s"),
        ] {
            assert_eq!(words(&mut two, width, 9).0, expected, "{width}");
        }
    }

    #[test]
    fn trouble_shows_what_it_struck_and_keeps_its_own_word_longest() {
        let mut edit = after([Activity {
            paths: vec![Path::new(test_fs::ROOT).join("api/Cargo.lock")],
            at: NOW_MS,
            ..test_fs::activity("1", Kind::Write, Phase::Failed)
        }]);
        assert_eq!(words(&mut edit, 34, 20).0, "Cargo.lock - failed");
        assert_eq!(words(&mut edit, 22, 20).0, "failed");

        let failed = |error: Option<&str>| {
            let mut call = command("cargo test -p orbit --locked", Phase::Failed);
            call.error = error.map(Into::into);
            after([call])
        };
        for (error, wide, narrow) in [
            (Some("exit code 101"), "cargo test - exit 101", "exit 101"),
            (
                Some("No such file or directory"),
                "cargo test - No such file or",
                "",
            ),
            (None, "cargo test -p orbit - failed", "failed"),
        ] {
            let mut app = failed(error);

            assert_eq!(words(&mut app, 34, 20), (wide.to_owned(), "x".to_owned()));
            assert_eq!(words(&mut app, 15, 20).0, narrow);
        }
    }

    #[test]
    fn the_corner_says_who_is_followed_or_why_no_one_is() {
        let connected = |version: &str| {
            Followed::Connection(ConnectionState::Connected {
                version: version.into(),
            })
        };
        for (event, wide, narrow, icon) in [
            (
                Followed::Connection(ConnectionState::Tailing),
                "Claude Code ready",
                "Claude Code",
                "^",
            ),
            (connected(TESTED_VERSION), "OpenCode ready", "OpenCode", "^"),
            (
                connected("0.0.1"),
                "OpenCode 0.0.1 untested",
                "untested",
                "^",
            ),
            (
                Followed::Connection(ConnectionState::NoService),
                "OpenCode isn't running",
                "not running",
                "-",
            ),
            (
                Followed::Connection(ConnectionState::Reconnecting),
                "reconnecting to OpenCode",
                "reconnecting",
                "-",
            ),
            (
                Followed::Exited(Agent::ClaudeCode),
                "Claude Code has exited",
                "exited",
                "-",
            ),
        ] {
            let mut app = after([]);
            follow(&mut app, event);

            let icon = icon.to_owned();
            assert_eq!(words(&mut app, 34, 0), (wide.to_owned(), icon.clone()));
            assert_eq!(words(&mut app, 17, 0), (narrow.to_owned(), icon));
        }
    }

    #[test]
    fn the_words_are_quiet_and_only_trouble_and_work_are_coloured() {
        let quiet = van_helsing_shades().ink(Ink::Quiet);
        let mut failed = command("cargo test", Phase::Failed);
        failed.error = Some("exit code 101".into());
        for (call, secs, spans) in [
            (
                command("cargo test", Phase::Started),
                14,
                [("cargo test - 14s", quiet), ("*", Color::Cyan)],
            ),
            (failed, 20, [("exit 101", Color::Red), ("x", Color::Red)]),
        ] {
            let mut app = after([call]);
            app.set_shades(&van_helsing_shades());

            let terminal = drawn(&mut app, 34, secs);

            let row = row_text(&terminal, 11);
            for (text, colour) in spans {
                let start = u16::try_from(row.find(text).unwrap()).unwrap();
                let cells = start..start + u16::try_from(text.len()).unwrap();
                for x in cells {
                    let cell = &terminal.backend().buffer()[(x, 11)];
                    assert_eq!(cell.fg, colour, "{text} at {x}");
                }
            }
        }
    }

    /// An app whose agent ended its turn after it edited `files`.
    fn finished(files: &[&str], config: &str) -> App {
        let mut app = app_with_config(test_fs::fixture(), config);
        follow(&mut app, test_fs::shows("ses_a", test_fs::ROOT));
        for file in files {
            let edit = Activity {
                paths: vec![Path::new(test_fs::ROOT).join(file)],
                write_kind: Some(WriteKind::Modified),
                at: NOW_MS,
                ..test_fs::activity(file, Kind::Write, Phase::Succeeded)
            };
            follow(&mut app, Followed::Activity(vec![edit]));
        }
        follow(
            &mut app,
            Followed::TurnEnds {
                root: "ses_a".into(),
                ats: vec![NOW_MS + 1],
            },
        );
        app
    }

    #[test]
    fn a_finished_turn_rests_on_its_changed_files_and_the_key_to_them() {
        let two = ["README.md", "docs/config.md"];
        let unbound = "[keymap]\nnext_changed = []\n";
        for (files, config, width, expected) in [
            (&two[..], "", 34, "2 files changed  w"),
            (&two[..], "", 22, "2 files  w"),
            (&two[..], "", 14, ""),
            (&two[..1], "", 34, "1 file changed  w"),
            (&two[..1], "", 20, "1 file  w"),
            (&two[..], unbound, 34, "2 files changed"),
        ] {
            let mut app = finished(files, config);
            app.set_shades(&van_helsing_shades());

            let terminal = drawn(&mut app, width, 1);

            let row = row_text(&terminal, 11);
            assert_eq!(
                row.trim_matches(['?', '^', ' ']),
                expected,
                "{files:?} at {width}"
            );
            let quiet = van_helsing_shades().ink(Ink::Quiet);
            for x in 2..width - 1 {
                let cell = &terminal.backend().buffer()[(x, 11)];
                assert!(cell.symbol() == " " || cell.fg == quiet, "{x} at {width}");
            }
        }
    }

    #[test]
    fn while_neovim_has_the_keys_the_corner_names_the_one_that_works_there() {
        let mut app = finished(&["README.md", "docs/config.md"], "");
        type_in_nvim(&mut app);

        let terminal = render_pane(&mut app, LOOK.0, LOOK.1);

        let row = row_text(&terminal, LOOK.1 - 1);
        assert!(row.contains("2 files changed  ]f"), "{row}");
    }

    #[test]
    fn a_click_on_the_changed_files_goes_to_the_first_and_one_on_the_icon_opens_the_activity() {
        for (column, goes_there) in [(20, true), (33, false)] {
            let mut app = finished(&["README.md"], "");
            drawn(&mut app, 34, 1);

            click_at(&mut app, (column, 11), 0);

            let cursor = app.tree().path(app.rows()[app.cursor()].id);
            let is_there = cursor.ends_with("README.md");
            assert_eq!(
                (is_there, app.is_feed_shown()),
                (goes_there, !goes_there),
                "column {column}"
            );
        }
    }

    #[test]
    fn an_open_feed_has_the_words_place() {
        let mut app = after([command("cargo test", Phase::Started)]);
        press(&mut app, "A");

        assert_eq!(footer(&mut app, 34, 14), format!("?{}v", " ".repeat(32)));
    }

    /// An app after 20 reads, `call` and 20 more reads, drawn 34 columns wide 3 s later, and the
    /// column its corner's words start at.
    fn amid_reads(call: Activity, config: &str) -> (App, u16) {
        let reads = |ids: std::ops::Range<u8>| {
            ids.map(|id| Activity {
                paths: vec![Path::new(test_fs::ROOT).join("README.md")],
                at: NOW_MS,
                ..test_fs::activity(&format!("read {id}"), Kind::Read, Phase::Succeeded)
            })
        };
        let mut app = app_with_config(test_fs::fixture(), config);
        follow(&mut app, test_fs::shows("ses_a", test_fs::ROOT));
        for call in reads(0..20).chain([call]).chain(reads(20..40)) {
            follow(&mut app, Followed::Activity(vec![call]));
        }

        let row = footer(&mut app, 34, 3);
        let words_len = row.trim_start_matches('?').trim_start().len();
        (app, 34 - u16::try_from(words_len).unwrap())
    }

    #[test]
    fn a_click_on_the_words_for_a_call_opens_the_activity_with_the_keys_on_its_line() {
        for (call, line) in [
            (command("cargo test", Phase::Failed), "x cargo test  failed"),
            (command("cargo test", Phase::Started), "$ cargo test"),
        ] {
            let (mut app, words) = amid_reads(call, "");

            click_at(&mut app, (words, 11), 0);

            assert!(app.is_feed_active(), "{line}");
            assert_eq!(app.shown_feed_cursor(), Some(20), "{line}");
            let terminal = drawn(&mut app, 34, 3);
            let on_cursor = (0..12).find(|&y| {
                let cell = &terminal.backend().buffer()[(5, y)];
                y > 6 && cell.modifier.contains(Modifier::REVERSED)
            });
            let text = row_text(&terminal, on_cursor.unwrap());
            assert!(text.starts_with(line), "{text}");
        }
    }

    #[test]
    fn a_click_on_the_icon_beside_a_calls_words_only_opens_the_activity() {
        let (mut app, _) = amid_reads(command("cargo test", Phase::Failed), "");

        click_at(&mut app, (33, 11), 0);

        assert!(app.is_feed_shown() && !app.is_feed_active());
    }

    #[test]
    fn the_words_for_a_call_the_activity_leaves_out_do_what_the_icon_does() {
        let config = "[activity]\nkinds = [\"read\"]\n";
        let (mut app, words) = amid_reads(command("cargo test", Phase::Failed), config);

        click_at(&mut app, (words, 11), 0);

        assert!(app.is_feed_shown() && !app.is_feed_active());
    }

    #[test]
    fn a_double_click_on_a_calls_words_leaves_the_activity_open_at_it() {
        let (mut app, words) = amid_reads(command("cargo test", Phase::Failed), "");

        click_at(&mut app, (words, 11), 0);
        footer(&mut app, 34, 3);
        click_at(&mut app, (words, 11), 200);

        assert_eq!(app.shown_feed_cursor(), Some(20));
    }

    #[test]
    fn a_calls_words_light_under_the_pointer_without_the_icon() {
        let (mut app, words) = amid_reads(command("cargo test", Phase::Failed), "");
        app.set_shades(&van_helsing_shades());

        mouse_at(&mut app, MouseEventKind::Moved, words, 11);
        let terminal = drawn(&mut app, 34, 3);

        let lit: String = (0..34)
            .map(|x| &terminal.backend().buffer()[(x, 11)])
            .filter(|cell| cell.bg == Color::Rgb(0x1c, 0x1d, 0x1f))
            .map(Cell::symbol)
            .collect();
        assert_eq!(lit, "cargo test - failed");
    }

    #[test]
    fn under_the_pointer_the_corner_says_what_a_click_does() {
        let mut app = after([]);
        follow(&mut app, Followed::Connection(ConnectionState::Tailing));
        let resting = footer(&mut app, 34, 14);

        // Anywhere from the words to the icon.
        for column in [14, 20, 32, 33] {
            let flow = mouse_at(&mut app, MouseEventKind::Moved, column, 11);
            let hovered = footer(&mut app, 34, 14);

            assert_eq!(flow, Flow::Redraw, "{column}");
            assert_eq!(hovered, format!("?{} show activity A ^", " ".repeat(15)));
            assert_eq!(
                footer(&mut app, 34, 14),
                hovered,
                "a second frame at {column}"
            );
            mouse_at(&mut app, MouseEventKind::Moved, 4, 5);
        }

        mouse_at(&mut app, MouseEventKind::Moved, 3, 11);
        assert_eq!(footer(&mut app, 34, 14), resting);
    }

    #[test]
    fn a_click_on_the_corner_opens_and_closes_the_feed() {
        let mut app = after([]);
        for is_shown in [true, false] {
            drawn(&mut app, 34, 0);

            assert_eq!(click_at(&mut app, (33, 11), 0), Flow::Redraw);

            assert_eq!(app.is_feed_shown(), is_shown);
            assert!(!app.is_feed_active());
        }
    }

    #[test]
    fn the_corner_is_bold_on_the_hover_ground_and_on_the_band_while_pressed() {
        let mut app = after([]);
        app.set_shades(&van_helsing_shades());
        drawn(&mut app, 34, 0);
        let (hover, band) = (Color::Rgb(0x1c, 0x1d, 0x1f), Color::Rgb(0x23, 0x24, 0x26));

        for (kind, ground) in [
            (MouseEventKind::Moved, hover),
            (MouseEventKind::Down(MouseButton::Left), band),
        ] {
            mouse_at(&mut app, kind, 33, 11);

            let terminal = drawn(&mut app, 34, 0);
            let is_lit = |x: u16| {
                let cell = &terminal.backend().buffer()[(x, 11)];
                cell.bg == ground && cell.modifier.contains(Modifier::BOLD)
            };
            assert!(!is_lit(15), "{kind:?}");
            assert!(is_lit(16), "the blank before the words, {kind:?}");
            assert!(is_lit(33), "the icon, {kind:?}");
        }
    }

    #[test]
    fn a_corner_whose_key_is_unbound_names_none() {
        let config = "[keymap]\ntoggle_feed = []\n";
        let mut app = app_with_config(test_fs::fixture(), config);
        footer(&mut app, 34, 0);
        mouse_at(&mut app, MouseEventKind::Moved, 33, 11);

        assert!(footer(&mut app, 34, 0).ends_with("  show activity ^"));
    }

    #[test]
    fn draws_the_icon_of_every_state_in_every_glyph_set() {
        let failed = command("cargo test", Phase::Failed);
        for (set, expected) in [
            (
                GlyphSet::Nerd,
                ["\u{ebf2}", "\u{ec01}", "\u{eb31}", "\u{ead0}", "\u{ea87}"],
            ),
            (GlyphSet::Plain, ["▾", "▴", "•", "○", "✗"]),
            (GlyphSet::Text, ["v", "^", "*", "-", "x"]),
        ] {
            let app = |events: Vec<Followed>, keys: &str| {
                let mut app = app_with_glyphs(test_fs::fixture(), set, "");
                follow(&mut app, test_fs::shows("ses_a", test_fs::ROOT));
                for event in events {
                    follow(&mut app, event);
                }
                press(&mut app, keys);
                app
            };
            let call = |call: &Activity| Followed::Activity(vec![call.clone()]);
            let states = vec![
                app(vec![], "A"),
                app(vec![], ""),
                app(vec![call(&command("a", Phase::Started))], ""),
                app(vec![Followed::Connection(ConnectionState::NoService)], ""),
                app(vec![call(&failed)], ""),
            ];

            let icons: Vec<String> = states
                .into_iter()
                .map(|mut app| {
                    let terminal = drawn(&mut app, 34, 20);
                    terminal.backend().buffer()[(33, 11)].symbol().to_owned()
                })
                .collect();

            assert_eq!(icons, expected);
        }
    }
}
