//! Showing, hiding and resizing the activity feed, handing it the keys, inspecting a line's
//! call, and revealing its first file or folder in the tree.

use std::num::{NonZeroU16, NonZeroUsize};

use agent_filetree::config::Section;
use agent_filetree::keymap::Action;
use agent_filetree::tree::Fs;
use agent_filetree_core::{Activity, FeedLine};
use crossterm::event::KeyEvent;
use serde::Deserialize;

use super::marks::CLEAR_MARKS;
use super::navigate::{CLOSE_NODE, OPEN};
use super::preview::{self, SWITCH_REGION};
use super::view::{Direction, View};
use super::{App, Flow, QUIT};
use crate::ui::shown_paths;

/// `[feed]`: the activity feed's rows.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Feed {
    pub height: NonZeroU16,
}

impl Default for Feed {
    fn default() -> Self {
        Self {
            height: const { NonZeroU16::new(5).expect("5 is nonzero") },
        }
    }
}

impl Section for Feed {
    const NAME: &'static str = "feed";
}

const TOGGLE_FEED: Action = Action {
    name: "toggle_feed",
    default_keys: &["F"],
    group: "Feed",
    description: "show or hide the feed",
};
const FEED_TALLER: Action = Action {
    name: "feed_taller",
    default_keys: &["<C-w>+"],
    group: "Feed",
    description: "grow the feed",
};
const FEED_SHORTER: Action = Action {
    name: "feed_shorter",
    default_keys: &["<C-w>-"],
    group: "Feed",
    description: "shrink the feed",
};
const ENTER_FEED: Action = Action {
    name: "enter_feed",
    default_keys: &["<C-w>j"],
    group: "Feed",
    description: "enter or leave the feed",
};
const INSPECT: Action = Action {
    name: "inspect",
    default_keys: &["<Space>"],
    group: "Feed",
    description: "in the feed: a call, its diff",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[
    &TOGGLE_FEED,
    &FEED_TALLER,
    &FEED_SHORTER,
    &ENTER_FEED,
    &INSPECT,
];
/// Those of [`ACTIONS`] whose keys work only while the feed holds the keys.
pub const FEED_ONLY: &[&Action] = &[&INSPECT];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Hidden,
    Shown,
    /// Shown and holding the keys.
    Active,
    /// `Active`, with the cursor's call shown in the preview's place.
    Inspecting,
}

/// Whether the feed shows and holds the keys, its rows, title rule included, and its cursor.
#[derive(Debug)]
pub(super) struct FeedState {
    mode: Mode,
    height: NonZeroU16,
    /// Indexes the shown family's feed, oldest first; `App::fold_activity` keeps it on its call.
    view: View,
}

impl FeedState {
    pub(super) fn new(height: NonZeroU16) -> Self {
        Self {
            mode: Mode::Shown,
            height,
            view: View::new(),
        }
    }

    /// Moves the feed's edge up `count` rows, never past leaving a tree of `tree_rows` rows one.
    fn grow(&mut self, count: u16, tree_rows: u16) {
        let tallest = self.height.saturating_add(tree_rows.saturating_sub(1));
        self.height = self.height.saturating_add(count).min(tallest);
    }

    /// Moves the feed's edge down `count` rows, never below one row.
    fn shrink(&mut self, count: u16) {
        self.height =
            NonZeroU16::new(self.height.get().saturating_sub(count)).unwrap_or(NonZeroU16::MIN);
    }
}

/// Performs `action` when it is one of this module's. A resize moves a shown feed's edge by
/// `count` rows; a hidden feed keeps its height.
pub(super) fn perform(app: &mut App, action: &Action, count: Option<NonZeroUsize>) -> Option<Flow> {
    let count = count.map_or(1, NonZeroUsize::get);
    let count = u16::try_from(count).unwrap_or(u16::MAX);
    let tree_rows = u16::try_from(app.view.height().get()).unwrap_or(u16::MAX);
    let shown = app.is_feed_shown();
    match action {
        a if a == &TOGGLE_FEED => app.toggle_feed(),
        a if a == &ENTER_FEED => app.enter_feed(),
        a if a == &INSPECT => return Some(app.toggle_inspect()),
        a if a == &FEED_TALLER && shown => app.feed.grow(count, tree_rows),
        a if a == &FEED_SHORTER && shown => app.feed.shrink(count),
        a if a == &FEED_TALLER || a == &FEED_SHORTER => return Some(Flow::Continue),
        _ => return None,
    }

    Some(Flow::Redraw)
}

