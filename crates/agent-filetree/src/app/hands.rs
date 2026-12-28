//! Whose the tree's cursor is: the agent's, which takes it to each file it reads, changes or
//! commits, or the user's.

use std::cmp::Reverse;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agent_filetree::keymap::Action;
use agent_filetree::tree::Fs;
use agent_filetree_core::{Badge, Touch};
use crossterm::event::{Event, KeyEventKind, MouseEventKind};

use super::activity::ShownTouches;
use super::shimmer::in_root;
use super::view::Direction;
use super::{App, Flow, Notice, PaneFocus};

/// Gives the cursor to the agent, starting on the file it is on.
pub const GO_TO_AGENT_FILE: Action = Action {
    name: "go_to_agent_file",
    default_keys: &["f"],
    description: "follow the agent",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&GO_TO_AGENT_FILE];

/// Performs `action` when it is this module's.
pub(super) fn perform(app: &mut App, action: &Action) -> Option<Flow> {
    if action != &GO_TO_AGENT_FILE {
        return None;
    }
    app.close_file();
    app.leave_feed();
    app.give_to_agent(Next::Asked);

    Some(Flow::Redraw)
}

/// How many rows show above and below the agent's file.
const CONTEXT: usize = 2;
/// How long the tree waits after the pointer moves over it, so no row slides away from a user
/// who is aiming at it.
const POINTER_HOLD: Duration = Duration::from_secs(2);
/// How long after the last input the cursor goes back to the agent when the terminal can't say
/// that the user left the pane.
const IDLE: Duration = Duration::from_secs(30);

/// Whose the cursor is, and where the agent takes it next.
#[derive(Debug, Default)]
pub(super) struct Hands {
    holder: Holder,
    next: Next,
    /// The last key press, click, drag or wheel turn.
    last_input: Option<SystemTime>,
    /// The last key press or button release.
    last_act: Option<SystemTime>,
    /// Until when the agent leaves the cursor where a prompt put it.
    held_until: Option<SystemTime>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Holder {
    #[default]
    Agent,
    User,
}

/// A file the agent is working on that nothing on screen stands for.
#[derive(Debug, PartialEq, Eq)]
pub struct AgentPointer {
    /// Which way its row, or its nearest folder's, is; `None` while a page is over the tree.
    pub direction: Option<Direction>,
    pub badge: Badge,
    pub name: String,
}

/// Which of the agent's files takes the cursor next.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Next {
    /// The one a call runs on, else the newest.
    #[default]
    Current,
    /// The same, for a key press, which hears when there is none.
    Asked,
    /// The one a call runs on, else the next one touched.
    Running,
    /// The newest one touched after this, in epoch milliseconds.
    After(u64),
}

impl Next {
    /// Whether the file of `touch` may take the cursor at `now`.
    fn takes(self, touch: &Touch, now: SystemTime) -> bool {
        match self {
            Self::Current | Self::Asked => true,
            Self::Running => touch.is_running(epoch_millis(now)),
            Self::After(at) => touch.at > at,
        }
    }
}

impl App {
    /// Records `input` at `now` when it is a key press or a mouse event other than a move,
    /// redrawing when that ends the corner's word on the files the last turn changed.
    pub fn note_input(&mut self, input: &Event, now: SystemTime) -> Flow {
        let is_input = match input {
            Event::Key(key) => key.kind == KeyEventKind::Press,
            Event::Mouse(mouse) => mouse.kind != MouseEventKind::Moved,
            _ => false,
        };
        if is_input {
            self.hands.last_input = Some(now);
        }

        let is_act = match input {
            Event::Mouse(mouse) => matches!(mouse.kind, MouseEventKind::Up(_)),
            _ => is_input,
        };
        if !is_act {
            return Flow::Continue;
        }

        let before = self.changed_last_turn();
        self.hands.last_act = Some(now);

        if self.changed_last_turn() == before {
            Flow::Continue
        } else {
            Flow::Redraw
        }
    }

    /// Whether the user has pressed a key or clicked since `at`, in epoch milliseconds.
    pub(super) fn has_acted_since(&self, at: u64) -> bool {
        self.hands
            .last_act
            .is_some_and(|last_act| epoch_millis(last_act) >= at)
    }

    /// How long ago the last input was at `now`; `None` before the first.
    pub(super) fn idle_for(&self, now: SystemTime) -> Option<Duration> {
        let last_input = self.hands.last_input?;
        Some(now.duration_since(last_input).unwrap_or_default())
    }

    /// Makes the cursor the user's: the agent neither moves the tree nor opens a folder in it.
    pub(super) fn give_to_user(&mut self) {
        self.hands.holder = Holder::User;
    }

    /// Makes the cursor the agent's, which goes to the file `next` picks.
    pub(super) fn give_to_agent(&mut self, next: Next) {
        self.hands.holder = Holder::Agent;
        self.hands.next = next;
        self.hands.held_until = None;
    }

