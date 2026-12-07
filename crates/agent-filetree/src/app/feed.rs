//! Showing, hiding, resizing and focusing the activity feed, and revealing a line's file.

use std::num::{NonZeroU16, NonZeroUsize};

use agent_filetree::keymap::Action;
use agent_filetree::tree::Fs;
use crossterm::event::KeyEvent;

use super::marks::CLEAR_MARKS;
use super::navigate::{CLOSE_NODE, OPEN};
use super::preview::SWITCH_REGION;
use super::view::View;
use super::{App, Flow, QUIT};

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
const FOCUS_FEED: Action = Action {
    name: "focus_feed",
    default_keys: &["<C-w>j"],
    group: "Feed",
    description: "focus or leave the feed",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&TOGGLE_FEED, &FEED_TALLER, &FEED_SHORTER, &FOCUS_FEED];

/// Whether the feed shows, its rows, title rule included, and whether it holds the keys.
#[derive(Debug)]
pub(super) struct FeedState {
    pub shown: bool,
    pub height: NonZeroU16,
    pub focused: bool,
    /// Indexes the shown family's feed, oldest first.
    // ponytail: an index drifts one line per front pop once the feed holds 500 lines; key it
    // by call_id if that bites.
    pub view: View,
}

impl FeedState {
    pub(super) fn new(height: NonZeroU16) -> Self {
        Self {
            shown: true,
            height,
            focused: false,
            view: View::new(),
        }
    }

    /// Hands the keys back and forgets the cursor, for a feed that now shows other lines.
    pub(super) fn reset(&mut self) {
        self.focused = false;
        self.view = View::new();
    }
}

/// Performs `action` when it is one of this module's: a resize moves the feed's edge by
/// `count` rows, never below one row nor past leaving the tree one.
pub(super) fn perform(app: &mut App, action: &Action, count: Option<NonZeroUsize>) -> Option<Flow> {
    let count = count.map_or(1, NonZeroUsize::get);
    let count = u16::try_from(count).unwrap_or(u16::MAX);
    let height = app.feed.height.get();
    match action {
        a if a == &TOGGLE_FEED => {
            app.feed.shown = !app.feed.shown;
            app.feed.focused = false;
        }
        a if a == &FOCUS_FEED => {
            app.feed.shown = true;
            app.feed.focused = true;
            let len = app.feed_len();
            app.feed.view.move_to(len.saturating_sub(1), len);
        }
        a if a == &FEED_TALLER => {
            let tree = u16::try_from(app.view.height().get()).unwrap_or(u16::MAX);
            let most = height.saturating_add(tree - 1);
            app.feed.height = NonZeroU16::new(height.saturating_add(count).min(most))
                .expect("the feed grows from at least one row");
        }
        a if a == &FEED_SHORTER => {
            app.feed.height =
                NonZeroU16::new(height.saturating_sub(count)).unwrap_or(NonZeroU16::MIN);
        }
        _ => return None,
    }

    Some(Flow::Redraw)
}

/// Presses `key` through the keymap while the feed holds the keys: `open` reveals the line's
/// file, `quit`, `close_node`, `clear_marks`, `switch_region` and `focus_feed` hand the keys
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
            &FOCUS_FEED,
        ]
        .contains(&a) =>
        {
            app.feed.focused = false;
            Flow::Redraw
        }
        action => app.perform(action, fired.count, fs),
    }
}

