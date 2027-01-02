//! When the agent may move the tree: it opens folders to its files, scrolls to them and takes the
//! tree to its directory, but it never moves the cursor. Only the user's input does, `f` among it,
//! which goes to the agent's file.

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
use super::{App, Cause, Flow, Notice, PaneFocus};

/// Takes the cursor to the file the agent is on.
pub const GO_TO_AGENT_FILE: Action = Action {
    name: "go_to_agent_file",
    default_keys: &["f"],
    description: "go to the agent's file",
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
    app.give_to_agent();
    app.hands.is_asked = true;

    Some(Flow::Redraw)
}

/// How many rows show above and below the agent's file.
pub(super) const CONTEXT: usize = 2;
/// How long the tree waits after the user's last input or the pointer's last move over it, so no row
/// slides away from a user who is aiming at it.
const AIM_HOLD: Duration = Duration::from_secs(2);
/// How long after the last input the agent may scroll the tree or take it to another folder when the
/// terminal can't say that the user left the pane.
const IDLE: Duration = Duration::from_secs(30);

/// Whose the tree is, and what the user last did.
#[derive(Debug, Default)]
pub(super) struct Hands {
    holder: Holder,
    /// Whether the user asked for the agent's file since the last frame.
    is_asked: bool,
    /// The last key press, click, drag or wheel turn.
    last_input: Option<SystemTime>,
    /// The last key press or button release.
    last_act: Option<SystemTime>,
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

    /// Makes the tree the user's: the agent leaves its root and its scroll alone.
    pub(super) fn give_to_user(&mut self) {
        self.hands.holder = Holder::User;
    }

    /// Makes the tree the agent's, which may scroll it and take it to its own directory.
    pub(super) fn give_to_agent(&mut self) {
        self.hands.holder = Holder::Agent;
    }

    pub(super) fn is_tree_users(&self) -> bool {
        self.hands.holder == Holder::User
    }

    /// Gives the tree back to the agent once the user left it, unless a view of theirs shows.
    pub(super) fn hand_back(&mut self) {
        if !self.has_users_view() {
            self.give_to_agent();
        }
    }