    pub(super) fn is_cursor_users(&self) -> bool {
        self.hands.holder == Holder::User
    }

    /// Leaves the cursor where it is until `until`, without making it the user's.
    pub(super) fn hold_cursor(&mut self, until: SystemTime) {
        self.hands.held_until = Some(until);
    }

    /// Gives the cursor back to the agent once the user left it, unless a view of theirs shows.
    pub(super) fn hand_back(&mut self) {
        if self.is_cursor_users() && !self.has_users_view() {
            self.give_to_agent(Next::Running);
        }
    }

    /// Starts on the file of a session that just came to show, unless a view of the user's does.
    pub(super) fn start_with_agent(&mut self) {
        if !self.has_users_view() {
            self.give_to_agent(Next::Current);
        }
    }

    /// Whether something the user opened or marked still shows.
    fn has_users_view(&self) -> bool {
        self.is_file_opened()
            || self.is_feed_active()
            || self.is_palette_open()
            || self.search.is_active()
            || !self.marks.is_empty()
    }

    /// Hands back after `IDLE` without input, unless the terminal says the pane has the focus.
    fn hand_back_when_idle(&mut self, now: SystemTime) {
        let is_idle = self.idle_for(now).is_some_and(|idle| idle >= IDLE);
        if is_idle && self.pane_focus != PaneFocus::Focused {
            self.hand_back();
        }
    }

    /// How long until the agent may move the tree, zero when it may now; `None` while only input
    /// can let it: the cursor is the user's, a list or a prompt has the keys, or a button is down.
    pub(super) fn agent_turn_in(&self, now: SystemTime) -> Option<Duration> {
        let is_held = self.is_cursor_users()
            || self.is_palette_open()
            || self.search.prompt().is_open()
            || self.is_button_down();
        if is_held {
            return None;
        }

        let pointer_rests_at = self.pointer_moved_over_tree().map(|at| at + POINTER_HOLD);
        let wait = [self.hands.held_until, pointer_rests_at]
            .into_iter()
            .flatten()
            .filter_map(|until| until.duration_since(now).ok())
            .max();

        Some(wait.unwrap_or_default())
    }

    /// How long until a file the agent touched meanwhile takes the cursor; `None` while none
    /// waits for the clock alone.
    pub(super) fn next_follow(&self, now: SystemTime) -> Option<Duration> {
        self.agent_turn_in(now)
            .filter(|wait| !wait.is_zero() && !self.next_agent_files(now).is_empty())
    }

    /// Reveals the files the agent read, changed or committed and takes the cursor to the next of
    /// them that has a row, when the tree is the agent's to move at `now`. One whose row has yet to
    /// come keeps its turn.
    pub(super) fn follow_agent(&mut self, now: SystemTime, fs: &impl Fs) {
        self.hand_back_when_idle(now);
        if self.agent_turn_in(now) != Some(Duration::ZERO) {
            return;
        }

        self.reveal_recent(now, fs);

        let files = self.next_agent_files(now);
        let is_asked = self.hands.next == Next::Asked;
        self.hands.next = self.newest_met(now).map_or(Next::Current, Next::After);

        let row = files
            .into_iter()
            .find_map(|(path, at)| self.open_to(&path, at, fs));
        if let Some(row) = row {
            self.view.move_near(row, CONTEXT, self.tree_lines());
            self.show_folder();
            self.notice.take_if(|notice| *notice == Notice::NoAgentFile);
        } else if is_asked {
            self.notice = Some(Notice::NoAgentFile);
        }
    }

    /// The paths and starts of the touches that may take the cursor next, the first choice first. A
    /// moved file takes it to its new row alone. One in a closed folder may turn out to have no
    /// row.
    fn next_agent_files(&self, now: SystemTime) -> Vec<(PathBuf, u64)> {
        let next = self.hands.next;
        let Some(touches) = self.shown_touches() else {
            return Vec::new();
        };

        let mut files: Vec<_> = file_touches(&touches, self.root())
            .filter(|(_, touch)| touches.destination(touch).is_none())
            .filter(|(path, touch)| next.takes(touch, now) && !self.lacks_row(path))
            .collect();
        files.sort_by_key(|&(path, touch)| {
            let is_running =
                matches!(next, Next::Current | Next::Asked) && touch.is_running(epoch_millis(now));
            (Reverse((is_running, touch.at)), path)
        });

        files
            .into_iter()
            .map(|(path, touch)| (path.clone(), touch.at))
            .collect()
    }

    /// Opens the folders above `path`, which a call touched at `at`, and returns its row. They
    /// close again when it has none.
    fn open_to(&mut self, path: &Path, at: u64, fs: &impl Fs) -> Option<usize> {
        let closed = self.closed_ancestors(path);
        self.reveal_touched(path, at, fs);

        let row = self.row_of(path);
        if row.is_none() && !closed.is_empty() {
            for folder in closed {
                if let Some(id) = self.tree.find(&folder) {
                    self.tree.collapse(id);
                }
            }
            self.refresh_rows(self.cursor_node());
        }

        row
    }

