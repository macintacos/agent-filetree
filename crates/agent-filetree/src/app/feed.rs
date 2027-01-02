//! Showing, hiding and resizing the activity feed, handing it the keys, hiding its outside edits,
//! opening a line's page, revealing its first file or folder in the tree, and what the pointer
//! does to it.

use std::mem;
use std::num::{NonZeroU16, NonZeroUsize};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use agent_filetree::config::Section;
use agent_filetree::keymap::{Action, Fired};
use agent_filetree::tree::Fs;
use agent_filetree_core::{Activity, FeedLine, WriteKind};
use ratatui::layout::{Position, Rect};
use serde::Deserialize;

use super::marks::CLEAR_MARKS;
use super::mouse::{DOUBLE_CLICK, Target, WHEEL_ROWS};
use super::navigate::{CLOSE_NODE, OPEN, OPEN_PAGE};
use super::preview::{self, SWITCH_REGION};
use super::view::{Direction, View};
use super::{App, Cause, Flow, Notice, QUIT};
use crate::ui::shown_paths;

/// `[feed]`: whether the activity feed starts open, and how tall it gets.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Feed {
    pub shown: bool,
    /// The most rows an open feed takes until it is resized, its rule and blank row included.
    pub height: NonZeroU16,
}

impl Default for Feed {
    fn default() -> Self {
        Self {
            shown: false,
            height: const { NonZeroU16::new(12).expect("12 is nonzero") },
        }
    }
}

impl Section for Feed {
    const NAME: &'static str = "feed";
}

pub const TOGGLE_FEED: Action = Action {
    name: "toggle_feed",
    default_keys: &["A"],
    description: "show or hide the activity",
};
pub(super) const FEED_TALLER: Action = Action {
    name: "feed_taller",
    default_keys: &["<C-w>+"],
    description: "grow the feed",
};
pub(super) const FEED_SHORTER: Action = Action {
    name: "feed_shorter",
    default_keys: &["<C-w>-"],
    description: "shrink the feed",
};
const ENTER_FEED: Action = Action {
    name: "enter_feed",
    default_keys: &["<C-w>j"],
    description: "enter or leave the feed",
};
pub(super) const INSPECT: Action = Action {
    name: "inspect",
    default_keys: &["<Space>"],
    description: "in the feed: the call's page",
};
const HIDE_OUTSIDE: Action = Action {
    name: "hide_outside",
    default_keys: &["O"],
    description: "in the feed: hide outside edits",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[
    &TOGGLE_FEED,
    &FEED_TALLER,
    &FEED_SHORTER,
    &ENTER_FEED,
    &INSPECT,
    &HIDE_OUTSIDE,
];
/// Those of [`ACTIONS`] whose keys work only while the feed holds the keys.
pub const FEED_ONLY: &[&Action] = &[&INSPECT, &HIDE_OUTSIDE];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Hidden,
    /// Shown, its newest line on screen.
    Shown,
    /// Shown, the wheel having scrolled it back from its newest line.
    Scrolled,
    /// Shown and holding the keys.
    Active,
    /// `Active`, with the page of the cursor's call open.
    Inspecting,
}

/// How many rows an open feed takes, its rule and blank row included.
#[derive(Debug, Clone, Copy)]
enum Height {
    /// A third of the rows it shares with the tree, and never over this many.
    AtMost(NonZeroU16),
    /// What the user resized it to.
    Chosen(u16),
}

impl Height {
    /// The rows it takes of the `rows` it shares with the tree, which keeps one.
    fn of(self, rows: u16) -> u16 {
        match self {
            Self::AtMost(most) => most.get().min(rows.div_ceil(3)),
            Self::Chosen(height) => height,
        }
        .min(rows.saturating_sub(1))
    }
}

/// Whether the feed shows and holds the keys, its height, its cursor, and whether outside edits
/// are hidden.
#[derive(Debug)]
pub(super) struct FeedState {
    mode: Mode,
    height: Height,
    /// Where the last frame drew it, which a resize starts from.
    drawn: Rect,
    /// Where the last frame drew its lines.
    lines_drawn: Rect,
    /// Indexes `App::feed_lines`; `App::keep_feed_cursor` keeps it on its call.
    view: View,
    outside_hidden: bool,
    /// Whether the pointer holds its rule, to drag it.
    is_rule_held: bool,
    /// The last clicked line's call and when, which a second click within `DOUBLE_CLICK` pairs
    /// with.
    last_click: Option<(String, SystemTime)>,
    /// When the newest call the open feed has shown last changed, in epoch milliseconds.
    shown_until: u64,
}

impl FeedState {
    pub(super) fn new(config: &Feed) -> Self {
        Self {
            mode: if config.shown {
                Mode::Shown
            } else {
                Mode::Hidden
            },
            height: Height::AtMost(config.height),
            drawn: Rect::new(0, 0, 0, config.height.get()),
            lines_drawn: Rect::ZERO,
            view: View::new(),
            outside_hidden: false,
            is_rule_held: false,
            last_click: None,
            shown_until: 0,
        }
    }

    pub(super) fn is_outside_hidden(&self) -> bool {
        self.outside_hidden
    }

    /// Moves the feed's edge so it takes `rows`: at least one, and never past leaving what is above
    /// it, which has `rows_above`, one.
    fn resize(&mut self, rows: u16, rows_above: u16) {
        let tallest = self
            .drawn
            .height
            .saturating_add(rows_above.saturating_sub(1));
        let rows = rows.min(tallest).max(1);

        self.drawn.y = self.drawn.bottom().saturating_sub(rows);
        self.drawn.height = rows;
        self.height = Height::Chosen(rows);
    }

    /// The rows the user resized it to, if they did.
    #[cfg(test)]
    pub(super) fn chosen_height(&self) -> Option<u16> {
        match self.height {
            Height::AtMost(_) => None,
            Height::Chosen(rows) => Some(rows),
        }
    }
}

/// The call the feed's cursor is on, found again once the feed's lines change.
#[derive(Debug)]
struct CursorCall {
    /// Its line's index in the family's whole feed, hidden lines included.
    index: usize,
    id: String,
}

/// Performs `action` when it is one of this module's. A resize moves a shown feed's edge by
/// `count` rows; a hidden feed keeps its height.
pub(super) fn perform(app: &mut App, action: &Action, count: Option<NonZeroUsize>) -> Option<Flow> {
    let count = count.map_or(1, NonZeroUsize::get);
    let count = u16::try_from(count).unwrap_or(u16::MAX);
    let rows_above = app.rows_above();
    let drawn_rows = app.feed.drawn.height;
    let shown = app.is_feed_shown();
    match action {
        a if a == &TOGGLE_FEED => app.toggle_feed(),
        a if a == &ENTER_FEED => app.enter_feed(),
        a if a == &HIDE_OUTSIDE => app.toggle_outside_edits(),
        a if a == &FEED_TALLER && shown => {
            app.feed
                .resize(drawn_rows.saturating_add(count), rows_above);
        }
        a if a == &FEED_SHORTER && shown => {
            app.feed
                .resize(drawn_rows.saturating_sub(count), rows_above);
        }
        a if a == &FEED_TALLER || a == &FEED_SHORTER => return Some(Flow::Continue),
        _ => return None,
    }

    Some(Flow::Redraw)
}