    /// Whether something the user opened or marked still shows.
    pub(super) fn has_users_view(&self) -> bool {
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

    /// How long until the agent may scroll the tree or take it to another folder, zero when it may
    /// now; `None` while only input can let it: the tree is the user's, a list or a prompt has the
    /// keys, or a button is down.
    pub(super) fn agent_turn_in(&self, now: SystemTime) -> Option<Duration> {
        self.reveals_in(now).filter(|_| !self.is_tree_users())
    }

    /// How long until folders may open to the agent's files, zero when they may now; `None` while a
    /// list or a prompt has the keys, or a button is down.
    fn reveals_in(&self, now: SystemTime) -> Option<Duration> {
        if self.is_palette_open() || self.search.prompt().is_open() || self.is_button_down() {
            return None;
        }

        let last_input = self.hands.last_input.filter(|_| self.is_tree_users());
        let wait = [last_input, self.pointer_moved_over_tree()]
            .into_iter()
            .flatten()
            .filter_map(|aimed| (aimed + AIM_HOLD).duration_since(now).ok())
            .max();

        Some(wait.unwrap_or_default())
    }

    /// How long until a folder opens to a file the agent touched meanwhile; `None` while none waits
    /// for the clock alone.
    pub(super) fn next_reveal(&self, now: SystemTime) -> Option<Duration> {
        self.reveals_in(now)
            .filter(|wait| !wait.is_zero() && self.has_unrevealed(now))
    }

    /// Opens folders to the files the agent touched, when they may open at `now`, and takes the
    /// cursor to the agent's file when the user asked for it.
    pub(super) fn follow_agent(&mut self, now: SystemTime, fs: &impl Fs) {
        self.hand_back_when_idle(now);
        if self.reveals_in(now) == Some(Duration::ZERO) {
            self.reveal_recent(now, fs);
        }

        if std::mem::take(&mut self.hands.is_asked) {
            self.go_to_agent_file(now, fs);
        }
    }

    fn go_to_agent_file(&mut self, now: SystemTime, fs: &impl Fs) {
        let row = self
            .agent_files(now)
            .into_iter()
            .find_map(|(path, at)| self.open_to(&path, at, fs));

        if let Some(row) = row {
            self.view.move_near(row, CONTEXT, self.tree_lines());
            self.note_selection();
            self.show_folder();
            self.agent_scroll.note_asked(now);
        } else {
            self.notice = Some(Notice::NoAgentFile);
        }
    }

    /// The paths and starts of the touches on files, those of running calls first, then the newest.
    /// A moved file counts in its new row alone. One in a closed folder may turn out to have no row.
    fn agent_files(&self, now: SystemTime) -> Vec<(PathBuf, u64)> {
        let Some(touches) = self.shown_touches() else {
            return Vec::new();
        };

        let mut files: Vec<_> = file_touches(&touches, self.root())
            .filter(|(_, touch)| touches.destination(touch).is_none())
            .filter(|(path, _)| !touches.leaves_out(path) && !self.lacks_row(path))
            .collect();
        files.sort_by_key(|&(path, touch)| {
            (
                Reverse((touch.is_running(epoch_millis(now)), touch.at)),
                path,
            )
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
            self.refresh_rows(Cause::User(self.cursor_node()));
        }

        row
    }

    /// The file a call runs on while neither a row on screen nor the page over the tree stands for it.
    pub fn agent_pointer(&self, now: SystemTime) -> Option<AgentPointer> {
        if self.is_palette_open() {
            return None;
        }
        let touches = self.shown_touches()?;
        let (path, touch) = file_touches(&touches, self.root())
            .filter(|(path, touch)| {
                touch.is_running(epoch_millis(now)) && !touches.leaves_out(path)
            })
            .max_by_key(|(path, touch)| (touch.at, Reverse(*path)))?;

        let row = self.row_standing_for(path)?;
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
    pub(super) fn way_off_screen(&self, row: usize) -> Option<Direction> {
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
        .filter(|(_, touch)| touches.shows_file_touch(touch))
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

    use agent_filetree::theme::GlyphSet;
    use agent_filetree::watch::Changes;
    use agent_filetree_core::{Activity, Kind, Phase, WriteKind};
    use crossterm::event::{Event, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    use ratatui::layout::Rect;

    use super::Direction;
    use crate::app::shimmer::tests::{ended_edit_of, hear, read_of, started_edit_of, touch};
    use crate::app::tests::{app, app_with_tree, feed, relative_cursor_path};
    use crate::app::{App, AppEvent, Notice, flow_for_event, flow_for_input, flow_for_mouse};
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
    pub(in crate::app) fn mouse(
        app: &mut App,
        kind: MouseEventKind,
        (column, row): (u16, u16),
        millis: u64,
    ) {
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
    fn the_cursor_stays_on_its_row_and_that_row_where_it_shows_while_the_tree_is_the_users() {
        for file in [
            "crates/Cargo.toml",
            "docs/config.md",
            "README.md",
            "gone.rs",
        ] {
            for keys in ["gg", "jjj", "Gkk"] {
                let mut app = app();
                app.set_viewport(8);
                press(&mut app, keys);
                advance(&mut app, 0);
                let place = |app: &App| (relative_cursor_path(app), app.cursor() - app.offset());
                let before = place(&app);

                for (call, millis) in [
                    (started_edit_of(file, NOW_MS + 10_000), 10_000),
                    (ended_edit_of(file, NOW_MS + 11_000), 11_000),
                ] {
                    touch(&mut app, call);
                    app.give_to_user();
                    advance(&mut app, millis);

                    assert_eq!(place(&app), before, "{file} at {millis} after {keys:?}");
                }
                blur(&mut app);
                advance(&mut app, 60_000);

                assert_eq!(place(&app), before, "{file} after {keys:?} and leaving");
            }
        }
    }

    #[test]
    fn a_shared_row_that_splits_leaves_the_cursor_on_the_folder_the_user_chose() {
        for (moves_off_and_back, chosen) in [(false, "crates"), (true, "crates/core")] {
            let mut app = app();
            app.set_viewport(12);
            press(&mut app, "zMggj");
            advance(&mut app, 0);
            touch(&mut app, read_of("crates/core/lib.rs", NOW_MS + 10_000));
            advance(&mut app, 10_000);
            assert_cursor(&app, "crates/core");
            if moves_off_and_back {
                press(&mut app, "jk");
            }

            hear(&mut app, read_of("crates/Cargo.toml", NOW_MS + 20_000));
            advance(&mut app, 20_000);

            assert_cursor(&app, chosen);
        }
    }

    #[test]
    fn a_folder_that_opens_above_the_cursor_moves_the_view_with_it() {
        let mut app = app();
        app.set_viewport(8);
        press(&mut app, "zMG");
        advance(&mut app, 0);
        let (cursor, line) = (app.cursor(), app.cursor() - app.offset());

        touch(&mut app, read_of("docs/config.md", NOW_MS + 10_000));
        app.give_to_user();
        advance(&mut app, 10_000);

        assert_eq!(app.cursor(), cursor + 1);
        assert_eq!(app.cursor() - app.offset(), line);
    }

    #[test]
    fn the_cursor_stays_on_the_row_of_a_file_the_agent_deletes() {
        let mut app = following();
        press(&mut app, "f");
        advance(&mut app, 0);
        assert_cursor(&app, "modified.rs");
        let mut fs = test_fs::fixture_fs();
        fs.dirs
            .get_mut(Path::new(ROOT))
            .unwrap()
            .retain(|entry| entry.name != "modified.rs");

        hear(
            &mut app,
            Activity {
                write_kind: Some(WriteKind::Deleted),
                ..ended_edit_of("modified.rs", NOW_MS + 1_000)
            },
        );
        rescan(&mut app, &fs, 1_100);

        assert_cursor(&app, "modified.rs");
    }

    #[test]
    fn f_goes_to_the_agents_file_once() {
        let mut app = following();
        press(&mut app, "gg");

        press(&mut app, "f");
        advance(&mut app, 1_000);
        assert_cursor(&app, "modified.rs");

        hear(&mut app, read_of("README.md", NOW_MS + 2_000));
        advance(&mut app, 2_000);
        assert_cursor(&app, "modified.rs");
    }

    #[test]
    fn f_shows_the_agents_file_with_two_rows_around_it() {
        let mut app = app();
        app.set_viewport(5);
        touch(&mut app, read_of("image.png", NOW_MS));

        press(&mut app, "f");
        advance(&mut app, 0);

        assert_cursor(&app, "image.png");
        assert_eq!(app.cursor() - app.offset(), 2);
    }

    #[test]
    fn f_leaves_a_folder_the_agent_searched_alone() {
        let mut app = following();
        hear(
            &mut app,
            Activity {
                paths: vec![Path::new(ROOT).join("docs")],
                at: NOW_MS + 1_000,
                ..test_fs::activity("call_search", Kind::Search, Phase::Succeeded)
            },
        );

        press(&mut app, "f");
        advance(&mut app, 1_000);

        assert_cursor(&app, "modified.rs");
    }

    #[test]
    fn f_goes_to_the_row_of_a_deleted_file() {
        let mut app = app_with_tree(test_fs::fixture());
        app.set_viewport(12);
        touch(
            &mut app,
            Activity {
                write_kind: Some(WriteKind::Deleted),
                ..ended_edit_of("gone.rs", NOW_MS)
            },
        );
        advance(&mut app, 0);

        press(&mut app, "f");
        advance(&mut app, 100);

        assert_cursor(&app, "gone.rs");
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

    fn is_docs_open(app: &App) -> bool {
        let docs = app.tree().find(Path::new("docs")).unwrap();
        app.tree().node(docs).is_expanded()
    }

    #[test]
    fn folders_wait_two_seconds_after_the_users_last_input_or_move_over_the_tree() {
        type Act = fn(&mut App);
        let acts: [(&str, Act); 3] = [
            ("a move", |app| {
                mouse(app, MouseEventKind::Moved, (20, 1), 500);
            }),
            ("the wheel", |app| {
                mouse(app, MouseEventKind::ScrollUp, (20, 1), 500);
            }),
            ("a click", |app| click(app, (20, 9), 500)),
        ];
        for (name, act) in acts {
            let mut app = following();
            act(&mut app);
            hear(&mut app, read_of("docs/config.md", NOW_MS + 1_000));

            advance(&mut app, 1_000);
            assert!(!is_docs_open(&app), "{name}");
            let wake = app.next_reveal(test_fs::now() + SECOND);
            assert_eq!(wake, Some(Duration::from_millis(1_500)), "{name}");

            advance(&mut app, 2_500);
            assert!(is_docs_open(&app), "{name}");
            assert_eq!(app.next_reveal(test_fs::now() + 3 * SECOND), None, "{name}");
        }
    }

    #[test]
    fn folders_wait_while_a_button_is_down_or_the_keys_are_listed() {
        let mut app = following();
        hear(&mut app, read_of("docs/config.md", NOW_MS + 10_000));

        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), (0, 1), 0);
        advance(&mut app, 10_000);
        assert!(!is_docs_open(&app));
        assert_eq!(app.next_reveal(test_fs::now() + 10 * SECOND), None);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), (0, 9), 0);

        press(&mut app, "?");
        advance(&mut app, 10_000);
        assert!(!is_docs_open(&app));
        press(&mut app, "<Esc>");
        advance(&mut app, 10_000);
        assert!(is_docs_open(&app));
    }

    #[test]
    fn a_press_whose_release_never_came_ends_at_the_next_plain_move() {
        let mut app = following();
        hear(&mut app, read_of("docs/config.md", NOW_MS + 10_000));
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), (0, 1), 0);

        mouse(&mut app, MouseEventKind::Moved, (0, 1), 1_000);
        advance(&mut app, 10_000);

        assert!(is_docs_open(&app));
    }

    /// An app drawn in `glyphs` whose agent started editing `file` while the user's cursor is on
    /// the first row.
    pub(crate) fn working_below(file: &str, glyphs: GlyphSet) -> App {
        let sections = crate::load_config("").unwrap();
        let mut app = App::new(test_fs::fixture(), glyphs, sections);
        touch(&mut app, started_edit_of(file, NOW_MS));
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

            let name = file.rsplit('/').next().unwrap();
            assert_eq!(
                pointer(&app, 10_000),
                expected.map(|direction| (direction, name.to_owned())),
                "{file} after {keys}"
            );
        }
    }

    #[test]
    fn nothing_is_pointed_at_once_the_agent_is_idle() {
        let mut app = app();
        app.set_viewport(8);
        touch(&mut app, started_edit_of("README.md", NOW_MS));
        assert!(pointer(&app, 0).is_some());

        hear(&mut app, ended_edit_of("README.md", NOW_MS + 1_000));

        assert_eq!(pointer(&app, 5_000), None);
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
    fn the_folders_above_created_files_open_when_their_rows_come() {
        for files in [
            &["new.rs"][..],
            &["src/parser/new.rs"],
            &["src/b.rs", "src/a.rs", "tests/c.rs"],
        ] {
            for [start, end] in [[1_000, 1_050], [1_000, 60_000]] {
                let mut app = following();
                create(&mut app, files, [start, end]);

                rescan(&mut app, &fs_with(files), end + 250);

                for file in files {
                    assert!(app.row_of(&Path::new(ROOT).join(file)).is_some(), "{file}");
                }
            }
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
        assert_eq!(app.row_of(&Path::new(ROOT).join("src/scratch.rs")), None);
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
}
