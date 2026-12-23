//! The row under a look's preview: what the agent the look covers is doing, and the keys that
//! go back to it.

use std::ffi::OsStr;

use agent_filetree::keymap::{Action, Keymap};
use agent_filetree::rex::{AgentState, AgentStatus};
use agent_filetree::theme::{self, Glyphs, Ink, Shades};
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::{MARGIN, cut_end, printable, saturate};
use crate::app::{App, GO_TO_AGENT, LOOK, LookAreas, Target};

/// The blank cells before each key.
const HINT_GAP: u16 = 2;

/// Finishes what a look shows beside the tree with its line, and keeps it. Once the look is closed, it
/// shows on until the pane narrows, so nothing blank flashes up between the file and the agent's pane.
pub(super) fn draw_beside(frame: &mut Frame, app: &mut App, look: LookAreas) {
    let area = look.beside();
    if app.is_look_open() {
        draw_line(frame, app, look.line);

        let mut beside = Buffer::empty(area);
        for at in area.positions() {
            beside[at] = frame.buffer_mut()[at].clone();
        }
        app.keep_look(beside);
    } else {
        app.show_kept_look(area, frame.buffer_mut());
    }
}

/// Draws the agent's status at the left of `area` and the keys at its right, each a target the
/// pointer can press; the status is cut to keep the keys.
fn draw_line(frame: &mut Frame, app: &mut App, area: Rect) {
    let shades = app.shades();
    // Lines the text up with what the frame above holds.
    let mut rest = area.inner(Margin::new(1, 0)).inner(MARGIN);

    for (action, hint) in hints(app, &shades) {
        let [before, cells] = Layout::horizontal([
            Constraint::Fill(1),
            Constraint::Length(saturate(hint.width())),
        ])
        .areas(rest);
        frame.render_widget(hint, cells);
        app.place_target(cells, Target::Key(action));
        [rest, _] =
            Layout::horizontal([Constraint::Fill(1), Constraint::Length(HINT_GAP)]).areas(before);
    }

    let Some(status) = app.agent_status() else {
        return;
    };
    let Some((says, message)) = said(status, app.glyphs(), &shades) else {
        return;
    };
    let [says_area, message_area] = Layout::horizontal([
        Constraint::Length(saturate(says.width())),
        Constraint::Fill(1),
    ])
    .areas(rest);
    frame.render_widget(says, says_area);
    let words = cut_end(
        &message.content,
        usize::from(message_area.width),
        app.glyphs().ellipsis,
    );
    frame.render_widget(Span::styled(words, message.style), message_area);
}

/// The keys to show, last first, each with what it does. None while the keys go to another part
/// of the pane, which gives them another meaning.
fn hints(app: &App, shades: &Shades) -> Vec<(&'static Action, Line<'static>)> {
    if app.is_feed_active() || app.is_palette_shown() || app.search().prompt().is_open() {
        return Vec::new();
    }
    let waits = app.agent_status().is_some_and(|status| waits(status.state));

    [
        Some((&LOOK, "back")),
        waits.then_some((&GO_TO_AGENT, "answer")),
    ]
    .into_iter()
    .flatten()
    .filter_map(|(action, what)| {
        let hint = Line::from(vec![
            Span::styled(key_name(app.keymap(), action)?, theme::HELP_KEY),
            Span::styled(format!(" {what}"), shades.ink(Ink::Quiet)),
        ]);
        Some((action, hint))
    })
    .collect()
}

/// The first key bound to `action`, a lone named key without its brackets.
fn key_name(keymap: &Keymap, action: &Action) -> Option<String> {
    let keys = keymap.keys(action).first()?.to_string();
    let name = keys
        .strip_prefix('<')
        .and_then(|keys| keys.strip_suffix('>'))
        .filter(|name| !name.contains('<'));

    Some(name.map_or_else(|| keys.clone(), str::to_owned))
}