/// Presses `key` through the keymap while the feed holds the keys. `open` reveals the feed
/// line's file rather than acting on the tree's cursor. Keys that would quit, close a node,
/// clear marks, switch region or enter the feed hand the keys back to the tree. While inspect
/// is open, `clear_marks` only closes it, and a preview action closes it first, because it
/// hides the preview.
pub(super) fn list_key(app: &mut App, key: &KeyEvent, fs: &impl Fs) -> Flow {
    let Some(fired) = app.sections.keymap.press_in_feed(&mut app.pending, key) else {
        return Flow::Continue;
    };
    let inspecting = app.feed.mode == Mode::Inspecting;
    match fired.action {
        a if a == &OPEN => app.open_feed_line(fs),
        a if inspecting && a == &CLEAR_MARKS => {
            app.close_inspect();
            Flow::Redraw
        }
        a if [
            &QUIT,
            &CLOSE_NODE,
            &CLEAR_MARKS,
            &SWITCH_REGION,
            &ENTER_FEED,
        ]
        .contains(&a) =>
        {
            app.leave_feed();
            Flow::Redraw
        }
        a if inspecting && preview::ACTIONS.contains(&a) => {
            app.close_inspect();
            app.perform(a, fired.count, fs)
        }
        action => app.perform(action, fired.count, fs),
    }
}

impl App {
    pub fn is_feed_shown(&self) -> bool {
        self.feed.mode != Mode::Hidden
    }

    /// Whether the feed holds the keys.
    pub fn is_feed_active(&self) -> bool {
        matches!(self.feed.mode, Mode::Active | Mode::Inspecting)
    }

    /// The line inspect shows, the one under the feed's cursor; `None` while inspect is closed.
    pub fn inspected(&self) -> Option<&FeedLine> {
        self.feed_line()
            .filter(|_| self.feed.mode == Mode::Inspecting)
    }

    /// The line under the feed's cursor; `None` when the shown family has none.
    fn feed_line(&self) -> Option<&FeedLine> {
        self.store.shown()?.feed.get(self.feed_cursor())
    }

    /// The feed's rows, title rule included, as resized at runtime.
    pub fn feed_height(&self) -> NonZeroU16 {
        self.feed.height
    }

    /// The rows the feed takes of the `rows` it shares with the tree: none while hidden, else
    /// its height, cut so the tree keeps one row.
    pub fn feed_rows(&self, rows: u16) -> u16 {
        if !self.is_feed_shown() {
            return 0;
        }

        self.feed_height().get().min(rows.saturating_sub(1))
    }

    fn toggle_feed(&mut self) {
        self.feed.mode = match self.feed.mode {
            Mode::Hidden => Mode::Shown,
            Mode::Shown | Mode::Active | Mode::Inspecting => Mode::Hidden,
        };
    }

    /// Opens inspect on the feed cursor's line, or closes it, the feed keeping the keys; an
    /// empty feed has nothing to inspect.
    fn toggle_inspect(&mut self) -> Flow {
        if self.feed_line().is_none() {
            return Flow::Continue;
        }

        self.feed.mode = match self.feed.mode {
            Mode::Inspecting => Mode::Active,
            Mode::Hidden | Mode::Shown | Mode::Active => Mode::Inspecting,
        };

        Flow::Redraw
    }

    /// Closes inspect if it is open, the feed keeping the keys.
    pub(super) fn close_inspect(&mut self) {
        if self.feed.mode == Mode::Inspecting {
            self.feed.mode = Mode::Active;
        }
    }

