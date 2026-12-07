//! Showing, hiding and resizing the activity feed, handing it the keys, and revealing a line's
//! file.

use std::num::{NonZeroU16, NonZeroUsize};

use agent_filetree::config::Section;
use agent_filetree::keymap::Action;
use agent_filetree::tree::Fs;
use crossterm::event::KeyEvent;
use serde::Deserialize;

use super::marks::CLEAR_MARKS;
use super::navigate::{CLOSE_NODE, OPEN};
use super::preview::SWITCH_REGION;
use super::view::View;
use super::{App, Flow, QUIT};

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

/// The rows the layout always keeps beside the feed: the header, the footer and one tree row.
const OTHER_ROWS: u16 = 3;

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
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&TOGGLE_FEED, &FEED_TALLER, &FEED_SHORTER, &ENTER_FEED];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Hidden,
    Shown,
    /// Shown and holding the keys.
    Active,
}

/// Whether the feed shows and holds the keys, its rows, title rule included, and its cursor.
#[derive(Debug)]
pub(super) struct FeedState {
    mode: Mode,
    height: NonZeroU16,
    /// Indexes the shown family's feed, oldest first.
    // ponytail: an index drifts one line per front pop once the feed holds 500 lines; key it
    // by call_id if that bites.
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
        a if a == &FEED_TALLER && shown => app.feed.grow(count, tree_rows),
        a if a == &FEED_SHORTER && shown => app.feed.shrink(count),
        a if a == &FEED_TALLER || a == &FEED_SHORTER => return Some(Flow::Continue),
        _ => return None,
    }

    Some(Flow::Redraw)
}

/// Presses `key` through the keymap while the feed holds the keys: `open` reveals the line's
/// file, `quit`, `close_node`, `clear_marks`, `switch_region` and `enter_feed` hand the keys
/// back to the tree, and every other action performs as usual, the Move actions on the feed.
pub(super) fn list_key(app: &mut App, key: &KeyEvent, fs: &impl Fs) -> Flow {
    let Some(fired) = app.sections.keymap.press(&mut app.pending, key) else {
        return Flow::Continue;
    };
    match fired.action {
        a if a == &OPEN => app.open_feed_line(fs),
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
        action => app.perform(action, fired.count, fs),
    }
}

impl App {
    pub fn is_feed_shown(&self) -> bool {
        self.feed.mode != Mode::Hidden
    }

    /// Whether the feed holds the keys.
    pub fn is_feed_active(&self) -> bool {
        self.feed.mode == Mode::Active
    }

    /// The feed's rows, title rule included, as resized at runtime.
    pub fn feed_height(&self) -> NonZeroU16 {
        self.feed.height
    }

    /// The rows the feed takes in a pane `pane_rows` rows tall: none while hidden, else its
    /// height, cut so the header, the branch row in a repo, the footer and one tree row still
    /// fit.
    pub fn feed_rows(&self, pane_rows: u16) -> u16 {
        if !self.is_feed_shown() {
            return 0;
        }

        let other_rows = OTHER_ROWS + u16::from(self.repo().is_some());
        self.feed_height()
            .get()
            .min(pane_rows.saturating_sub(other_rows))
    }

    fn toggle_feed(&mut self) {
        self.feed.mode = match self.feed.mode {
            Mode::Hidden => Mode::Shown,
            Mode::Shown | Mode::Active => Mode::Hidden,
        };
    }

    /// Shows the feed and hands it the keys, its cursor on the newest line.
    pub(super) fn enter_feed(&mut self) {
        self.feed.mode = Mode::Active;
        let len = self.feed_len();
        self.feed.view.move_to(len.saturating_sub(1), len);
    }

    /// Hands the keys back to the tree; returns whether the feed held them.
    pub(super) fn leave_feed(&mut self) -> bool {
        if self.feed.mode != Mode::Active {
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

    /// Reveals the first file of the line under the feed's cursor in the tree; a line with no
    /// path, or one the tree cannot reveal, changes nothing.
    fn open_feed_line(&mut self, fs: &impl Fs) -> Flow {
        let Some(path) = self
            .store
            .shown()
            .and_then(|family| family.feed.get(self.feed.view.cursor()))
            .and_then(|line| line.paths.first().cloned())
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
mod tests {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};

    use std::time::Instant;

    use agent_filetree::git_status::{Branch, GitRead, Head, Repo};
    use agent_filetree::opencode::{Followed, SessionIds, Target};
    use agent_filetree_core::{Activity, Kind, Phase};
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    use ratatui::layout::Rect;
    use ratatui::{Terminal, backend::TestBackend};

    use crate::app::tests::{app, feed as press};
    use crate::app::{App, AppEvent, flow_for_event, flow_for_mouse};
    use crate::test_fs::{self, ROOT};

    fn call(id: &str, paths: &[&str]) -> Activity {
        Activity {
            paths: paths
                .iter()
                .map(|path| Path::new(ROOT).join(path))
                .collect(),
            ..test_fs::activity(id, Kind::Read, Phase::Succeeded)
        }
    }

    fn follow(app: &mut App, followed: Followed) {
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
    fn app_with(calls: Vec<Activity>) -> App {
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

    #[test]
    fn clicking_the_tree_hands_it_the_keys() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(vec![call("1", &["README.md"])]);
        app.set_viewport(5);
        app.set_areas(Rect::new(0, 1, 40, 5), None);
        press(&mut app, "<C-w>j", &fs);
        let click = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 2,
            row: 3,
            modifiers: KeyModifiers::NONE,
        };

        flow_for_mouse(&mut app, click, &fs, Instant::now());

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
        let text = terminal.backend().to_string();
        let first_tree_row = text.lines().nth(1).unwrap();
        assert!(first_tree_row.contains(".git"), "{text}");
    }

    #[test]
    fn in_a_repo_a_feed_taller_than_the_pane_leaves_the_branch_and_a_tree_row() {
        let mut app = app();
        let fs = test_fs::fixture_fs();
        let read = GitRead {
            root: PathBuf::from(ROOT),
            repo: Some(Repo {
                branch: Branch {
                    head: Head::Branch("main".into()),
                    ahead_behind: None,
                    dirty: 0,
                },
                statuses: HashMap::new(),
                line_counts: HashMap::new(),
            }),
        };
        flow_for_event(&mut app, AppEvent::GitRead(read), &fs);
        app.set_viewport(28);
        press(&mut app, "20<C-w>+", &fs);
        let mut terminal = Terminal::new(TestBackend::new(40, 12)).unwrap();

        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app, test_fs::now()))
            .unwrap();

        let text = terminal.backend().to_string();
        let mut rows = text.lines().skip(1);
        assert!(rows.next().unwrap().contains("main"), "{text}");
        assert!(rows.next().unwrap().contains(".git"), "{text}");
    }
}