/// Performs `fired` while the feed holds the keys. `open` reveals the feed line's file rather
/// than acting on the tree's cursor, and `open_page` and `inspect` open the line's page. On that
/// page the actions that go back, quit or enter the feed only close it. In the feed, those that
/// would quit, close a node, clear marks, switch region or enter the feed hand the keys back to
/// what is above it, the tree or a page.
pub(super) fn dispatch(app: &mut App, fired: &Fired, fs: &impl Fs) -> Flow {
    let inspecting = app.feed.mode == Mode::Inspecting;
    match fired.action {
        a if a == &OPEN => {
            app.close_inspect();
            app.open_feed_line(fs)
        }
        a if inspecting
            && [&QUIT, &CLOSE_NODE, &CLEAR_MARKS, &INSPECT, &ENTER_FEED].contains(&a) =>
        {
            app.close_inspect();
            Flow::Redraw
        }
        a if a == &OPEN_PAGE || a == &INSPECT => app.open_inspect(),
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

/// The file or folder `line`'s call is about: the first it names, or for a move where that went.
pub(super) fn subject_path<'a>(line: &'a FeedLine, root: &'a Path) -> Option<&'a Path> {
    let mut paths = shown_paths(line, root);
    let path = match line.write_kind {
        Some(WriteKind::Moved) => paths.last(),
        _ => paths.next(),
    };

    path.map(PathBuf::as_path)
}

impl App {
    pub fn is_feed_shown(&self) -> bool {
        self.feed.mode != Mode::Hidden
    }

    /// Whether the feed holds the keys, or the page of one of its lines does.
    pub fn is_feed_active(&self) -> bool {
        matches!(self.feed.mode, Mode::Active | Mode::Inspecting)
    }

    /// Whether the keys move the feed's cursor.
    pub fn are_keys_on_feed_lines(&self) -> bool {
        self.feed.mode == Mode::Active
    }

    /// The line whose page is open, the one under the feed's cursor; `None` while none is.
    pub fn inspected(&self) -> Option<&FeedLine> {
        self.feed_line()
            .filter(|_| self.feed.mode == Mode::Inspecting)
    }

    /// The shown family's lines that the feed shows, oldest first.
    fn feed_lines(&self) -> impl Iterator<Item = &FeedLine> {
        let filter = self.feed_filter();

        self.store
            .shown()
            .into_iter()
            .flat_map(move |family| filter.shown_lines(&family.feed))
            .map(|(_, line)| line)
    }

    /// The line under the feed's cursor; `None` when the feed shows none.
    pub(super) fn feed_line(&self) -> Option<&FeedLine> {
        self.feed_lines().nth(self.feed_cursor())
    }

    /// The rows the feed takes of the `rows` it shares with the tree, its rule and blank row
    /// included; none while closed.
    pub fn feed_rows(&self, rows: u16) -> u16 {
        if !self.is_feed_shown() {
            return 0;
        }

        self.feed.height.of(rows)
    }

    /// Records where an open feed was drawn, its rule on the first row, and places a target on it
    /// and on its rule.
    pub fn set_feed_area(&mut self, area: Rect) {
        self.feed.drawn = area;
        self.place_target(area, Target::Feed);
        self.place_target(Rect { height: 1, ..area }, Target::FeedRule);
    }

    /// Places a target on each line the feed shows in `area`.
    pub fn place_feed_lines(&mut self, area: Rect) {
        self.feed.lines_drawn = area;
        for (index, row) in (self.feed_offset()..self.feed_len()).zip(area.rows()) {
            self.place_target(row, Target::FeedLine(index));
        }
    }

    /// The line drawn at `at`, as an index into those the feed shows, if any.
    pub(super) fn feed_line_at(&self, at: Position) -> Option<usize> {
        let area = self.feed.lines_drawn;
        if !self.is_feed_shown() || !area.contains(at) {
            return None;
        }
        let index = self.feed_offset() + usize::from(at.y - area.y);

        (index < self.feed_len()).then_some(index)
    }

    /// The ID of the call the line at `index` is for.
    pub(super) fn feed_call(&self, index: usize) -> Option<String> {
        self.feed_lines()
            .nth(index)
            .map(|line| line.call_id.clone())
    }

    /// The index of the line for the call `id`, if the feed shows one.
    pub fn feed_line_of(&self, id: &str) -> Option<usize> {
        self.feed_lines().position(|line| line.call_id == id)
    }

    /// The line the pointer rests on, as an index into those the feed shows, if any.
    pub fn hovered_feed_line(&self) -> Option<usize> {
        match self.hovered_target()? {
            Target::FeedLine(index) => Some(index),
            _ => None,
        }
    }

    /// Whether the pointer rests on the feed's rule or holds it.
    pub fn is_feed_rule_lit(&self) -> bool {
        self.feed.is_rule_held || self.is_hovered(Target::FeedRule)
    }

    /// The rows above the feed in the last frame, the tree's or those of a page over it.
    fn rows_above(&self) -> u16 {
        if self.is_page_covering() {
            self.feed.drawn.y
        } else {
            u16::try_from(self.view.height().get()).unwrap_or(u16::MAX)
        }
    }

    /// Whether the feed was open after `line` last changed.
    pub(super) fn has_shown(&self, line: &FeedLine) -> bool {
        line.at <= self.feed.shown_until
    }

    /// Opens the feed, or closes it, which leaves its trouble so far as seen.
    pub(super) fn toggle_feed(&mut self) {
        if self.is_feed_shown()
            && let Some(family) = self.store.shown()
        {
            let newest = family.feed.iter().map(|line| line.at).max();
            self.feed.shown_until = newest.unwrap_or_default();
        }

        self.feed.mode = match self.feed.mode {
            Mode::Hidden => Mode::Shown,
            Mode::Shown | Mode::Scrolled | Mode::Active | Mode::Inspecting => Mode::Hidden,
        };
    }

    /// Opens the page of the feed cursor's line; an empty feed has none.
    fn open_inspect(&mut self) -> Flow {
        if self.feed_line().is_none() {
            return Flow::Continue;
        }
        self.feed.mode = Mode::Inspecting;

        Flow::Redraw
    }

    /// Closes the line's page if it is open, the feed keeping the keys.
    pub(super) fn close_inspect(&mut self) {
        if self.feed.mode == Mode::Inspecting {
            self.feed.mode = Mode::Active;
        }
    }

    /// Folds `batch` into the store, notes where it shows the agent working, and records its edits
    /// outside the project, with a notice for the shown family's first. The feed's cursor stays on
    /// its call.
    pub(super) fn fold_activity(&mut self, batch: &[Activity], fs: &impl Fs) {
        self.keeping_feed_cursor(|app| {
            for activity in batch {
                app.store.apply(activity);
                app.note_agent_directory(activity, fs);
            }

            // After the notes above, so an edit in a worktree the agent just entered is inside.
            app.outside.record(batch, fs);
            if let Some(root) = app.store.shown_root()
                && app.outside.announce(root)
            {
                app.notice = Some(Notice::WroteOutside);
            }
        });
        self.follow_newest_line();
    }

    /// Records that the shown family of `root` runs in `directory`. A worktree that joins its
    /// project can bring back lines `O` hid; the feed's cursor stays on its call.
    pub(super) fn follow_project(&mut self, root: &str, directory: &Path, fs: &impl Fs) {
        self.keeping_feed_cursor(|app| app.outside.follow(root, directory, fs));
    }

    /// Runs `change`, the feed's cursor staying on its call.
    fn keeping_feed_cursor(&mut self, change: impl FnOnce(&mut Self)) {
        let cursor_call = self.cursor_call();

        change(self);

        if let Some(cursor_call) = cursor_call {
            self.keep_feed_cursor(&cursor_call);
        }
    }

    /// Hides the family's edits outside its project, or shows them again, the feed's cursor
    /// staying on its call, or landing on the newest line when none was shown.
    fn toggle_outside_edits(&mut self) {
        let cursor_call = self.cursor_call();
        self.feed.outside_hidden = !self.feed.outside_hidden;

        if let Some(cursor_call) = cursor_call {
            self.keep_feed_cursor(&cursor_call);
        } else {
            let len = self.feed_len();
            self.feed.view.move_to(len.saturating_sub(1), len);
        }
    }

    /// The call under the feed's cursor; `None` when the feed shows no line.
    fn cursor_call(&self) -> Option<CursorCall> {
        let family = self.store.shown()?;
        let (index, line) = self
            .feed_filter()
            .shown_lines(&family.feed)
            .nth(self.feed_cursor())?;

        Some(CursorCall {
            index,
            id: line.call_id.clone(),
        })
    }

    /// Moves the feed's cursor back to `call` after its lines changed: to the nearest shown line
    /// before it when its own is hidden, or the oldest shown when there is none or its own
    /// dropped. Closes inspect when no line is left.
    fn keep_feed_cursor(&mut self, call: &CursorCall) {
        let Some(family) = self.store.shown() else {
            return;
        };
        let filter = self.feed_filter();

        // A line further back is a new one: the call's own dropped before a later record of it.
        let index = family
            .feed
            .iter()
            .take(call.index + 1)
            .position(|line| line.call_id == call.id);
        let new_cursor = index.map_or(0, |call_index| {
            filter
                .shown_lines(&family.feed)
                .take_while(|&(shown_index, _)| shown_index <= call_index)
                .count()
                .saturating_sub(1)
        });

        let cursor = self.feed_cursor();
        let len = self.feed_len();
        let direction = if new_cursor < cursor {
            Direction::Up
        } else {
            Direction::Down
        };
        self.feed
            .view
            .page(direction, new_cursor.abs_diff(cursor), len);
        if len == 0 {
            self.close_inspect();
        }
    }

    /// Shows the feed and hands it the keys, its cursor on the newest line.
    pub(super) fn enter_feed(&mut self) {
        self.feed.mode = Mode::Active;
        let len = self.feed_len();
        self.feed.view.move_to(len.saturating_sub(1), len);
    }

    /// Closes inspect and hands the keys back to the tree or the page above the feed; returns
    /// whether the feed held them.
    pub(super) fn leave_feed(&mut self) -> bool {
        if !self.is_feed_active() {
            return false;
        }
        self.feed.mode = Mode::Shown;
        true
    }

    /// Goes back to the newest line of an open feed, the tree holding the keys.
    pub(super) fn show_newest_activity(&mut self) {
        if self.is_feed_shown() {
            self.feed.mode = Mode::Shown;
        }
    }

    /// Puts the feed's cursor on the line at `index` and hands the feed the keys, opening it when
    /// it is closed; the second click on a line within `DOUBLE_CLICK` opens its page.
    pub(super) fn click_feed_line(&mut self, index: usize, now: SystemTime) -> Flow {
        if !self.is_feed_active() {
            self.feed.mode = Mode::Active;
        }
        let len = self.feed_len();
        self.feed.view.move_to(index, len);

        let Some(call) = self.feed_line().map(|line| line.call_id.clone()) else {
            return Flow::Redraw;
        };
        let is_second = self.feed.last_click.take().is_some_and(|(last, at)| {
            last == call && now.duration_since(at).is_ok_and(|gap| gap <= DOUBLE_CLICK)
        });
        if is_second {
            return self.open_inspect();
        }
        self.feed.last_click = Some((call, now));

        Flow::Redraw
    }

    /// Scrolls the feed by a turn of the wheel; one that doesn't hold the keys follows its newest
    /// line again once that is back on screen.
    pub(super) fn wheel_feed(&mut self, direction: Direction) -> Flow {
        let (view, len) = self.feed_view();
        view.scroll(direction, WHEEL_ROWS, len);
        let is_at_newest = view.offset() + view.height().get() >= len;

        if !self.is_feed_active() {
            self.feed.mode = if is_at_newest {
                Mode::Shown
            } else {
                Mode::Scrolled
            };
        }

        Flow::Redraw
    }

    /// Whether the pointer holds the feed's rule.
    pub(super) fn is_feed_rule_held(&self) -> bool {
        self.feed.is_rule_held
    }

    /// Takes hold of the feed's rule, for the pointer's next moves to drag.
    pub(super) fn hold_feed_rule(&mut self) -> Flow {
        self.feed.is_rule_held = true;
        Flow::Redraw
    }

    /// Lets go of the feed's rule.
    pub(super) fn release_feed_rule(&mut self) -> Flow {
        if mem::take(&mut self.feed.is_rule_held) {
            Flow::Redraw
        } else {
            Flow::Continue
        }
    }

    /// Moves a held rule to the screen's row `y`, as far as the feed and the tree can give; `None`
    /// when the pointer holds none.
    pub(super) fn drag_feed_rule(&mut self, y: u16) -> Option<Flow> {
        if !self.feed.is_rule_held || !self.is_feed_shown() {
            return None;
        }

        let rows = self.feed.drawn.bottom().saturating_sub(y);
        let rows_above = self.rows_above();
        self.feed.resize(rows, rows_above);

        Some(Flow::Redraw)
    }

    /// The feed's view and line count, for the Move keys.
    pub(super) fn feed_view(&mut self) -> (&mut View, usize) {
        let len = self.feed_len();
        (&mut self.feed.view, len)
    }

    /// The feed cursor's index into the lines the feed shows, oldest first.
    pub fn feed_cursor(&self) -> usize {
        self.feed.view.cursor()
    }

    pub fn feed_offset(&self) -> usize {
        self.feed.view.offset()
    }

    /// Records how many lines the feed shows, scrolling so its cursor stays on screen, or its
    /// newest line until something scrolls it or hands it the keys.
    pub fn set_feed_viewport(&mut self, rows: usize) {
        let len = self.feed_len();
        self.feed.view.set_height(rows, len);
        self.follow_newest_line();
    }

    /// Scrolls the feed to its newest line until something scrolls it or hands it the keys.
    fn follow_newest_line(&mut self) {
        if self.feed.mode == Mode::Shown {
            let len = self.feed_len();
            self.feed.view.move_to(len.saturating_sub(1), len);
        }
    }

    pub(super) fn feed_len(&self) -> usize {
        self.feed_lines().count()
    }

    /// Reveals in the tree the first path the line under the feed's cursor names other than the
    /// root and its ancestors; a line with no such path, or one the tree cannot reveal, changes
    /// nothing, though the footer explains a path the tree hides.
    fn open_feed_line(&mut self, fs: &impl Fs) -> Flow {
        let Some(path) = self
            .feed_line()
            .and_then(|line| shown_paths(line, self.root()).next().cloned())
        else {
            return Flow::Continue;
        };

        match self.reveal(&path, fs) {
            Ok(Some(_)) => {}
            Ok(None) => return self.note_hidden(&path),
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "listing a folder failed");
                return Flow::Continue;
            }
        }
        self.refresh_rows(Cause::User(self.tree.find(&path)));
        self.show_folder();

        Flow::Redraw
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::{Duration, SystemTime};

    use agent_filetree::follow::{Followed, SessionIds, Target};
    use agent_filetree::preview::{Content, PreviewDone, PreviewKind};
    use agent_filetree::rex::{Device, Request};
    use agent_filetree::theme::Ink;
    use agent_filetree_core::{Activity, FEED_LINES, Kind, Outcome, Phase};
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;
    use ratatui::style::Color;
    use ratatui::text::Line;

    use crate::app::mouse::tests::click_at;
    use crate::app::preview::Region;
    use crate::app::tests::{app, app_with_config, feed as press, relative_cursor_path};
    use crate::app::touch::tests::swipe;
    use crate::app::{App, AppEvent, Flow, Notice, flow_for_event, flow_for_mouse};
    use crate::test_fs::{self, ROOT};
    use crate::ui::tests::{render_after, van_helsing_shades};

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
            at: 0,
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

    #[test]
    fn l_on_a_feed_line_reveals_its_file() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(vec![call("1", &["crates/core/lib.rs"])]);

        press(&mut app, "<C-w>jl", &fs);

        assert_eq!(relative_cursor_path(&app), Path::new("crates/core/lib.rs"));
        let core = app
            .tree()
            .find(&Path::new(ROOT).join("crates/core"))
            .unwrap();
        assert!(app.tree().node(core).is_expanded());
        assert!(app.is_feed_active());
    }

    #[test]
    fn l_on_a_search_of_the_root_reveals_its_first_found_file() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(vec![Activity {
            paths: vec![
                PathBuf::from(ROOT),
                Path::new(ROOT).join("crates/core/lib.rs"),
            ],
            ..test_fs::activity("1", Kind::Search, Phase::Succeeded)
        }]);

        press(&mut app, "<C-w>jl", &fs);

        assert_eq!(relative_cursor_path(&app), Path::new("crates/core/lib.rs"));
    }

    #[test]
    fn l_on_a_scoped_search_reveals_its_folder() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(vec![Activity {
            kind: Kind::Search,
            ..call("1", &["crates/core", "crates/core/lib.rs"])
        }]);

        press(&mut app, "<C-w>jl", &fs);

        assert_eq!(relative_cursor_path(&app), Path::new("crates/core"));
    }

    #[test]
    fn l_on_a_line_for_a_hidden_file_says_why_nothing_opens() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(vec![call("1", &[".git/config"])]);

        let flow = press(&mut app, "H<C-w>jl", &fs);

        assert_eq!(flow, Flow::Redraw);
        assert_eq!(app.notice(), Some(Notice::HiddenName));
        assert_eq!(relative_cursor_path(&app), Path::new("crates"));
    }

    #[test]
    fn l_on_a_line_without_a_path_changes_nothing() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(vec![call("1", &[])]);

        press(&mut app, "<C-w>jl", &fs);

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

    /// Where a click lands on the third row of a tree whose area starts at row 1.
    const TREE_CLICK: (u16, u16) = (20, 3);

    #[test]
    fn clicking_the_tree_hands_it_the_keys() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(vec![call("1", &["README.md"])]);
        app.set_viewport(5);
        app.set_areas(Rect::new(0, 1, 40, 5), None);
        press(&mut app, "<C-w>j", &fs);

        click_at(&mut app, TREE_CLICK, 0);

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

        press(&mut app, "A", &fs);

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
            at: 0,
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
    fn enter_or_space_opens_the_lines_page_and_every_back_key_returns_to_the_line() {
        let fs = test_fs::fixture_fs();
        for open in ["<CR>", "<Space>"] {
            for close in ["<Space>", "<Esc>", "h", "q", "<C-w>j"] {
                let calls = (1..=3).map(|n| call(&n.to_string(), &["README.md"]));
                let mut app = app_with(calls.collect());

                press(&mut app, "<C-w>jk", &fs);
                assert_eq!(inspected(&app), None);
                press(&mut app, open, &fs);
                assert_eq!(inspected(&app), Some("2"));
                assert!(app.is_page_covering());

                press(&mut app, close, &fs);
                assert_eq!(inspected(&app), None, "{close}");
                assert!(app.is_feed_active(), "{close}");
                assert_eq!(app.feed_cursor(), 1, "{close}");
            }
        }
    }

    #[test]
    fn a_page_stays_over_the_feed_while_the_keys_go_between_them() {
        let fs = test_fs::fixture_fs();
        for back in ["<C-w>j", "<Tab>", "<Esc>", "h", "q"] {
            let calls = (1..=3).map(|n| call(&n.to_string(), &["README.md"]));
            let mut app = app_with(calls.collect());
            press(&mut app, "7j<CR>", &fs);

            press(&mut app, "A", &fs);
            assert!(app.is_feed_shown() && !app.is_feed_active(), "{back}");
            press(&mut app, "<C-w>jk", &fs);
            assert!(app.is_feed_active(), "{back}");
            assert_eq!(app.feed_cursor(), 1, "{back}");

            press(&mut app, "<Space>", &fs);
            assert_eq!(inspected(&app), Some("2"), "{back}");
            press(&mut app, "h", &fs);
            assert_eq!(inspected(&app), None, "{back}");

            assert_eq!(app.active_region(), Region::Page, "{back}");
            press(&mut app, back, &fs);
            assert!(app.is_feed_shown() && !app.is_feed_active(), "{back}");
            assert_eq!(app.active_region(), Region::Page, "{back}");

            press(&mut app, "A", &fs);
            assert!(!app.is_feed_shown(), "{back}");
            assert_eq!(app.active_region(), Region::Page, "{back}");
        }
    }

    #[test]
    fn hiding_or_leaving_the_feed_and_a_new_family_close_inspect() {
        let fs = test_fs::fixture_fs();
        for trigger in ["A", "<Tab>", "a click", "a new family"] {
            let mut app = app_with(vec![call("1", &["README.md"])]);
            app.set_viewport(5);
            app.set_areas(Rect::new(0, 1, 40, 5), None);
            press(&mut app, "<C-w>j<Space>", &fs);
            assert_eq!(inspected(&app), Some("1"), "{trigger}");

            match trigger {
                "a click" => {
                    click_at(&mut app, TREE_CLICK, 0);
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
                at: 0,
            };
            follow(&mut app, Followed::Target(target));
            assert_eq!(inspected(&app), None);
            assert!(app.is_feed_active());
            assert_eq!(app.feed_cursor(), 1);
        }
    }

    #[test]
    fn closing_inspect_leaves_an_open_peek_as_it_was() {
        let fs = test_fs::fixture_fs();
        for (setup, kind) in [("l", PreviewKind::File), ("ld", PreviewKind::Diff)] {
            let mut app = app_with(vec![call("1", &["README.md"])]);
            app.set_viewport(20);
            press(&mut app, &format!("7j{setup}"), &fs);
            let job = app.take_preview_request().expect("a request");
            assert_eq!(job.kind, kind);
            app.apply_preview(PreviewDone {
                path: job.path,
                kind,
                content: Arc::new(Content::Text {
                    lines: vec![Line::from("one")],
                    truncated: None,
                }),
            });
            let shown = |app: &App| {
                let path = app.preview_path().map(Path::to_path_buf);
                (path, app.preview_kind(), app.tree_lines(), app.offset())
            };
            let before = shown(&app);
            assert!(before.2.len() > app.rows().len(), "{setup}");

            press(&mut app, "<C-w>j<Space>", &fs);
            assert_eq!(inspected(&app), Some("1"), "{setup}");
            app.take_preview_request();
            press(&mut app, "<Esc>", &fs);
            app.take_preview_request();

            assert_eq!(shown(&app), before, "{setup}");
        }
    }

    #[test]
    fn a_files_key_closes_inspect_to_act_on_the_file() {
        let fs = test_fs::fixture_fs();
        for (key, keeps_peek, has_page) in [("P", true, false), ("d", false, true)] {
            let mut app = app_with(vec![call("1", &["README.md"])]);
            press(&mut app, "<C-w>j<Space>", &fs);
            assert_eq!(inspected(&app), Some("1"), "{key}");

            press(&mut app, key, &fs);

            assert_eq!(inspected(&app), None, "{key}");
            assert_eq!(app.keeps_peek(), keeps_peek, "{key}");
            assert_eq!(app.is_page_shown(), has_page, "{key}");
        }
    }

    #[test]
    fn l_on_a_calls_page_goes_back_and_reveals_its_file() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(vec![call("1", &["crates/core/lib.rs"])]);

        press(&mut app, "<C-w>j<Space>l", &fs);

        assert_eq!(relative_cursor_path(&app), Path::new("crates/core/lib.rs"));
        assert_eq!(inspected(&app), None);
    }

    #[test]
    fn space_in_the_feed_opens_no_look() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(vec![call("1", &["README.md"])]);

        press(&mut app, "<C-w>j<Space>", &fs);
        assert_eq!(app.take_rex_requests(), []);

        press(&mut app, "<Esc><Esc>5j<Space>", &fs);
        assert_eq!(app.take_rex_requests(), [Request::Locate]);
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

    fn outside_edit(id: &str) -> Activity {
        Activity {
            paths: vec![PathBuf::from("/elsewhere/notes.md")],
            ..test_fs::activity(id, Kind::Write, Phase::Succeeded)
        }
    }

    /// Calls named by their first index, an outside edit for each `o` in `kinds` and otherwise a
    /// read in the project.
    fn calls(kinds: &str) -> Vec<Activity> {
        kinds
            .char_indices()
            .map(|(n, kind)| match kind {
                'o' => outside_edit(&n.to_string()),
                _ => call(&n.to_string(), &["README.md"]),
            })
            .collect()
    }

    fn shown_calls(app: &App) -> Vec<&str> {
        app.feed_lines().map(|line| line.call_id.as_str()).collect()
    }

    fn cursor_call_id(app: &App) -> Option<&str> {
        app.feed_line().map(|line| line.call_id.as_str())
    }

    #[test]
    fn the_hide_key_hides_outside_edits_and_shows_them_again() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(calls("rorro"));

        press(&mut app, "<C-w>jO", &fs);
        assert_eq!(shown_calls(&app), ["0", "2", "3"]);

        press(&mut app, "O", &fs);
        assert_eq!(shown_calls(&app), ["0", "1", "2", "3", "4"]);
    }

    #[test]
    fn an_unlisted_shell_call_shows_in_call_order_once_it_wrote_a_file() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with_config("[activity]\nkinds = [\"write\"]\n");
        show(&mut app, "ses_a");
        let edit = |id: &str| Activity {
            kind: Kind::Write,
            ..call(id, &["README.md"])
        };
        let redirect = |kind, phase, paths: &[&str]| Activity {
            kind,
            phase,
            commands: vec!["echo x > a.rs".into()],
            ..call("shell", paths)
        };

        let started = redirect(Kind::Shell, Phase::Started, &[]);
        let batch = vec![edit("before"), started, edit("after")];
        follow(&mut app, Followed::Activity(batch));
        press(&mut app, "<C-w>j", &fs);
        assert_eq!(shown_calls(&app), ["before", "after"]);
        assert_eq!(cursor_call_id(&app), Some("after"));

        let ended = redirect(Kind::Write, Phase::Succeeded, &["a.rs"]);
        follow(&mut app, Followed::Activity(vec![ended]));

        assert_eq!(shown_calls(&app), ["before", "shell", "after"]);
        assert_eq!(cursor_call_id(&app), Some("after"));
    }

    #[test]
    fn the_hide_key_does_nothing_outside_the_feed() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(calls("ro"));

        press(&mut app, "O", &fs);

        assert_eq!(shown_calls(&app), ["0", "1"]);
    }

    #[test]
    fn the_cursor_stays_on_its_call_as_outside_edits_hide_and_show() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(calls("ororo"));
        press(&mut app, "<C-w>jk", &fs);
        assert_eq!(cursor_call_id(&app), Some("3"));

        for index in [1, 3] {
            press(&mut app, "O", &fs);

            assert_eq!(cursor_call_id(&app), Some("3"));
            assert_eq!(app.feed_cursor(), index);
        }
    }

    #[test]
    fn a_cursor_on_a_hidden_edit_moves_to_the_nearest_line_before_it() {
        let fs = test_fs::fixture_fs();
        for (kinds, to_cursor, lands_on) in [
            ("rrooor", "k", "1"),
            ("rroorr", "gg2j", "1"),
            // None before it, so the oldest line left.
            ("oorr", "ggj", "2"),
        ] {
            let mut app = app_with(calls(kinds));
            press(&mut app, &format!("<C-w>j{to_cursor}"), &fs);

            press(&mut app, "O", &fs);

            assert_eq!(cursor_call_id(&app), Some(lands_on), "{kinds}");
        }
    }

    #[test]
    fn new_lines_keep_the_cursor_on_its_call_while_outside_edits_are_hidden() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(calls("roror"));
        press(&mut app, "<C-w>jOk", &fs);

        let newer = vec![outside_edit("new 1"), call("new 2", &["README.md"])];
        follow(&mut app, Followed::Activity(newer));

        assert_eq!(shown_calls(&app), ["0", "2", "4", "new 2"]);
        assert_eq!(cursor_call_id(&app), Some("2"));
    }

    #[test]
    fn dropped_lines_keep_the_cursor_on_its_call_while_outside_edits_are_hidden() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(calls(&"or".repeat(FEED_LINES / 2)));
        press(&mut app, "<C-w>jO5gg", &fs);
        assert_eq!(cursor_call_id(&app), Some("9"));

        let newer = (0..4).map(|n| outside_edit(&format!("new {n}"))).collect();
        follow(&mut app, Followed::Activity(newer));

        assert_eq!(cursor_call_id(&app), Some("9"));
        assert_eq!(app.feed_cursor(), 2);
    }

    #[test]
    fn a_line_that_names_its_outside_path_late_hands_the_cursor_to_the_line_before() {
        let fs = test_fs::fixture_fs();
        let started = test_fs::activity("2", Kind::Write, Phase::Started);
        let mut app = app_with([calls("rr"), vec![started]].concat());
        press(&mut app, "<C-w>jO", &fs);
        assert_eq!(cursor_call_id(&app), Some("2"));

        follow(&mut app, Followed::Activity(vec![outside_edit("2")]));

        assert_eq!(cursor_call_id(&app), Some("1"));
    }

    #[test]
    fn an_earlier_edit_that_also_names_a_project_file_shows_without_moving_the_cursor() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(calls("orr"));
        press(&mut app, "<C-w>jO", &fs);
        assert_eq!(app.feed_cursor(), 1);

        let also_inside = Activity {
            kind: Kind::Write,
            ..call("0", &["README.md"])
        };
        follow(&mut app, Followed::Activity(vec![also_inside]));

        assert_eq!(shown_calls(&app), ["0", "1", "2"]);
        assert_eq!(cursor_call_id(&app), Some("2"));
    }

    #[test]
    fn hiding_every_line_closes_inspect() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(calls("oo"));
        press(&mut app, "<C-w>jk<Space>", &fs);
        assert_eq!(inspected(&app), Some("0"));

        press(&mut app, "O", &fs);
        assert_eq!(inspected(&app), None);

        follow(
            &mut app,
            Followed::Activity(vec![call("new", &["README.md"])]),
        );
        assert_eq!(inspected(&app), None);
        assert!(app.is_feed_active());
    }

    #[test]
    fn showing_edits_again_after_hiding_every_line_lands_on_the_newest() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(calls("ooo"));

        press(&mut app, "<C-w>jggOO", &fs);

        assert_eq!(cursor_call_id(&app), Some("2"));
    }

    #[test]
    fn the_last_shown_line_dropping_closes_inspect() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(calls("r"));
        press(&mut app, "<C-w>jO<Space>", &fs);
        assert_eq!(inspected(&app), Some("0"));

        let newer = (0..FEED_LINES).map(|n| outside_edit(&format!("new {n}")));
        follow(&mut app, Followed::Activity(newer.collect()));
        follow(
            &mut app,
            Followed::Activity(vec![call("last", &["README.md"])]),
        );

        assert_eq!(shown_calls(&app), ["last"]);
        assert_eq!(inspected(&app), None);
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
    fn the_feed_starts_closed_and_its_key_opens_and_closes_it() {
        let mut app = app();
        let fs = test_fs::fixture_fs();
        assert!(!app.is_feed_shown());

        press(&mut app, "A", &fs);
        assert!(app.is_feed_shown() && !app.is_feed_active());

        press(&mut app, "A", &fs);
        assert!(!app.is_feed_shown());
    }

    #[test]
    fn the_config_can_start_with_the_feed_open() {
        assert!(app_with_config("[feed]\nshown = true\n").is_feed_shown());
    }

    #[test]
    fn an_open_feed_takes_a_third_of_the_rows_up_to_its_configured_height() {
        let fs = test_fs::fixture_fs();
        for (config, rows, expected) in [
            ("", 39, 12),
            ("", 22, 8),
            ("", 14, 5),
            ("", 2, 1),
            ("", 1, 0),
            ("", 0, 0),
            ("[feed]\nheight = 6\n", 39, 6),
            ("[feed]\nheight = 6\n", 14, 5),
        ] {
            let mut app = app_with_config(config);
            press(&mut app, "A", &fs);

            assert_eq!(app.feed_rows(rows), expected, "{config:?} in {rows} rows");
        }
    }

    #[test]
    fn a_closed_feed_takes_no_rows() {
        assert_eq!(app().feed_rows(39), 0);
    }

    /// The app with its feed open, 5 of the 14 rows it shares with the tree.
    fn app_in_a_short_pane() -> App {
        let mut app = app();
        press(&mut app, "A", &test_fs::fixture_fs());
        app.set_viewport(9);
        app.set_feed_area(Rect::new(0, 9, 40, app.feed_rows(14)));
        app
    }

    #[test]
    fn the_feed_grows_and_shrinks_from_the_height_on_screen_and_leaves_the_tree_a_row() {
        let fs = test_fs::fixture_fs();
        for (keys, expected) in [
            ("<C-w>+", 6),
            ("<C-w>-", 4),
            ("9<C-w>-", 1),
            ("20<C-w>+", 13),
        ] {
            let mut app = app_in_a_short_pane();

            press(&mut app, keys, &fs);

            assert_eq!(app.feed_rows(14), expected, "{keys}");
        }
    }

    #[test]
    fn a_resized_feed_keeps_its_height_in_a_taller_pane() {
        let mut app = app_in_a_short_pane();

        press(&mut app, "<C-w>+", &test_fs::fixture_fs());

        assert_eq!(app.feed_rows(39), 6);
    }

    #[test]
    fn a_closed_feed_keeps_its_height() {
        let mut app = app_in_a_short_pane();

        press(&mut app, "A9<C-w>+3<C-w>-A", &test_fs::fixture_fs());

        assert_eq!(app.feed_rows(14), 5);
    }

    #[test]
    fn a_feed_resized_taller_than_a_later_pane_leaves_the_tree_a_row() {
        let mut app = app();
        app.set_viewport(28);
        press(&mut app, "A20<C-w>+", &test_fs::fixture_fs());

        assert_eq!(app.feed_rows(10), 9);
    }

    /// The frame's height: the open feed is its rows 20 to 29, the rule, 8 lines and a blank.
    const FRAME_ROWS: u16 = 32;
    const RULE: u16 = 20;
    const FIRST_LINE: u16 = 21;

    fn drawn(app: &mut App) -> Buffer {
        let terminal = render_after(app, (34, FRAME_ROWS), Duration::ZERO);
        terminal.backend().buffer().clone()
    }

    /// The app with its feed open on `count` reads of `crates/core/lib.rs`, and drawn.
    fn app_with_open_feed(count: usize) -> App {
        let calls = (0..count).map(|n| call(&n.to_string(), &["crates/core/lib.rs"]));
        let mut app = app_with(calls.collect());
        app.set_shades(&van_helsing_shades());
        press(&mut app, "A", &test_fs::fixture_fs());
        drawn(&mut app);
        app
    }

    fn mouse(app: &mut App, kind: MouseEventKind, row: u16, now: SystemTime) -> Flow {
        let event = MouseEvent {
            kind,
            column: 10,
            row,
            modifiers: KeyModifiers::NONE,
        };
        let flow = flow_for_mouse(app, event, &test_fs::fixture_fs(), now);
        drawn(app);

        flow
    }

    fn click(app: &mut App, row: u16, now: SystemTime) {
        mouse(app, MouseEventKind::Down(MouseButton::Left), row, now);
        mouse(app, MouseEventKind::Up(MouseButton::Left), row, now);
    }

    #[test]
    fn a_swipe_from_the_tree_leaves_the_feed_it_crosses_into_where_it_is() {
        let mut app = app_with_open_feed(12);
        assert_eq!((app.cursor(), app.feed_offset()), (0, 4));

        swipe(&mut app, (10, RULE - 3), FIRST_LINE + 2);

        assert_eq!((app.cursor(), app.feed_offset()), (6, 4));
    }

    #[test]
    fn a_click_on_a_feed_line_puts_the_cursor_there_and_hands_it_the_keys() {
        for keys in ["j", "<C-w>j", "p<Tab>"] {
            let mut app = app_with_open_feed(12);
            press(&mut app, keys, &test_fs::fixture_fs());
            drawn(&mut app);

            click(&mut app, FIRST_LINE + 2, test_fs::now());

            assert_eq!((app.feed_cursor(), app.feed_offset()), (6, 4), "{keys}");
            press(&mut app, "k", &test_fs::fixture_fs());
            assert_eq!(app.feed_cursor(), 5, "{keys}");
        }
    }

    #[test]
    fn a_second_click_on_a_feed_line_within_half_a_second_opens_its_page() {
        for (second_row, gap, is_opened) in [
            (FIRST_LINE, 500, true),
            (FIRST_LINE, 501, false),
            (FIRST_LINE + 1, 100, false),
        ] {
            let mut app = app_with_open_feed(12);
            let start = test_fs::now();

            click(&mut app, FIRST_LINE, start);
            click(&mut app, second_row, start + Duration::from_millis(gap));

            let is_inspecting = app.inspected().is_some();
            assert_eq!(is_inspecting, is_opened, "row {second_row} after {gap} ms");
            assert!(app.is_feed_active());
        }
    }

    /// Brings `app` up to `now`, as the loop does before a frame, and draws it.
    fn advance(app: &mut App, now: SystemTime) {
        app.advance(now, &test_fs::fixture_fs());
        drawn(app);
    }

    #[test]
    fn lines_that_slide_under_the_pointer_clear_the_hover_until_it_moves() {
        let mut app = app_with_open_feed(12);
        let now = test_fs::now();
        mouse(&mut app, MouseEventKind::Moved, FIRST_LINE + 3, now);
        advance(&mut app, now);
        assert_eq!(app.hovered_feed_line(), Some(7));

        follow(
            &mut app,
            Followed::Activity(vec![call("a", &["README.md"])]),
        );
        advance(&mut app, now);
        assert_eq!(app.hovered_feed_line(), None);

        mouse(&mut app, MouseEventKind::ScrollUp, FIRST_LINE + 3, now);
        advance(&mut app, now);
        assert_eq!(
            app.hovered_feed_line(),
            Some(7),
            "the wheel lights what it brings"
        );
    }

    #[test]
    fn a_press_just_after_the_lines_slid_goes_to_the_line_that_was_there() {
        for (gap, expected) in [(200, 7), (201, 8)] {
            let mut app = app_with_open_feed(12);
            let start = test_fs::now();
            mouse(&mut app, MouseEventKind::Moved, FIRST_LINE + 3, start);
            advance(&mut app, start);

            follow(
                &mut app,
                Followed::Activity(vec![call("a", &["README.md"])]),
            );
            advance(&mut app, start);
            click(&mut app, FIRST_LINE + 3, start + Duration::from_millis(gap));

            assert_eq!(app.feed_cursor(), expected, "after {gap} ms");
        }
    }

    #[test]
    fn a_click_goes_to_the_line_that_was_pressed_when_the_feed_drops_its_oldest() {
        let mut app = app_with_open_feed(FEED_LINES);
        let now = test_fs::now();
        let row = FIRST_LINE + 3;
        let pressed = FEED_LINES - 5;
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), row, now);

        follow(
            &mut app,
            Followed::Activity(vec![call("a", &["README.md"])]),
        );
        advance(&mut app, now);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), row, now);

        assert_eq!(app.feed_cursor(), pressed - 1);
    }

    #[test]
    fn the_wheel_over_an_open_feed_scrolls_it_until_it_is_back_at_the_newest() {
        let mut app = app_with_open_feed(12);
        let now = test_fs::now();
        let next = |app: &mut App, id: &str| {
            follow(app, Followed::Activity(vec![call(id, &["README.md"])]));
            drawn(app);
            app.feed_offset()
        };

        mouse(&mut app, MouseEventKind::ScrollUp, FIRST_LINE, now);
        assert_eq!(app.feed_offset(), 3);
        assert_eq!(next(&mut app, "a"), 3);

        mouse(&mut app, MouseEventKind::ScrollDown, RULE, now);
        assert_eq!(app.feed_offset(), 4);
        assert_eq!(next(&mut app, "b"), 4);

        for _ in 0..2 {
            mouse(&mut app, MouseEventKind::ScrollDown, FIRST_LINE, now);
        }
        assert_eq!(app.feed_offset(), 6);
        assert_eq!(next(&mut app, "c"), 7);

        assert_eq!(app.offset(), 0);
        assert!(!app.is_feed_active());
    }

    #[test]
    fn a_finger_scrolls_the_feed_a_line_at_a_time_and_lights_none() {
        let mut app = app_with_open_feed(12);
        app.device_found(Device::Touchscreen);
        drawn(&mut app);
        let newest = app.feed_offset();

        mouse(
            &mut app,
            MouseEventKind::ScrollUp,
            FIRST_LINE,
            test_fs::now(),
        );

        assert_eq!(app.feed_offset(), newest - 1);
        assert_eq!(app.hovered_target(), None);
    }

    #[test]
    fn a_scrolled_feed_is_back_at_the_newest_once_it_was_closed_or_its_family_left() {
        let reopen = |app: &mut App| {
            press(app, "AA", &test_fs::fixture_fs());
        };
        let visit_another_family = |app: &mut App| {
            show(app, "ses_b");
            show(app, "ses_a");
        };
        for leave in [&reopen as &dyn Fn(&mut App), &visit_another_family] {
            let mut app = app_with_open_feed(12);
            mouse(
                &mut app,
                MouseEventKind::ScrollUp,
                FIRST_LINE,
                test_fs::now(),
            );

            leave(&mut app);
            drawn(&mut app);

            assert_eq!(app.feed_offset(), 4);
        }
    }

    #[test]
    fn dragging_the_rule_resizes_the_feed_and_leaves_the_tree_a_row() {
        let mut app = app_with_open_feed(12);
        let now = test_fs::now();
        let drag = MouseEventKind::Drag(MouseButton::Left);
        let feed_rows = |app: &App| app.feed_rows(28);

        mouse(&mut app, drag, 10, now);
        assert_eq!(feed_rows(&app), 10);

        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), RULE, now);
        assert_eq!(feed_rows(&app), 10);
        for (row, expected) in [(15, 15), (4, 26), (0, 26), (25, 5), (30, 1), (20, 10)] {
            mouse(&mut app, drag, row, now);
            assert_eq!(feed_rows(&app), expected, "dragged to row {row}");
        }

        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), RULE, now);
        mouse(&mut app, drag, 10, now);
        assert_eq!(feed_rows(&app), 10);
        assert!(!app.is_feed_active());
    }

    #[test]
    fn a_move_with_no_button_down_lets_go_of_the_rule() {
        let mut app = app_with_open_feed(12);
        let now = test_fs::now();
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), RULE, now);

        mouse(&mut app, MouseEventKind::Moved, 5, now);
        mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), 5, now);

        assert!(!app.is_feed_rule_lit());
        assert_eq!(app.feed_rows(28), 10);
    }

    #[test]
    fn a_drag_of_the_rule_past_its_end_shows_no_menu_button_on_the_row_there() {
        const FIRST_ROW: u16 = 3;
        let mut app = app_with_open_feed(12);
        let now = test_fs::now();
        mouse(&mut app, MouseEventKind::Moved, FIRST_ROW, now);
        assert!(app.menu_button().is_some());

        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), RULE, now);
        mouse(
            &mut app,
            MouseEventKind::Drag(MouseButton::Left),
            FIRST_ROW,
            now,
        );

        assert!(app.is_feed_rule_lit());
        assert_eq!(app.menu_button(), None);
    }

    #[test]
    fn the_line_and_the_rule_under_the_pointer_light_up() {
        let mut app = app_with_open_feed(12);
        let now = test_fs::now();
        let shades = app.shades();
        let faint = shades.ink(Ink::Faint);
        let hover = Color::Rgb(0x1c, 0x1d, 0x1f);
        let rule = |app: &mut App| drawn(app)[(0, RULE)].fg;
        assert_eq!(rule(&mut app), faint);

        mouse(&mut app, MouseEventKind::Moved, FIRST_LINE + 1, now);
        let buffer = drawn(&mut app);
        let grounds = [0, 1, 2].map(|line| buffer[(20, FIRST_LINE + line)].bg);
        assert_eq!(grounds, [Color::Reset, hover, Color::Reset]);

        mouse(&mut app, MouseEventKind::Moved, RULE, now);
        assert_eq!(rule(&mut app), Color::Reset);

        // Past the lowest the rule goes, so the pointer is no longer on it.
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), RULE, now);
        mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), 30, now);
        assert_eq!(drawn(&mut app)[(0, 29)].fg, Color::Reset);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), 30, now);
        assert_eq!(drawn(&mut app)[(0, 29)].fg, faint);
    }

    #[test]
    fn the_feed_takes_no_click_or_drag_while_something_is_open_over_the_tree() {
        for keys in ["m", "?"] {
            let mut app = app_with_open_feed(12);
            press(&mut app, keys, &test_fs::fixture_fs());
            drawn(&mut app);
            let now = test_fs::now();

            for row in [FIRST_LINE, RULE] {
                mouse(&mut app, MouseEventKind::Moved, row, now);
                assert_eq!(app.hovered_feed_line(), None, "{keys}");
                assert!(!app.is_feed_rule_lit(), "{keys}");
            }

            mouse(&mut app, MouseEventKind::ScrollUp, FIRST_LINE, now);
            // On an item of the sheet, which closes it.
            click(&mut app, FIRST_LINE, now);
            press(&mut app, keys, &test_fs::fixture_fs());
            mouse(&mut app, MouseEventKind::Down(MouseButton::Left), RULE, now);
            mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), 10, now);

            assert!(!app.is_feed_active(), "{keys}");
            assert_eq!((app.feed_offset(), app.feed_rows(28)), (4, 10), "{keys}");
        }
    }

    #[test]
    fn a_click_on_a_feed_line_keeps_the_typed_search_and_goes_there() {
        let mut app = app_with_open_feed(12);
        press(&mut app, "/lib", &test_fs::fixture_fs());
        drawn(&mut app);

        click(&mut app, FIRST_LINE + 2, test_fs::now());

        let prompt = app.search().prompt();
        assert_eq!((prompt.is_open(), prompt.text()), (false, "lib"));
        assert_eq!((app.is_feed_active(), app.feed_cursor()), (true, 6));
    }

    #[test]
    fn a_press_on_a_line_lights_it_and_only_a_release_there_takes_the_cursor_to_it() {
        let mut app = app_with_open_feed(12);
        let now = test_fs::now();
        let band = Color::Rgb(0x23, 0x24, 0x26);
        let is_lit = |app: &mut App| drawn(app)[(20, FIRST_LINE + 1)].bg == band;

        let rule = drawn(&mut app)[(0, RULE)].fg;

        let press = MouseEventKind::Down(MouseButton::Left);
        mouse(&mut app, press, FIRST_LINE + 1, now);
        assert!(is_lit(&mut app) && !app.is_feed_active());
        assert_eq!(drawn(&mut app)[(0, RULE)].fg, rule);

        let drag = MouseEventKind::Drag(MouseButton::Left);
        mouse(&mut app, drag, FIRST_LINE + 3, now);
        assert!(!is_lit(&mut app));
        let release = MouseEventKind::Up(MouseButton::Left);
        mouse(&mut app, release, FIRST_LINE + 3, now);
        assert!(!app.is_feed_active());
    }

    #[test]
    fn a_click_under_the_last_line_changes_nothing() {
        for count in [0, 2] {
            let mut app = app_with_open_feed(count);

            click(&mut app, FIRST_LINE + 5, test_fs::now());

            assert!(!app.is_feed_active(), "{count} lines");
            assert_eq!(app.cursor(), 0);
        }
    }
}