/// Whether the agent goes on only once the user answers it.
fn waits(state: AgentState) -> bool {
    match state {
        AgentState::NeedsPermission | AgentState::NeedsUser | AgentState::Failed => true,
        AgentState::Working | AgentState::Done | AgentState::Idle => false,
    }
}

/// What to say of the agent, then its own message; `None` for an idle one.
fn said(
    status: &AgentStatus,
    glyphs: &Glyphs,
    shades: &Shades,
) -> Option<(Line<'static>, Span<'static>)> {
    let quiet = Style::new().fg(shades.ink(Ink::Quiet));
    let name = status
        .app
        .as_deref()
        .map_or_else(|| "The agent".to_owned(), app_name);
    let message = status
        .message
        .as_deref()
        .map(|message| printable(OsStr::new(message)));
    let (mark, does, style) = match status.state {
        AgentState::Working if message.is_some() => (glyphs.pending, "", quiet),
        AgentState::Working => (glyphs.pending, " is working", quiet),
        AgentState::NeedsPermission => (glyphs.asks, " needs permission", theme::WARNING),
        AgentState::NeedsUser => (glyphs.asks, " needs you", theme::WARNING),
        AgentState::Failed => (glyphs.asks, " hit an error", theme::ERROR),
        AgentState::Done => ("", " is done", quiet),
        AgentState::Idle => return None,
    };
    let (mark_style, style, message_style) = if waits(status.state) {
        let style = style.add_modifier(Modifier::BOLD);
        (style, style, Style::new())
    } else {
        (Style::new().fg(theme::WORKING), style, quiet)
    };

    let mut spans = Vec::new();
    if !mark.is_empty() {
        spans.push(Span::styled(format!("{mark} "), mark_style));
    }
    let end = if message.is_some() { ": " } else { "" };
    spans.push(Span::styled(format!("{name}{does}{end}"), style));

    Some((
        Line::from(spans),
        Span::styled(message.unwrap_or_default(), message_style),
    ))
}

/// The name people know the program `app` by.
fn app_name(app: &str) -> String {
    match app {
        "claude-code" => "Claude Code".to_owned(),
        "opencode" => "OpenCode".to_owned(),
        _ => printable(OsStr::new(app)),
    }
}