impl App {
    pub fn is_feed_focused(&self) -> bool {
        self.feed.focused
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
    use std::path::{Path, PathBuf};

    use agent_filetree::opencode::{Followed, SessionIds, Target};
    use agent_filetree_core::{Activity, Agent, Kind, Phase};

    use crate::app::tests::{app, feed};
    use crate::app::{App, AppEvent, flow_for_event};
    use crate::test_fs::{self, ROOT};

    fn call(id: &str, paths: &[&str]) -> Activity {
        Activity {
            agent: Agent::Opencode,
            session_id: "ses_a".into(),
            root_session_id: "ses_a".into(),
            parent_session_id: None,
            agent_id: None,
            agent_type: None,
            call_id: id.into(),
            tool: "read".into(),
            kind: Kind::Read,
            write_kind: None,
            git_action: None,
            commit: None,
            paths: paths
                .iter()
                .map(|path| Path::new(ROOT).join(path))
                .collect(),
            location: PathBuf::from(ROOT),
            commands: Vec::new(),
            phase: Phase::Succeeded,
            reason: None,
            error: None,
            truncated: None,
            at: 1,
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

        feed(&mut app, "<C-w>j<CR>", &fs);

        assert_eq!(cursor_path(&app), Path::new("crates/core/lib.rs"));
        let core = app
            .tree()
            .find(&Path::new(ROOT).join("crates/core"))
            .unwrap();
        assert!(app.tree().node(core).is_expanded());
        assert!(app.is_feed_focused());
    }

    #[test]
    fn enter_on_a_line_without_a_path_changes_nothing() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(vec![call("1", &[])]);

        feed(&mut app, "<C-w>j<CR>", &fs);

        assert_eq!(app.cursor(), 0);
        assert_eq!(app.rows().len(), app.tree().visible_rows().len());
        assert!(app.is_feed_focused());
    }

    #[test]
    fn escape_tab_and_h_hand_the_keys_back_to_the_tree() {
        let fs = test_fs::fixture_fs();
        for key in ["<Esc>", "<Tab>", "h", "q", "<C-w>j"] {
            let mut app = app_with(vec![call("1", &["README.md"])]);
            feed(&mut app, "<C-w>j", &fs);

            feed(&mut app, key, &fs);

            assert!(!app.is_feed_focused(), "{key}");
            feed(&mut app, "j", &fs);
            assert_eq!(app.cursor(), 1, "{key}");
        }
    }

    #[test]
    fn the_move_keys_move_the_feed_cursor() {
        let fs = test_fs::fixture_fs();
        let calls = (1..=4).map(|n| call(&n.to_string(), &["README.md"]));
        let mut app = app_with(calls.collect());
        app.set_feed_viewport(2);

        feed(&mut app, "<C-w>j", &fs);
        assert_eq!(app.feed_cursor(), 3);
        feed(&mut app, "2k", &fs);
        assert_eq!(app.feed_cursor(), 1);
        feed(&mut app, "gg", &fs);
        assert_eq!(app.feed_cursor(), 0);

        assert_eq!(app.cursor(), 0);
    }

    #[test]
    fn a_content_search_takes_the_keys_from_the_feed() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(vec![call("1", &["README.md"]), call("2", &["README.md"])]);
        feed(&mut app, "<C-w>jk", &fs);

        feed(&mut app, "g/fn main<CR>", &fs);

        assert!(!app.is_feed_focused());
        assert!(app.grep().is_list_open());
        assert_eq!(app.feed_cursor(), 0);
    }

    #[test]
    fn hiding_the_feed_hands_the_keys_back() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(vec![call("1", &["README.md"])]);
        feed(&mut app, "<C-w>j", &fs);

        feed(&mut app, "F", &fs);

        assert!(!app.is_feed_focused());
        feed(&mut app, "<C-w>j", &fs);
        assert!(app.is_feed_shown() && app.is_feed_focused());
    }

    #[test]
    fn a_new_family_resets_the_feed_cursor() {
        let fs = test_fs::fixture_fs();
        let calls = (1..=3).map(|n| call(&n.to_string(), &["README.md"]));
        let mut app = app_with(calls.collect());
        feed(&mut app, "<C-w>jk", &fs);

        show(&mut app, "ses_b");

        assert!(!app.is_feed_focused());
        assert_eq!(app.feed_cursor(), 0);
    }

    #[test]
    fn toggling_hides_and_shows_the_feed() {
        let mut app = app();
        let fs = test_fs::fixture_fs();

        feed(&mut app, "F", &fs);
        assert!(!app.is_feed_shown());

        feed(&mut app, "F", &fs);
        assert!(app.is_feed_shown());
    }

    #[test]
    fn the_feed_grows_and_shrinks_within_bounds() {
        let mut app = app();
        let fs = test_fs::fixture_fs();
        app.set_viewport(5);

        feed(&mut app, "9<C-w>-", &fs);
        assert_eq!(app.feed_height().get(), 1);
        feed(&mut app, "<C-w>-", &fs);
        assert_eq!(app.feed_height().get(), 1);

        feed(&mut app, "2<C-w>+", &fs);
        assert_eq!(app.feed_height().get(), 3);
        feed(&mut app, "20<C-w>+", &fs);
        assert_eq!(app.feed_height().get(), 7);
    }
}