    /// Folds `batch` into the store. Lines that drop off the front of a full feed leave its
    /// cursor on the same call, or on the oldest line left once that call's own line drops.
    pub(super) fn fold_activity(&mut self, batch: &[Activity]) {
        let call_id = self.feed_line().map(|line| line.call_id.clone());
        for activity in batch {
            self.store.apply(activity);
        }

        let (Some(call_id), Some(family)) = (call_id, self.store.shown()) else {
            return;
        };
        let cursor = self.feed_cursor();
        let index = family.feed.iter().position(|line| line.call_id == call_id);
        // A line further back is a new one: the call's own dropped before a later record of it.
        let new_cursor = index.filter(|&index| index <= cursor).unwrap_or(0);
        self.feed
            .view
            .page(Direction::Up, cursor - new_cursor, family.feed.len());
    }

    /// Shows the feed and hands it the keys, its cursor on the newest line.
    pub(super) fn enter_feed(&mut self) {
        self.feed.mode = Mode::Active;
        let len = self.feed_len();
        self.feed.view.move_to(len.saturating_sub(1), len);
    }

    /// Closes inspect and hands the keys back to the tree; returns whether the feed held them.
    pub(super) fn leave_feed(&mut self) -> bool {
        if !self.is_feed_active() {
            return false;
        }
        self.feed.mode = Mode::Shown;
        true
    }

    /// The feed's view and line count, for the Move keys.
    pub(super) fn feed_view(&mut self) -> (&mut View, usize) {
        let len = self.feed_len();
        (&mut self.feed.view, len)
    }

    /// The feed cursor's index into the shown family's feed, oldest first.
    pub fn feed_cursor(&self) -> usize {
        self.feed.view.cursor()
    }

    pub fn feed_offset(&self) -> usize {
        self.feed.view.offset()
    }

    /// Records how many lines the feed shows, scrolling so its cursor stays on screen.
    pub fn set_feed_viewport(&mut self, rows: usize) {
        let len = self.feed_len();
        self.feed.view.set_height(rows, len);
    }

    pub(super) fn feed_len(&self) -> usize {
        self.store.shown().map_or(0, |family| family.feed.len())
    }