    /// The start of the newest touch that had its turn with the cursor at `now`: every one but
    /// those the cursor goes to once their rows come, and those on a moved file's old row.
    fn newest_met(&self, now: SystemTime) -> Option<u64> {
        let next = self.hands.next;
        let touches = self.shown_touches()?;

        file_touches(&touches, self.root())
            .filter(|(_, touch)| touches.destination(touch).is_none())
            .filter(|(path, touch)| !(next.takes(touch, now) && self.awaits_row(path, touch, now)))
            .map(|(_, touch)| touch.at)
            .max()
    }

    /// The file a call runs on while the cursor is the user's and neither a row on screen nor the
    /// page over the tree stands for it.
    pub fn agent_pointer(&self, now: SystemTime) -> Option<AgentPointer> {
        if !self.is_cursor_users() || self.is_palette_open() {
            return None;
        }
        let touches = self.shown_touches()?;
        let (path, touch) = file_touches(&touches, self.root())
            .filter(|(_, touch)| touch.is_running(epoch_millis(now)))
            .max_by_key(|(path, touch)| (touch.at, Reverse(*path)))?;

        let row = path.ancestors().find_map(|path| self.row_of(path))?;
        let direction = if self.is_page_covering() {
            if self.page_path() == Some(path) {
                return None;
            }
            None
        } else {
            Some(self.way_off_screen(row)?)
        };

        Some(AgentPointer {
            direction,
            badge: touch.badge?,
            name: path.file_name()?.to_string_lossy().into_owned(),
        })
    }

    /// Which way `row` is off the tree's screen; `None` while it shows.
    fn way_off_screen(&self, row: usize) -> Option<Direction> {
        let line = self.tree_lines().line_of(row);

        if line < self.offset() {
            Some(Direction::Up)
        } else if line >= self.offset() + self.view.height().get() {
            Some(Direction::Down)
        } else {
            None
        }
    }
}

/// The shown touches under `root` whose calls read or changed a file, by path.
pub(super) fn file_touches<'a>(
    touches: &'a ShownTouches<'_>,
    root: &'a Path,
) -> impl Iterator<Item = (&'a PathBuf, &'a Touch)> {
    in_root(touches.rows, root)
        .flat_map(|(path, row)| row.iter().map(move |touch| (path, touch)))
        .filter(|(_, touch)| {
            matches!(
                touch.badge,
                Some(Badge::Read | Badge::Edited | Badge::Created | Badge::Deleted)
            ) && touches.shows(touch)
        })
}