#[cfg(test)]
mod tests {
    use agent_filetree::rex::{AgentState, AgentStatus, News, Request};
    use agent_filetree::theme::{self, Ground};
    use crossterm::event::{Event, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Cell;
    use ratatui::style::{Color, Modifier};

    use crate::app::mouse::tests::{click_at, move_to};
    use crate::app::{App, AppEvent, flow_for_event, flow_for_input, flow_for_mouse};
    use crate::test_fs;
    use crate::ui::tests::{
        app_with_an_edit, app_with_config, land_diff, locate, press, render_after, render_pane,
        render_sized, row_text, van_helsing_shades,
    };

    /// The width of the tree's own pane.
    const PANE: u16 = 34;

    fn hear(app: &mut App, news: News) {
        flow_for_event(app, AppEvent::Rex(news), &test_fs::fixture_fs());
    }

    fn resize(app: &mut App, width: u16) -> Terminal<TestBackend> {
        let resized = Event::Resize(width, 16);
        flow_for_input(app, &resized, &test_fs::fixture_fs());
        render_pane(app, width, 16)
    }

    /// Opens a look in `app` with `key`, from a pane at 70% of a window of 113 columns.
    fn look_with(app: &mut App, key: &str) -> Terminal<TestBackend> {
        render_pane(app, PANE, 16);
        press(app, key);
        locate(app);
        resize(app, 113)
    }

    fn looking_app() -> App {
        let mut app = app_with_config(test_fs::fixture(), "");
        look_with(&mut app, "<Space>");
        app.take_rex_requests();
        app
    }

    fn says(app: &mut App, state: AgentState, message: Option<&str>) {
        hear(
            app,
            News::Agent(Some(AgentStatus {
                state,
                app: Some("claude-code".into()),
                message: message.map(str::to_owned),
            })),
        );
    }

    /// The text under the preview, as drawn.
    fn line(terminal: &Terminal<TestBackend>) -> String {
        let buffer = terminal.backend().buffer();
        (0..buffer.area.width - PANE)
            .map(|x| buffer[(x, buffer.area.height - 1)].symbol())
            .collect::<String>()
            .trim_end()
            .to_owned()
    }

    #[test]
    fn a_look_draws_the_preview_beside_an_unmoved_tree() {
        let mut app = app_with_config(test_fs::fixture(), "");
        press(&mut app, "7j");
        let narrow = render_pane(&mut app, PANE, 16);

        look_with(&mut app, "<Space>");
        app.take_preview_request();
        says(&mut app, AgentState::Working, Some("Reading lib.rs"));
        let looking = render_pane(&mut app, 113, 16);

        let (narrow, wide) = (narrow.backend().buffer(), looking.backend().buffer());
        for y in 0..16 {
            for x in 0..PANE {
                assert_eq!(wide[(113 - PANE + x, y)], narrow[(x, y)], "{x} {y}");
            }
        }
        insta::assert_snapshot!(looking.backend());
    }

    /// The rows of the file's part of `terminal`, in a window of 113 columns.
    fn beside(terminal: &Terminal<TestBackend>) -> Vec<Vec<Cell>> {
        let buffer = terminal.backend().buffer();
        let cells = |y| (0..113 - PANE).map(move |x| buffer[(x, y)].clone());
        (0..16).map(|y| cells(y).collect()).collect()
    }

    #[test]
    fn the_file_stays_beside_the_tree_until_the_pane_narrows() {
        for keys in ["G", "Gl", "G<CR>"] {
            let mut app = app_with_config(test_fs::fixture(), "");
            press(&mut app, keys);
            render_pane(&mut app, PANE, 16);
            locate(&mut app);
            let before = render_pane(&mut app, PANE, 16);
            look_with(&mut app, "<Space>");
            says(&mut app, AgentState::Working, Some("Reading lib.rs"));
            let looking = render_pane(&mut app, 113, 16);

            press(&mut app, "<Space>");
            let closed = render_pane(&mut app, 113, 16);
            press(&mut app, "?");
            let typed = render_pane(&mut app, 113, 16);
            press(&mut app, "<Esc>");

            assert_eq!(beside(&closed), beside(&looking), "{keys}");
            assert_eq!(beside(&typed), beside(&looking), "{keys}");
            let tree = |terminal: &Terminal<TestBackend>, from| {
                let row = row_text(terminal, 0);
                row.chars().skip(from).collect::<String>()
            };
            assert_eq!(
                tree(&closed, 113 - usize::from(PANE)),
                tree(&before, 0),
                "{keys}"
            );
            assert_eq!(resize(&mut app, PANE).backend(), before.backend(), "{keys}");
        }
    }

    #[test]
    fn the_files_cursor_stays_round_until_the_pane_narrows() {
        let mut app = app_with_an_edit("G<CR>");
        app.set_shades(&van_helsing_shades());
        look_with(&mut app, "<Space>");
        land_diff(&mut app, 3);
        render_pane(&mut app, 113, 16);
        let beside = |app: &App| {
            let shapes = app.rounded().iter().copied();
            Vec::from_iter(shapes.filter(|shape| shape.cells.x < 113 - PANE))
        };
        let looking = beside(&app);
        assert_eq!(looking.len(), 1, "the page's cursor");

        press(&mut app, "<Space>");
        for _ in 0..2 {
            render_pane(&mut app, 113, 16);
            assert_eq!(beside(&app), looking);
        }

        resize(&mut app, PANE);
        assert!(
            app.rounded()
                .iter()
                .all(|shape| shape.cells.right() <= PANE)
        );
    }

    #[test]
    fn a_window_resized_before_the_pane_narrows_drops_the_file() {
        for (width, height) in [(113, 12), (113, 20), (120, 16)] {
            let mut app = looking_app();
            press(&mut app, "<Space>");

            let terminal = render_pane(&mut app, width, height);

            let buffer = terminal.backend().buffer();
            assert_eq!((buffer.area.width, buffer.area.height), (width, height));
            assert_eq!(buffer[(0, 0)].symbol(), " ", "{width} by {height}");
        }
    }

    #[test]
    fn a_look_called_off_as_it_opens_shows_no_earlier_file() {
        let mut app = looking_app();
        press(&mut app, "<Space>");
        resize(&mut app, PANE);

        press(&mut app, "<Space>");
        locate(&mut app);
        press(&mut app, "<Space>");
        let called_off = resize(&mut app, 113);

        let is_blank = |cell: &Cell| cell.symbol() == " ";
        assert!(beside(&called_off).iter().flatten().all(is_blank));
    }

    #[test]
    fn the_line_says_what_the_agent_does_or_needs() {
        let cases = [
            (AgentState::Working, None, ". Claude Code is working"),
            (
                AgentState::Working,
                Some("Reading lib.rs"),
                ". Claude Code: Reading lib.rs",
            ),
            (
                AgentState::NeedsPermission,
                Some("Edit Cargo.lock?"),
                "! Claude Code needs permission: Edit Cargo.lock?",
            ),
            (AgentState::NeedsUser, None, "! Claude Code needs you"),
            (AgentState::Failed, None, "! Claude Code hit an error"),
            (AgentState::Done, None, "Claude Code is done"),
            (AgentState::Idle, None, ""),
        ];
        for (state, message, expected) in cases {
            let mut app = looking_app();
            says(&mut app, state, message);

            let line = line(&render_pane(&mut app, 113, 16));

            // Past the frame's border and its margin.
            let said = line[2..].split("  ").next().unwrap();
            assert_eq!(said, expected, "{state:?}");
            let answers = matches!(
                state,
                AgentState::NeedsPermission | AgentState::NeedsUser | AgentState::Failed
            );
            assert_eq!(line.contains("ga answer"), answers, "{state:?}: {line}");
            assert!(line.ends_with("Space back"), "{state:?}: {line}");
        }
    }

    #[test]
    fn an_agent_that_waits_stands_out_in_bold() {
        let mut app = looking_app();
        app.set_shades(&van_helsing_shades());
        says(&mut app, AgentState::NeedsPermission, Some("Edit?"));

        let terminal = render_pane(&mut app, 113, 16);
        let cell = &terminal.backend().buffer()[(4, 15)];

        assert_eq!(cell.fg, Color::Yellow);
        assert!(cell.modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn a_long_message_is_cut_before_the_keys_and_loses_its_control_characters() {
        let mut app = looking_app();
        let message = format!("\u{1b}[31m{}", "long words ".repeat(20));
        says(&mut app, AgentState::NeedsPermission, Some(&message));

        let line = line(&render_pane(&mut app, 113, 16));

        assert!(line.contains("needs permission: [31mlong words"), "{line}");
        assert!(line.ends_with("~  ga answer  Space back"), "{line}");
    }

    #[test]
    fn the_keys_are_those_the_keymap_binds() {
        let config = "[keymap]\nlook = [\"<F2>\"]\ngo_to_agent = []\n";
        let mut app = app_with_config(test_fs::fixture(), config);
        look_with(&mut app, "<F2>");
        says(&mut app, AgentState::NeedsUser, None);

        let line = line(&render_pane(&mut app, 113, 16));

        assert!(
            line.ends_with(" F2 back") && !line.contains("answer"),
            "{line}"
        );
    }

    #[test]
    fn no_key_shows_that_another_part_of_the_pane_would_take() {
        for keys in ["<C-w>j", "/", "?"] {
            let mut app = looking_app();
            press(&mut app, keys);

            let line = line(&render_pane(&mut app, 113, 16));

            assert!(!line.contains("back"), "{keys}: {line}");
        }
    }

    #[test]
    fn a_key_can_be_pressed_with_the_pointer() {
        let mut app = looking_app();
        says(&mut app, AgentState::NeedsUser, None);
        let terminal = render_pane(&mut app, 113, 16);
        let line = line(&terminal);
        let mouse = |kind, text: &str| MouseEvent {
            kind,
            column: u16::try_from(line.find(text).unwrap()).unwrap(),
            row: 15,
            modifiers: KeyModifiers::NONE,
        };
        let fs = test_fs::fixture_fs();
        let now = test_fs::now();

        flow_for_mouse(&mut app, mouse(MouseEventKind::Moved, "answer"), &fs, now);
        let hovered = render_pane(&mut app, 113, 16);
        let at = u16::try_from(line.find("answer").unwrap()).unwrap();
        let lit = |terminal: &Terminal<TestBackend>, x| {
            terminal.backend().buffer()[(x, 15)]
                .modifier
                .contains(Modifier::UNDERLINED)
        };
        assert!(lit(&hovered, at) && !lit(&terminal, at));

        let click = |app: &mut App, text: &str| {
            for kind in [MouseEventKind::Down, MouseEventKind::Up] {
                flow_for_mouse(app, mouse(kind(MouseButton::Left), text), &fs, now);
            }
        };
        click(&mut app, "ga");
        assert_eq!(app.take_rex_requests(), [Request::GoToAgent]);

        click(&mut app, "Space");
        assert!(!app.is_look_open());
    }

    #[test]
    fn the_frames_title_ends_in_the_control_that_puts_the_panes_back() {
        let mut app = looking_app();
        app.set_shades(&van_helsing_shades());
        let terminal = render_pane(&mut app, 113, 16);
        let title = row_text(&terminal, 0);
        let frame = &title[..usize::from(113 - PANE - 2)];
        assert!(frame.ends_with("- >< +"), "{frame}");
        let restore = u16::try_from(frame.rfind("><").unwrap()).unwrap();
        let ground = |terminal: &Terminal<TestBackend>, x| terminal.backend().buffer()[(x, 0)].bg;

        move_to(&mut app, (restore, 0));
        let lit = render_pane(&mut app, 113, 16);
        let menu = app.shades().on(Ground::Menu, Color::Reset).unwrap().bg;
        let cells = [restore - 2, restore - 1, restore, restore + 1, restore + 2];
        assert_eq!(
            cells.map(|x| Some(ground(&lit, x)) == menu),
            [false, true, true, true, true]
        );
        assert_eq!(ground(&lit, restore + 3), ground(&terminal, restore + 3));

        click_at(&mut app, (restore, 0), 0);
        assert!(!app.is_look_open());
        assert_eq!(
            app.take_rex_requests(),
            [Request::UnwatchAgent, Request::Unzoom]
        );
    }

    #[test]
    fn a_rows_menu_offers_the_way_back() {
        for (keys, first) in [("Gm", "open the page"), ("Glm", "go back")] {
            let mut app = looking_app();
            press(&mut app, keys);
            render_sized(&mut app, 113, 16);

            let opened = render_after(&mut app, (113, 16), theme::MENU_OPENS);
            let screen = opened.backend().to_string();

            assert!(screen.contains(first), "{keys}:\n{screen}");
            assert!(screen.contains("put the panes back"), "{keys}:\n{screen}");
        }
    }

    #[test]
    fn a_look_draws_in_a_window_of_any_size() {
        for width in [1, 2, 95, 96, 97, 200] {
            for height in [1, 2, 3, 41] {
                let mut app = looking_app();
                says(&mut app, AgentState::NeedsUser, Some("Which one?"));

                let resized = Event::Resize(width, height);
                flow_for_input(&mut app, &resized, &test_fs::fixture_fs());
                render_pane(&mut app, width, height);
            }
        }
    }

    #[test]
    fn a_frame_drawn_before_the_resize_arrives_shows_no_preview_over_the_tree() {
        let mut app = looking_app();

        let terminal = render_pane(&mut app, PANE, 16);

        assert!(!terminal.backend().to_string().contains(" .git ---"));
    }
}