    /// Reveals in the tree the first path the line under the feed's cursor names other than the
    /// root and its ancestors; a line with no such path, or one the tree cannot reveal, changes
    /// nothing.
    fn open_feed_line(&mut self, fs: &impl Fs) -> Flow {
        let Some(path) = self
            .feed_line()
            .and_then(|line| shown_paths(line, self.root()).next().cloned())
        else {
            return Flow::Continue;
        };

        match self.tree.reveal(&path, fs) {
            Ok(Some(_)) => {}
            Ok(None) => return Flow::Continue,
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "listing a folder failed");
                return Flow::Continue;
            }
        }
        self.refresh_rows(self.tree.find(&path));

        Flow::Redraw
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::path::{Path, PathBuf};

    use std::sync::Arc;
    use std::time::Instant;

    use agent_filetree::follow::{Followed, SessionIds, Target};
    use agent_filetree::preview::{self, Content, PreviewDone, PreviewKind};
    use agent_filetree_core::{Activity, FEED_LINES, Kind, Outcome, Phase};
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    use ratatui::layout::Rect;
    use ratatui::text::Line;
    use ratatui::{Terminal, backend::TestBackend};

    use crate::app::tests::{app, feed as press};
    use crate::app::{App, AppEvent, flow_for_event, flow_for_mouse};
    use crate::test_fs::{self, ROOT};

    pub(in crate::app) fn call(id: &str, paths: &[&str]) -> Activity {
        Activity {
            paths: paths
                .iter()
                .map(|path| Path::new(ROOT).join(path))
                .collect(),
            ..test_fs::activity(id, Kind::Read, Phase::Succeeded)
        }
    }

    pub(in crate::app) fn follow(app: &mut App, followed: Followed) {
        flow_for_event(app, AppEvent::Followed(followed), &test_fs::fixture_fs());
    }

    fn show(app: &mut App, session: &str) {
        let target = Target {
            directory: PathBuf::from(ROOT),
            session: Some(SessionIds {
                id: session.into(),
                root: session.into(),
            }),
        };
        follow(app, Followed::Target(target));
    }

    /// An app showing `ses_a`, whose feed holds `calls`.
    pub(in crate::app) fn app_with(calls: Vec<Activity>) -> App {
        let mut app = app();
        show(&mut app, "ses_a");
        follow(&mut app, Followed::Activity(calls));
        app
    }

    fn cursor_path(app: &App) -> PathBuf {
        let path = app.tree().path(app.rows()[app.cursor()].id);
        path.strip_prefix(ROOT).unwrap().to_path_buf()
    }

    #[test]
    fn enter_on_a_feed_line_reveals_its_file() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(vec![call("1", &["crates/core/lib.rs"])]);

        press(&mut app, "<C-w>j<CR>", &fs);

        assert_eq!(cursor_path(&app), Path::new("crates/core/lib.rs"));
        let core = app
            .tree()
            .find(&Path::new(ROOT).join("crates/core"))
            .unwrap();
        assert!(app.tree().node(core).is_expanded());
        assert!(app.is_feed_active());
    }

    #[test]
    fn enter_on_a_search_of_the_root_reveals_its_first_found_file() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(vec![Activity {
            paths: vec![
                PathBuf::from(ROOT),
                Path::new(ROOT).join("crates/core/lib.rs"),
            ],
            ..test_fs::activity("1", Kind::Search, Phase::Succeeded)
        }]);

        press(&mut app, "<C-w>j<CR>", &fs);

        assert_eq!(cursor_path(&app), Path::new("crates/core/lib.rs"));
    }

    #[test]
    fn enter_on_a_scoped_search_reveals_its_folder() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(vec![Activity {
            paths: vec![
                Path::new(ROOT).join("crates/core"),
                Path::new(ROOT).join("crates/core/lib.rs"),
            ],
            ..test_fs::activity("1", Kind::Search, Phase::Succeeded)
        }]);

        press(&mut app, "<C-w>j<CR>", &fs);

        assert_eq!(cursor_path(&app), Path::new("crates/core"));
    }

    #[test]
    fn enter_on_a_line_without_a_path_changes_nothing() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(vec![call("1", &[])]);

        press(&mut app, "<C-w>j<CR>", &fs);

        assert_eq!(app.cursor(), 0);
        assert_eq!(app.rows().len(), app.tree().visible_rows().len());
        assert!(app.is_feed_active());
    }

    #[test]
    fn the_close_switch_quit_and_enter_keys_hand_the_keys_back_to_the_tree() {
        let fs = test_fs::fixture_fs();
        for key in ["<Esc>", "<Tab>", "h", "q", "<C-w>j"] {
            let mut app = app_with(vec![call("1", &["README.md"])]);
            press(&mut app, "<C-w>j", &fs);

            press(&mut app, key, &fs);

            assert!(!app.is_feed_active(), "{key}");
            press(&mut app, "j", &fs);
            assert_eq!(app.cursor(), 1, "{key}");
        }
    }

    /// A click on the third row of a tree whose area starts at row 1.
    fn tree_click() -> MouseEvent {
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 2,
            row: 3,
            modifiers: KeyModifiers::NONE,
        }
    }

    #[test]
    fn clicking_the_tree_hands_it_the_keys() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(vec![call("1", &["README.md"])]);
        app.set_viewport(5);
        app.set_areas(Rect::new(0, 1, 40, 5), None);
        press(&mut app, "<C-w>j", &fs);

        flow_for_mouse(&mut app, tree_click(), &fs, Instant::now());

        assert!(!app.is_feed_active());
        press(&mut app, "j", &fs);
        assert_eq!(app.cursor(), 3);
    }

    #[test]
    fn the_move_keys_move_the_feed_cursor() {
        let fs = test_fs::fixture_fs();
        let calls = (1..=4).map(|n| call(&n.to_string(), &["README.md"]));
        let mut app = app_with(calls.collect());
        app.set_feed_viewport(2);

        press(&mut app, "<C-w>j", &fs);
        assert_eq!(app.feed_cursor(), 3);
        press(&mut app, "2k", &fs);
        assert_eq!(app.feed_cursor(), 1);
        press(&mut app, "gg", &fs);
        assert_eq!(app.feed_cursor(), 0);

        assert_eq!(app.cursor(), 0);
    }

    #[test]
    fn a_content_search_takes_the_keys_from_the_feed() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(vec![call("1", &["README.md"]), call("2", &["README.md"])]);
        press(&mut app, "<C-w>jk", &fs);

        press(&mut app, "g/fn main<CR>", &fs);

        assert!(!app.is_feed_active());
        assert!(app.grep().is_list_open());
    }

    #[test]
    fn hiding_the_feed_hands_the_keys_back() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(vec![call("1", &["README.md"])]);
        press(&mut app, "<C-w>j", &fs);

        press(&mut app, "F", &fs);

        assert!(!app.is_feed_active());
        press(&mut app, "<C-w>j", &fs);
        assert!(app.is_feed_shown() && app.is_feed_active());
    }

    #[test]
    fn a_new_family_hands_the_keys_back_to_the_tree() {
        let fs = test_fs::fixture_fs();
        let calls = (1..=3).map(|n| call(&n.to_string(), &["README.md"]));
        let mut app = app_with(calls.collect());
        press(&mut app, "<C-w>jk", &fs);

        show(&mut app, "ses_b");

        assert!(!app.is_feed_active());
        press(&mut app, "j", &fs);
        assert_eq!(app.cursor(), 1);
    }

    #[test]
    fn a_target_in_the_same_family_keeps_the_keys_with_the_feed() {
        let fs = test_fs::fixture_fs();
        let calls = (1..=3).map(|n| call(&n.to_string(), &["README.md"]));
        let mut app = app_with(calls.collect());
        press(&mut app, "<C-w>jk", &fs);

        let child = Target {
            directory: PathBuf::from(ROOT),
            session: Some(SessionIds {
                id: "ses_child".into(),
                root: "ses_a".into(),
            }),
        };
        follow(&mut app, Followed::Target(child));

        assert!(app.is_feed_active());
        assert_eq!(app.feed_cursor(), 1);
    }

    /// The inspected call's id.
    fn inspected(app: &App) -> Option<&str> {
        app.inspected().map(|line| line.call_id.as_str())
    }

    #[test]
    fn inspect_follows_the_cursor_until_its_key_or_esc_closes_it() {
        let fs = test_fs::fixture_fs();
        for close in ["<Space>", "<Esc>"] {
            let calls = (1..=3).map(|n| call(&n.to_string(), &["README.md"]));
            let mut app = app_with(calls.collect());

            press(&mut app, "<C-w>j", &fs);
            assert_eq!(inspected(&app), None);
            press(&mut app, "<Space>", &fs);
            assert_eq!(inspected(&app), Some("3"));
            press(&mut app, "k", &fs);
            assert_eq!(inspected(&app), Some("2"));

            press(&mut app, close, &fs);
            assert_eq!(inspected(&app), None, "{close}");
            assert!(app.is_feed_active(), "{close}");
            assert_eq!(app.feed_cursor(), 1, "{close}");
        }
    }

    #[test]
    fn hiding_or_leaving_the_feed_and_a_new_family_close_inspect() {
        let fs = test_fs::fixture_fs();
        for trigger in ["F", "<C-w>j", "<Tab>", "h", "q", "a click", "a new family"] {
            let mut app = app_with(vec![call("1", &["README.md"])]);
            app.set_viewport(5);
            app.set_areas(Rect::new(0, 1, 40, 5), None);
            press(&mut app, "<C-w>j<Space>", &fs);
            assert_eq!(inspected(&app), Some("1"), "{trigger}");

            match trigger {
                "a click" => {
                    flow_for_mouse(&mut app, tree_click(), &fs, Instant::now());
                }
                "a new family" => show(&mut app, "ses_b"),
                _ => {
                    press(&mut app, trigger, &fs);
                }
            }

            assert_eq!(inspected(&app), None, "{trigger}");
            assert!(!app.is_feed_active(), "{trigger}");
        }
    }

    #[test]
    fn switching_session_inside_a_family_closes_inspect_alone() {
        let fs = test_fs::fixture_fs();
        let child = SessionIds {
            id: "ses_child".into(),
            root: "ses_a".into(),
        };
        for session in [Some(child), None] {
            let calls = (1..=3).map(|n| call(&n.to_string(), &["README.md"]));
            let mut app = app_with(calls.collect());
            press(&mut app, "<C-w>jk<Space>", &fs);

            show(&mut app, "ses_a");
            assert_eq!(inspected(&app), Some("2"));

            let target = Target {
                directory: PathBuf::from(ROOT),
                session,
            };
            follow(&mut app, Followed::Target(target));
            assert_eq!(inspected(&app), None);
            assert!(app.is_feed_active());
            assert_eq!(app.feed_cursor(), 1);
        }
    }

    #[test]
    fn closing_inspect_leaves_the_preview_as_it_was() {
        let fs = test_fs::fixture_fs();
        let shown = |app: &App| {
            (
                app.is_preview_visible(),
                app.preview_kind(),
                app.preview_path().map(Path::to_path_buf),
                app.preview_cursor(),
                app.preview_offset(),
            )
        };
        for (setup, visible, cursor) in [("", false, 0), ("P", true, 30), ("d", true, 30)] {
            let mut app = app_with(vec![call("1", &["README.md"])]);
            press(&mut app, &format!("5j{setup}"), &fs);
            if let Some(job) = app.take_preview_request() {
                let lines = (0..50).map(|n| Line::from(n.to_string())).collect();
                app.apply_preview(PreviewDone {
                    path: job.path,
                    kind: job.kind,
                    outcome: preview::Outcome::Loaded(Arc::new(Content::Text {
                        lines,
                        truncated: None,
                    })),
                });
                app.set_preview_viewport(10);
                press(&mut app, "<Tab>30j<Tab>", &fs);
            }
            let before = shown(&app);
            assert_eq!((before.0, before.3), (visible, cursor), "{setup}");

            press(&mut app, "<C-w>j<Space>", &fs);
            assert_eq!(inspected(&app), Some("1"), "{setup}");
            app.take_preview_request();
            press(&mut app, "<Esc>", &fs);
            app.take_preview_request();

            assert_eq!(shown(&app), before, "{setup}");
        }
    }

    #[test]
    fn a_preview_key_closes_inspect_to_act_on_the_preview() {
        let fs = test_fs::fixture_fs();
        for (key, kind) in [("P", PreviewKind::File), ("d", PreviewKind::Diff)] {
            let mut app = app_with(vec![call("1", &["README.md"])]);
            press(&mut app, "<C-w>j<Space>", &fs);
            assert_eq!(inspected(&app), Some("1"), "{key}");

            press(&mut app, key, &fs);

            assert_eq!(inspected(&app), None, "{key}");
            assert!(app.is_feed_active(), "{key}");
            assert!(app.is_preview_visible(), "{key}");
            assert_eq!(app.preview_kind(), kind, "{key}");
        }
    }

    #[test]
    fn revealing_a_lines_file_keeps_inspect_open() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(vec![call("1", &["crates/core/lib.rs"])]);

        press(&mut app, "<C-w>j<Space>l", &fs);

        assert_eq!(cursor_path(&app), Path::new("crates/core/lib.rs"));
        assert_eq!(inspected(&app), Some("1"));
    }

    #[test]
    fn space_in_the_feed_opens_nothing_in_quick_look() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(vec![call("1", &["README.md"])]);

        press(&mut app, "<C-w>j<Space>", &fs);
        assert!(app.launch.is_none());

        press(&mut app, "<Esc><Esc>5j<Space>", &fs);
        assert!(app.launch.is_some());
        assert_eq!(inspected(&app), None);
    }

    #[test]
    fn an_inspected_running_call_updates_when_its_end_arrives() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(vec![test_fs::activity("1", Kind::Shell, Phase::Started)]);
        press(&mut app, "<C-w>j<Space>", &fs);
        assert_eq!(app.inspected().unwrap().outcome, Outcome::InProgress);

        let end = test_fs::activity("1", Kind::Shell, Phase::Succeeded);
        follow(&mut app, Followed::Activity(vec![end]));

        assert_eq!(app.inspected().unwrap().outcome, Outcome::Succeeded);
    }

    /// An app showing a feed as long as it gets, its calls named by their first index, after
    /// `keys` in the feed.
    fn app_with_full_feed(keys: &str) -> App {
        let calls = (0..FEED_LINES).map(|n| call(&n.to_string(), &["README.md"]));
        let mut app = app_with(calls.collect());
        app.set_feed_viewport(10);
        press(&mut app, &format!("<C-w>j{keys}"), &test_fs::fixture_fs());
        app
    }

    #[test]
    fn the_cursor_keeps_its_call_and_its_screen_row_as_older_lines_drop() {
        let mut app = app_with_full_feed("5gg2j");
        assert_eq!((app.feed_cursor(), app.feed_offset()), (6, 4));

        let newer = vec![call("new 1", &[]), call("new 2", &[])];
        follow(&mut app, Followed::Activity(newer));

        assert_eq!(app.feed_line().unwrap().call_id, "6");
        assert_eq!((app.feed_cursor(), app.feed_offset()), (4, 2));
    }

    #[test]
    fn a_cursor_whose_own_line_drops_moves_to_the_oldest_line_left() {
        let mut app = app_with_full_feed("2gg");

        let newer = (0..3).map(|n| call(&format!("new {n}"), &[])).collect();
        follow(&mut app, Followed::Activity(newer));

        assert_eq!(app.feed_line().unwrap().call_id, "3");
        assert_eq!(app.feed_cursor(), 0);
    }

    #[test]
    fn a_cursor_whose_dropped_call_returns_at_the_back_moves_to_the_oldest_line_left() {
        let mut app = app_with_full_feed("4gg");

        let newer = (0..5).map(|n| call(&format!("new {n}"), &[]));
        let batch = newer.chain([call("3", &[])]).collect();
        follow(&mut app, Followed::Activity(batch));

        assert_eq!(app.feed_line().unwrap().call_id, "6");
        assert_eq!(app.feed_cursor(), 0);
    }

    #[test]
    fn re_entering_the_feed_lands_on_the_newest_line() {
        let fs = test_fs::fixture_fs();
        let calls = (1..=3).map(|n| call(&n.to_string(), &["README.md"]));
        let mut app = app_with(calls.collect());
        press(&mut app, "<C-w>jk<Esc>", &fs);

        press(&mut app, "<C-w>j", &fs);

        assert_eq!(app.feed_cursor(), 2);
    }

    #[test]
    fn toggling_hides_and_shows_the_feed() {
        let mut app = app();
        let fs = test_fs::fixture_fs();

        press(&mut app, "F", &fs);
        assert!(!app.is_feed_shown());

        press(&mut app, "F", &fs);
        assert!(app.is_feed_shown());
    }

    #[test]
    fn the_feed_grows_and_shrinks_within_bounds() {
        let mut app = app();
        let fs = test_fs::fixture_fs();
        app.set_viewport(5);

        press(&mut app, "9<C-w>-", &fs);
        assert_eq!(app.feed_height().get(), 1);
        press(&mut app, "<C-w>-", &fs);
        assert_eq!(app.feed_height().get(), 1);

        press(&mut app, "2<C-w>+", &fs);
        assert_eq!(app.feed_height().get(), 3);
        press(&mut app, "20<C-w>+", &fs);
        assert_eq!(app.feed_height().get(), 7);
    }

    #[test]
    fn a_hidden_feed_keeps_its_height() {
        let mut app = app();
        let fs = test_fs::fixture_fs();
        app.set_viewport(28);

        press(&mut app, "F30<C-w>+3<C-w>-", &fs);

        assert_eq!(app.feed_height().get(), 5);
    }

    #[test]
    fn a_feed_taller_than_the_pane_leaves_the_tree_a_row() {
        let mut app = app();
        let fs = test_fs::fixture_fs();
        app.set_viewport(28);
        press(&mut app, "20<C-w>+", &fs);
        let mut terminal = Terminal::new(TestBackend::new(40, 12)).unwrap();

        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app, test_fs::now()))
            .unwrap();

        assert_eq!(app.feed_height().get(), 25);
        assert_eq!(app.feed_rows(10), 9);
        let text = terminal.backend().to_string();
        let first_tree_row = text.lines().nth(1).unwrap();
        assert!(first_tree_row.contains(".git"), "{text}");
    }
}