/// `at` as an Activity stamps it.
pub fn epoch_millis(at: SystemTime) -> u64 {
    let since_epoch = at.duration_since(UNIX_EPOCH).unwrap_or_default();
    u64::try_from(since_epoch.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::Path;
    use std::time::Duration;

    use agent_filetree::rex::News;
    use agent_filetree::theme::GlyphSet;
    use agent_filetree::watch::Changes;
    use agent_filetree_core::{Activity, Kind, Phase, WriteKind};
    use crossterm::event::{Event, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    use ratatui::layout::Rect;

    use super::Direction;
    use crate::app::shimmer::tests::{ended_edit_of, hear, read_of, started_edit_of, touch};
    use crate::app::tests::{app, app_with_tree, feed, relative_cursor_path};
    use crate::app::{self, App, AppEvent, Notice, flow_for_event, flow_for_input, flow_for_mouse};
    use crate::test_fs::{self, MemFs, NOW_MS, ROOT};

    const SECOND: Duration = Duration::from_secs(1);

    /// Brings `app` up to `millis` after the fixture's now, as a frame then does.
    fn advance(app: &mut App, millis: u64) {
        app.advance(
            test_fs::now() + Duration::from_millis(millis),
            &test_fs::fixture_fs(),
        );
    }

    /// Takes the keys out of the companion's pane.
    pub(in crate::app) fn blur(app: &mut App) {
        flow_for_input(app, &Event::FocusLost, &test_fs::fixture_fs());
    }

    fn press(app: &mut App, keys: &str) {
        feed(app, keys, &test_fs::fixture_fs());
    }

    /// Sends `kind` at `column` and `row`, `millis` after the fixture's now, noted as input.
    fn mouse(app: &mut App, kind: MouseEventKind, (column, row): (u16, u16), millis: u64) {
        let event = MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        let now = test_fs::now() + Duration::from_millis(millis);
        app.note_input(&Event::Mouse(event), now);
        flow_for_mouse(app, event, &test_fs::fixture_fs(), now);
    }

    fn click(app: &mut App, at: (u16, u16), millis: u64) {
        mouse(app, MouseEventKind::Down(MouseButton::Left), at, millis);
        mouse(app, MouseEventKind::Up(MouseButton::Left), at, millis);
    }

    /// An app 12 rows high whose agent read `modified.rs` at `NOW_MS`, drawn once.
    fn following() -> App {
        let mut app = app();
        app.set_viewport(12);
        touch(&mut app, read_of("modified.rs", NOW_MS));
        advance(&mut app, 0);
        app.clear_targets();
        app.set_areas(Rect::new(0, 0, 40, 12), None);
        app
    }

    #[track_caller]
    fn assert_cursor(app: &App, file: &str) {
        assert_eq!(relative_cursor_path(app), Path::new(file));
    }

    #[test]
    fn the_cursor_starts_on_the_file_a_call_runs_on() {
        let mut app = app();
        app.set_viewport(12);
        touch(&mut app, started_edit_of("README.md", NOW_MS - 20_000));
        hear(&mut app, read_of("modified.rs", NOW_MS - 10_000));

        advance(&mut app, 0);
        assert_cursor(&app, "README.md");

        advance(&mut app, 100);
        assert_cursor(&app, "README.md");
    }

    #[test]
    fn the_cursor_starts_on_the_newest_file_when_no_call_runs() {
        let mut app = app();
        app.set_viewport(12);
        touch(&mut app, read_of("docs/config.md", NOW_MS - 600_000));
        hear(&mut app, read_of("modified.rs", NOW_MS - 900_000));

        advance(&mut app, 0);

        assert_cursor(&app, "docs/config.md");
    }

    #[test]
    fn the_cursor_goes_to_each_file_the_agent_touches() {
        let mut app = following();
        assert_cursor(&app, "modified.rs");

        hear(&mut app, started_edit_of("docs/config.md", NOW_MS + 1_000));
        advance(&mut app, 1_000);
        assert_cursor(&app, "docs/config.md");

        hear(&mut app, ended_edit_of("docs/config.md", NOW_MS + 2_000));
        hear(&mut app, read_of("README.md", NOW_MS + 3_000));
        advance(&mut app, 3_000);
        assert_cursor(&app, "README.md");
    }

    #[test]
    fn the_agents_file_shows_with_two_rows_around_it() {
        let mut app = app();
        app.set_viewport(5);
        touch(&mut app, read_of("ignored.log", NOW_MS));

        advance(&mut app, 0);

        let line = app.cursor() - app.offset();
        assert_eq!(line, 2);
    }

    #[test]
    fn a_folder_the_agent_searches_never_takes_the_cursor() {
        let mut app = following();
        hear(
            &mut app,
            Activity {
                paths: vec![Path::new(ROOT).join("docs")],
                at: NOW_MS + 1_000,
                ..test_fs::activity("call_search", Kind::Search, Phase::Succeeded)
            },
        );

        advance(&mut app, 1_000);

        assert_cursor(&app, "modified.rs");
    }

    #[test]
    fn a_key_a_click_or_the_wheel_takes_the_cursor_from_the_agent() {
        type Act = fn(&mut App);
        let acts: [(&str, Act); 4] = [
            ("a key", |app| press(app, "k")),
            ("a click", |app| click(app, (20, 2), 0)),
            ("a click on the blank", |app| {
                app.clear_targets();
                app.set_areas(Rect::new(0, 0, 40, 30), None);
                click(app, (20, 25), 0);
            }),
            ("the wheel", |app| {
                mouse(app, MouseEventKind::ScrollUp, (20, 1), 0);
            }),
        ];

        for (name, act) in acts {
            let mut app = following();
            act(&mut app);
            let (cursor, offset) = (relative_cursor_path(&app), app.offset());

            hear(&mut app, read_of("docs/config.md", NOW_MS + 10_000));
            advance(&mut app, 10_000);

            assert_eq!(relative_cursor_path(&app), cursor, "after {name}");
            assert_eq!(app.offset(), offset, "after {name}");
            let docs = app.tree().find(Path::new("docs")).unwrap();
            assert!(!app.tree().node(docs).is_expanded(), "after {name}");
        }
    }

    #[test]
    fn ways_to_look_leave_the_cursor_to_the_agent() {
        type Act = fn(&mut App);
        let acts: [(&str, Act); 7] = [
            ("help", |app| press(app, "?<Esc>")),
            ("hovering", |app| {
                mouse(app, MouseEventKind::Moved, (20, 1), 0);
            }),
            ("an icon", |app| click(app, (0, 1), 0)),
            ("opening the activity", |app| press(app, "A")),
            ("resizing the activity", |app| press(app, "A<C-w>+<C-w>-")),
            ("the corner", |app| {
                app.place_target(Rect::new(39, 20, 1, 1), app::Target::Corner);
                click(app, (39, 20), 0);
                assert!(app.is_feed_shown());
            }),
            ("the activity's rule", |app| {
                press(app, "A");
                app.set_feed_area(Rect::new(0, 12, 40, 8));
                mouse(app, MouseEventKind::Down(MouseButton::Left), (5, 12), 0);
                mouse(app, MouseEventKind::Drag(MouseButton::Left), (5, 10), 0);
                mouse(app, MouseEventKind::Up(MouseButton::Left), (5, 10), 0);
            }),
        ];

        for (name, act) in acts {
            let mut app = following();
            act(&mut app);

            hear(&mut app, read_of("README.md", NOW_MS + 10_000));
            advance(&mut app, 10_000);

            assert_eq!(
                relative_cursor_path(&app),
                Path::new("README.md"),
                "after {name}"
            );
        }
    }

    #[test]
    fn f_goes_to_the_agents_file_and_follows_on() {
        let mut app = following();
        press(&mut app, "ggl");

        press(&mut app, "f");
        advance(&mut app, 1_000);
        assert_cursor(&app, "modified.rs");

        hear(&mut app, read_of("README.md", NOW_MS + 2_000));
        advance(&mut app, 2_000);
        assert_cursor(&app, "README.md");
    }

    #[test]
    fn f_takes_the_keys_back_from_the_preview_and_the_feed() {
        for keys in ["Gl", "<C-w>j"] {
            let mut app = following();
            press(&mut app, keys);

            press(&mut app, "f");
            advance(&mut app, 1_000);

            assert_cursor(&app, "modified.rs");
            assert!(!app.is_feed_active(), "after {keys}");
            assert_eq!(
                app.active_region(),
                crate::app::Region::Tree,
                "after {keys}"
            );
        }
    }

    #[test]
    fn f_says_when_the_agent_has_no_file_here() {
        let mut app = app();

        press(&mut app, "f");
        advance(&mut app, 0);

        assert_eq!(app.notice(), Some(Notice::NoAgentFile));
    }

    #[test]
    fn leaving_the_pane_hands_the_cursor_back_at_the_agents_next_file() {
        let mut app = following();
        press(&mut app, "gg");
        let cursor = relative_cursor_path(&app);

        blur(&mut app);
        advance(&mut app, 1_000);
        assert_eq!(
            relative_cursor_path(&app),
            cursor,
            "while the agent is idle"
        );

        hear(&mut app, read_of("README.md", NOW_MS + 2_000));
        advance(&mut app, 2_000);
        assert_cursor(&app, "README.md");
    }

    #[test]
    fn leaving_the_pane_goes_to_the_file_a_call_runs_on() {
        let mut app = following();
        hear(&mut app, started_edit_of("README.md", NOW_MS));
        advance(&mut app, 0);
        press(&mut app, "gg");

        blur(&mut app);
        advance(&mut app, 1_000);

        assert_cursor(&app, "README.md");
    }

    #[test]
    fn leaving_the_pane_keeps_the_cursor_while_something_of_the_users_is_open() {
        for keys in ["ggv", "/lib<CR>", "Gl", "G<CR>", "<C-w>j", "g/x<CR>"] {
            let mut app = following();
            press(&mut app, keys);
            let cursor = relative_cursor_path(&app);

            blur(&mut app);
            hear(&mut app, read_of("docs/config.md", NOW_MS + 60_000));
            advance(&mut app, 60_000);

            assert_eq!(relative_cursor_path(&app), cursor, "after {keys}");
        }
    }

    #[test]
    fn leaving_the_pane_keeps_the_cursor_while_a_look_is_open() {
        let fs = test_fs::fixture_fs();
        let mut app = following();
        app.lay_out_look(Rect::new(0, 0, 120, 40));
        press(&mut app, "gg<Space>");
        flow_for_event(&mut app, AppEvent::Rex(News::Place(None)), &fs);
        assert!(app.is_look_open());
        let cursor = relative_cursor_path(&app);

        blur(&mut app);
        hear(&mut app, read_of("README.md", NOW_MS + 60_000));
        advance(&mut app, 60_000);

        assert_eq!(relative_cursor_path(&app), cursor);
    }

    #[test]
    fn a_press_whose_release_never_came_ends_at_the_next_plain_move() {
        let mut app = following();
        hear(&mut app, read_of("README.md", NOW_MS + 10_000));
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), (0, 1), 0);

        mouse(&mut app, MouseEventKind::Moved, (0, 1), 1_000);
        advance(&mut app, 10_000);

        assert_cursor(&app, "README.md");
    }

    #[test]
    fn the_cursor_stays_the_users_as_long_as_the_pane_is_focused() {
        let fs = test_fs::fixture_fs();
        let mut app = following();
        flow_for_input(&mut app, &Event::FocusGained, &fs);
        mouse(&mut app, MouseEventKind::ScrollUp, (20, 1), 0);
        let cursor = relative_cursor_path(&app);

        hear(&mut app, read_of("README.md", NOW_MS + 3_600_000));
        advance(&mut app, 3_600_000);

        assert_eq!(relative_cursor_path(&app), cursor);
    }

    #[test]
    fn a_terminal_that_reports_no_focus_hands_back_after_thirty_seconds() {
        for (millis, goes) in [(29_999, false), (30_000, true)] {
            let mut app = following();
            mouse(&mut app, MouseEventKind::ScrollUp, (20, 1), 0);

            hear(&mut app, started_edit_of("README.md", NOW_MS + 20_000));
            advance(&mut app, millis);

            assert_eq!(
                relative_cursor_path(&app) == Path::new("README.md"),
                goes,
                "{millis} ms"
            );
        }
    }

    #[test]
    fn the_agent_waits_while_the_pointer_moves_over_the_tree() {
        let mut app = following();
        mouse(&mut app, MouseEventKind::Moved, (20, 1), 500);
        hear(&mut app, read_of("README.md", NOW_MS + 1_000));

        advance(&mut app, 1_000);
        assert_cursor(&app, "modified.rs");
        let wake = app.next_follow(test_fs::now() + SECOND);
        assert_eq!(wake, Some(Duration::from_millis(1_500)));

        advance(&mut app, 2_500);
        assert_cursor(&app, "README.md");
        assert_eq!(app.next_follow(test_fs::now() + 3 * SECOND), None);
    }

    #[test]
    fn the_agent_waits_while_a_button_is_down_or_the_keys_are_listed() {
        let mut app = following();
        hear(&mut app, read_of("README.md", NOW_MS + 10_000));

        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), (0, 1), 0);
        advance(&mut app, 10_000);
        assert_cursor(&app, "modified.rs");
        assert_eq!(app.next_follow(test_fs::now() + 10 * SECOND), None);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), (0, 9), 0);

        press(&mut app, "?");
        advance(&mut app, 10_000);
        assert_cursor(&app, "modified.rs");
        press(&mut app, "<Esc>");
        advance(&mut app, 10_000);
        assert_cursor(&app, "README.md");
    }

    /// An app drawn in `glyphs` whose agent started editing `file` while the user's cursor is on
    /// the first row.
    pub(crate) fn working_below(file: &str, glyphs: GlyphSet) -> App {
        let sections = crate::load_config("").unwrap();
        let mut app = App::new(test_fs::fixture(), glyphs, sections);
        touch(&mut app, started_edit_of(file, NOW_MS));
        app.give_to_user();
        app
    }

    /// Where the footer points `millis` after the fixture's now, as an arrow and a name.
    fn pointer(app: &App, millis: u64) -> Option<(Direction, String)> {
        let now = test_fs::now() + Duration::from_millis(millis);
        app.agent_pointer(now)
            .and_then(|pointer| Some((pointer.direction?, pointer.name)))
    }

    #[test]
    fn a_running_call_off_the_users_screen_is_pointed_at() {
        for (file, keys, expected) in [
            ("README.md", "gg", Some(Direction::Down)),
            ("crates/Cargo.toml", "G", Some(Direction::Up)),
            ("README.md", "Gk", None),
            // Its folder is closed, so the folder's row stands for it.
            ("docs/config.md", "gg", None),
            ("docs/config.md", "GzMgg", None),
        ] {
            let mut app = app();
            app.set_viewport(8);
            press(&mut app, keys);
            touch(&mut app, started_edit_of(file, NOW_MS));
            app.give_to_user();

            let name = file.rsplit('/').next().unwrap();
            assert_eq!(
                pointer(&app, 10_000),
                expected.map(|direction| (direction, name.to_owned())),
                "{file} after {keys}"
            );
        }
    }

    #[test]
    fn nothing_is_pointed_at_while_the_agent_has_the_cursor_or_is_idle() {
        let mut app = app();
        app.set_viewport(8);
        touch(&mut app, started_edit_of("README.md", NOW_MS));
        assert_eq!(pointer(&app, 0), None);

        app.give_to_user();
        assert!(pointer(&app, 0).is_some());

        hear(&mut app, ended_edit_of("README.md", NOW_MS + 1_000));
        assert_eq!(pointer(&app, 5_000), None);
    }

    #[test]
    fn a_new_session_starts_on_its_own_agents_file() {
        let mut app = following();
        press(&mut app, "gg");
        let read = Activity {
            session_id: "ses_b".into(),
            root_session_id: "ses_b".into(),
            ..read_of("README.md", NOW_MS - 60_000)
        };
        hear(&mut app, read);

        let shown = AppEvent::Followed(test_fs::shows("ses_b", ROOT));
        flow_for_event(&mut app, shown, &test_fs::fixture_fs());
        advance(&mut app, 1_000);

        assert_cursor(&app, "README.md");
    }

    #[test]
    fn a_deleted_file_takes_the_cursor_on_its_row() {
        let mut app = app_with_tree(test_fs::fixture());
        app.set_viewport(12);
        touch(
            &mut app,
            Activity {
                write_kind: Some(WriteKind::Deleted),
                ..ended_edit_of("gone.rs", NOW_MS)
            },
        );

        // The next frame's rows have the deleted file's.
        advance(&mut app, 0);

        assert_cursor(&app, "gone.rs");
    }

    /// The fixture's folders once `files` are in them, each with the folders above it.
    pub(in crate::app) fn fs_with(files: &[&str]) -> MemFs {
        let mut fs = test_fs::fixture_fs();
        for file in files {
            let mut entry = test_fs::file("", 1, 0);
            for path in Path::new(file).ancestors() {
                let (Some(name), Some(folder)) = (path.file_name(), path.parent()) else {
                    break;
                };
                entry.name = name.to_owned();
                let listing = fs.dirs.entry(Path::new(ROOT).join(folder)).or_default();
                if listing.iter().all(|listed| listed.name != entry.name) {
                    listing.push(entry);
                }
                entry = test_fs::dir("", 0);
            }
        }
        fs
    }

    /// A call that creates `files`, in `phase` since `at`.
    pub(in crate::app) fn creation_of(files: &[&str], phase: Phase, at: u64) -> Activity {
        Activity {
            write_kind: Some(WriteKind::Created),
            paths: files
                .iter()
                .map(|file| Path::new(ROOT).join(file))
                .collect(),
            at,
            ..test_fs::activity(&format!("call_{files:?}"), Kind::Write, phase)
        }
    }

    /// Brings `app` up to `millis` after the fixture's now, as the watcher reports what `fs` holds.
    pub(in crate::app) fn rescan(app: &mut App, fs: &MemFs, millis: u64) {
        let changes = Changes {
            rescan: true,
            ..Changes::default()
        };
        flow_for_event(app, AppEvent::Changed(changes), fs);
        app.advance(test_fs::now() + Duration::from_millis(millis), fs);
    }

    /// Hears a call that creates `files` start and end, `millis` after the fixture's now, each
    /// followed by a frame that has yet to hear from the watcher.
    fn create(app: &mut App, files: &[&str], [start, end]: [u64; 2]) {
        for (phase, millis) in [(Phase::Started, start), (Phase::Succeeded, end)] {
            hear(app, creation_of(files, phase, NOW_MS + millis));
            advance(app, millis);
        }
    }

    #[test]
    fn the_cursor_goes_to_a_created_file_when_its_row_comes() {
        for file in ["new.rs", "crates/new.rs", "src/parser/new.rs"] {
            for [start, end] in [[1_000, 1_050], [1_000, 60_000]] {
                let mut app = following();
                create(&mut app, &[file], [start, end]);
                assert_cursor(&app, "modified.rs");

                rescan(&mut app, &fs_with(&[file]), end + 250);

                assert_cursor(&app, file);
            }
        }
    }

    #[test]
    fn the_cursor_starts_on_the_file_a_session_creates_first() {
        let mut app = app();
        app.set_viewport(12);
        let start = creation_of(&["src/new.rs"], Phase::Started, NOW_MS);
        touch(&mut app, start);
        advance(&mut app, 0);

        rescan(&mut app, &fs_with(&["src/new.rs"]), 250);

        assert_cursor(&app, "src/new.rs");
    }

    #[test]
    fn the_cursor_ends_on_the_newest_of_the_files_created_whichever_row_comes_first() {
        for (first, last) in [("a/old.rs", "b/new.rs"), ("b/new.rs", "a/old.rs")] {
            let mut app = following();
            create(&mut app, &["a/old.rs"], [1_000, 1_050]);
            create(&mut app, &["b/new.rs"], [1_100, 1_150]);

            rescan(&mut app, &fs_with(&[first]), 1_300);
            assert_cursor(&app, first);

            rescan(&mut app, &fs_with(&[first, last]), 1_500);
            assert_cursor(&app, "b/new.rs");
        }
    }

    #[test]
    fn a_call_that_creates_several_files_takes_the_cursor_to_the_first() {
        let files = ["src/b.rs", "src/a.rs", "tests/c.rs"];
        let mut app = following();
        create(&mut app, &files, [1_000, 1_050]);

        rescan(&mut app, &fs_with(&files), 1_300);

        assert_cursor(&app, "src/a.rs");
        for file in files {
            assert!(app.row_of(&Path::new(ROOT).join(file)).is_some(), "{file}");
        }
    }

    #[test]
    fn a_file_that_goes_before_its_row_comes_is_waited_for_no_longer_than_three_seconds() {
        let mut app = following();
        create(&mut app, &["src/scratch.rs"], [1_000, 1_050]);

        rescan(&mut app, &test_fs::fixture_fs(), 1_300);
        advance(&mut app, 4_050);
        let now = test_fs::now() + Duration::from_millis(4_050);
        assert!(!app.is_animating(now));

        rescan(&mut app, &fs_with(&["src/scratch.rs"]), 4_100);
        assert_cursor(&app, "modified.rs");

        hear(&mut app, read_of("README.md", NOW_MS + 5_000));
        advance(&mut app, 5_000);
        assert_cursor(&app, "README.md");
    }

    #[test]
    fn a_missing_file_leaves_the_cursor_to_the_other_files_touched() {
        let mut app = following();
        hear(&mut app, read_of("README.md", NOW_MS + 1_000));
        create(&mut app, &["scratch.rs"], [1_010, 1_050]);

        assert_cursor(&app, "README.md");
    }

    #[test]
    fn a_user_who_takes_the_cursor_before_the_row_comes_keeps_it() {
        for leaves in [false, true] {
            let mut app = following();
            create(&mut app, &["src/new.rs"], [1_000, 1_050]);
            press(&mut app, "gg");
            let cursor = relative_cursor_path(&app);
            if leaves {
                blur(&mut app);
                advance(&mut app, 1_200);
            }

            rescan(&mut app, &fs_with(&["src/new.rs"]), 1_300);

            assert_eq!(relative_cursor_path(&app), cursor, "leaves: {leaves}");
        }
    }

    #[test]
    fn leaving_the_pane_goes_to_the_file_a_call_is_creating_when_its_row_comes() {
        let mut app = following();
        press(&mut app, "gg");
        let start = creation_of(&["src/new.rs"], Phase::Started, NOW_MS + 1_000);
        hear(&mut app, start);
        advance(&mut app, 1_000);

        blur(&mut app);
        advance(&mut app, 2_000);
        rescan(&mut app, &fs_with(&["src/new.rs"]), 3_000);

        assert_cursor(&app, "src/new.rs");
    }

    #[test]
    fn f_goes_to_the_file_being_created_when_its_row_comes() {
        let mut app = following();
        create(&mut app, &["src/new.rs"], [1_000, 1_050]);
        press(&mut app, "gg");

        press(&mut app, "f");
        advance(&mut app, 1_100);
        assert_cursor(&app, "modified.rs");

        rescan(&mut app, &fs_with(&["src/new.rs"]), 1_300);
        assert_cursor(&app, "src/new.rs");
    }

    #[test]
    fn f_goes_to_the_newest_file_that_has_a_row() {
        for (newest, keys) in [
            ("scratch.rs", "gg"),
            ("scratch/new.rs", "gg"),
            ("docs/scratch.md", "gg"),
            (".git/config", "Hgg"),
        ] {
            let mut app = following();
            hear(&mut app, read_of(newest, NOW_MS + 1_000));
            press(&mut app, keys);

            press(&mut app, "f");
            advance(&mut app, 60_000);

            assert_cursor(&app, "modified.rs");
            assert_eq!(app.notice(), None, "{newest}");
        }
    }

    #[test]
    fn f_leaves_a_folder_closed_that_holds_none_of_the_files_touched() {
        let mut app = following();
        hear(&mut app, read_of("docs/scratch.md", NOW_MS + 1_000));

        press(&mut app, "ggf");
        advance(&mut app, 60_000);

        let docs = app.tree().find(Path::new("docs")).unwrap();
        assert!(!app.tree().node(docs).is_expanded());
        let config = Path::new(ROOT).join("docs/config.md");
        assert_eq!(app.row_of(&config), None);
    }

    #[test]
    fn f_goes_to_the_file_a_call_runs_on_before_a_newer_one() {
        let mut app = following();
        hear(&mut app, started_edit_of("README.md", NOW_MS));
        hear(&mut app, read_of("docs/config.md", NOW_MS + 1_000));

        press(&mut app, "ggf");
        advance(&mut app, 1_000);

        assert_cursor(&app, "README.md");
    }

    #[test]
    fn f_says_when_no_file_touched_has_a_row() {
        for file in ["scratch.rs", "docs/scratch.md"] {
            let mut app = app();
            touch(&mut app, read_of(file, NOW_MS));
            advance(&mut app, 60_000);
            assert_eq!(app.notice(), None, "{file} before f");

            press(&mut app, "f");
            advance(&mut app, 60_000);

            assert_eq!(app.notice(), Some(Notice::NoAgentFile), "{file}");
        }
    }

    #[test]
    fn the_word_that_there_is_no_file_goes_when_the_cursor_reaches_one() {
        let mut app = app();
        app.set_viewport(12);
        let start = creation_of(&["src/new.rs"], Phase::Started, NOW_MS);
        touch(&mut app, start);

        press(&mut app, "f");
        advance(&mut app, 1_000);
        assert_eq!(app.notice(), Some(Notice::NoAgentFile));

        rescan(&mut app, &fs_with(&["src/new.rs"]), 2_000);
        assert_cursor(&app, "src/new.rs");
        assert_eq!(app.notice(), None);
    }
}
