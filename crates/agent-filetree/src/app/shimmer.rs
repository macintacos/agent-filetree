//! The live activity on the tree: rows the agent is touching shimmer, reveal and scroll into
//! view, and folders activity opened close again.

use std::collections::{BTreeMap, HashMap};
use std::num::NonZeroU64;
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agent_filetree::config::Section;
use agent_filetree::keymap::Action;
use agent_filetree::theme;
use agent_filetree::tree::{Fs, NodeId};
use agent_filetree_core::{Family, Touch};
use crossterm::event::{Event, KeyEventKind, MouseEventKind};
use ratatui::style::Color;
use serde::Deserialize;

use super::{App, Flow, Notice, ShownTouches};

/// `[shimmer]`: whether rows the agent touches shimmer.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Shimmer {
    pub enabled: bool,
}

impl Default for Shimmer {
    fn default() -> Self {
        Self { enabled: true }
    }
}

impl Section for Shimmer {
    const NAME: &'static str = "shimmer";
}

/// `[auto_collapse]`: whether folders that activity opened close again, and after how long.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct AutoCollapse {
    pub enabled: bool,
    pub delay_seconds: NonZeroU64,
}

impl Default for AutoCollapse {
    fn default() -> Self {
        Self {
            enabled: false,
            delay_seconds: const { NonZeroU64::new(10).expect("10 is nonzero") },
        }
    }
}

impl Section for AutoCollapse {
    const NAME: &'static str = "auto_collapse";
}

pub(super) const TOGGLE_AUTO_COLLAPSE: Action = Action {
    name: "toggle_auto_collapse",
    default_keys: &["zA"],
    group: "Folds",
    description: "toggle auto-collapse",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&TOGGLE_AUTO_COLLAPSE];

/// Performs `action` when it is this module's: flips auto-collapse, forgetting the folders
/// activity opened so far, and says which way in the footer.
pub(super) fn perform(app: &mut App, action: &Action) -> Option<Flow> {
    if action != &TOGGLE_AUTO_COLLAPSE {
        return None;
    }
    let on = app.shimmer.collapsing.is_none();
    app.shimmer.collapsing = on.then(HashMap::new);

    app.notice = Some(Notice::AutoCollapse(on));

    Some(Flow::Redraw)
}

/// How long ago `at`, in epoch milliseconds, was at `now`; zero for a later stamp.
pub(super) fn age_at(at: u64, now: SystemTime) -> Duration {
    now.duration_since(UNIX_EPOCH + Duration::from_millis(at))
        .unwrap_or_default()
}

/// `touch`'s ripple at `now`, coloured by the badge its call leaves and handing back to
/// `rest`.
pub fn ripple_of(touch: &Touch, now: SystemTime, rest: Option<Color>) -> theme::Ripple {
    theme::Ripple {
        colour: theme::ripple_color(touch.badge),
        age: age_at(touch.at, now),
        ran: Duration::from_millis(touch.ended_at().saturating_sub(touch.at)),
        rest,
    }
}

/// How long from its start a touch is revealed and its row followed, however long its call
/// runs.
const FOLLOW_FOR: Duration = Duration::from_secs(3);

/// Whether a touch at `at` is still revealed and followed at `now`.
fn is_followed(at: u64, now: SystemTime) -> bool {
    age_at(at, now) < FOLLOW_FOR
}

/// How long from `now` until `delay` past `at`, an epoch-milliseconds stamp; zero once that
/// has passed.
fn due_in(at: u64, delay: Duration, now: SystemTime) -> Duration {
    Duration::from_millis(at)
        .saturating_add(delay)
        .saturating_sub(now.duration_since(UNIX_EPOCH).unwrap_or_default())
}

// ponytail: scans the shown family's touches below every opened folder each turn of the loop;
// keep each folder's latest end in `collapsing`, updated as records apply, if that grows slow.
/// When the last call below `folder` ends, in epoch milliseconds: the latest
/// [`Touch::ended_at`] among `family`'s touches below it, or `last_touch` when none ends later.
fn last_end_below(family: Option<&Family>, folder: &Path, last_touch: u64) -> u64 {
    family
        .into_iter()
        .flat_map(|family| in_root(&family.touches, folder))
        .flat_map(|(_, row)| row)
        .map(Touch::ended_at)
        .fold(last_touch, u64::max)
}

/// How long after a key press, a click or a prompt's reveal the tree leaves the view where the
/// user put it and keeps its root.
const HANDS_OFF: Duration = Duration::from_secs(5);

/// What the live activity remembers between frames.
#[derive(Debug)]
pub(super) struct ShimmerState {
    /// Each recent path revealed, with the `at` of the touch that revealed it; dropped once
    /// `FOLLOW_FOR` passes, or when the tree moves to the agent's directory.
    pub(super) revealed: HashMap<PathBuf, u64>,
    /// The last key press, click, drag or wheel turn, or the last prompt's reveal, which counts
    /// as one.
    last_input: Option<SystemTime>,
    /// `Some` while auto-collapse is on: each folder activity opened, with the `at` of the
    /// last touch revealed below it, which times its close once the shown family no longer
    /// holds that touch. Starts from `[auto_collapse] enabled`.
    collapsing: Option<HashMap<PathBuf, u64>>,
    /// Whether `follow` moved the cursor since `last_input`.
    cursor_followed: bool,
}

impl ShimmerState {
    pub(super) fn new(auto_collapse: bool) -> Self {
        Self {
            revealed: HashMap::new(),
            last_input: None,
            collapsing: auto_collapse.then(HashMap::new),
            cursor_followed: false,
        }
    }
}

impl App {
    pub fn is_auto_collapse_on(&self) -> bool {
        self.shimmer.collapsing.is_some()
    }

    /// Whether activity opened `folder` and auto-collapse has yet to close it.
    pub(super) fn is_collapsing(&self, folder: &Path) -> bool {
        self.shimmer
            .collapsing
            .as_ref()
            .is_some_and(|opened| opened.contains_key(folder))
    }

    /// A fold the user changed is theirs: auto-collapse forgets it.
    pub(super) fn claim_fold(&mut self, id: NodeId) {
        let path = self.tree.path(id);
        if let Some(opened) = &mut self.shimmer.collapsing {
            opened.remove(&path);
        }
    }

    /// Every fold is the user's now: auto-collapse forgets every folder activity opened.
    pub(super) fn claim_all_folds(&mut self) {
        if let Some(opened) = &mut self.shimmer.collapsing {
            opened.clear();
        }
    }

    /// How long until the next folder that activity opened is due to close; `None` while none
    /// waits.
    pub(super) fn next_collapse(&self, now: SystemTime) -> Option<Duration> {
        let delay = self.collapse_delay();
        let family = self.shown_family();
        self.shimmer
            .collapsing
            .iter()
            .flatten()
            .map(|(folder, &last_touch)| {
                due_in(last_end_below(family, folder, last_touch), delay, now)
            })
            .min()
    }

    fn collapse_delay(&self) -> Duration {
        Duration::from_secs(self.sections.auto_collapse.delay_seconds.get())
    }

    /// Closes each folder activity opened `delay_seconds` after the last call below it ends,
    /// and forgets it, except one holding the cursor, which it only forgets.
    fn collapse_due(&mut self, now: SystemTime) {
        let delay = self.collapse_delay();
        // A field borrow, so `collapsing` can borrow mutably beside it.
        let family = self.store.shown();
        let Some(opened) = &mut self.shimmer.collapsing else {
            return;
        };
        let due: Vec<PathBuf> = opened
            .extract_if(|folder, &mut last_touch| {
                due_in(last_end_below(family, folder, last_touch), delay, now).is_zero()
            })
            .map(|(folder, _)| folder)
            .collect();
        if due.is_empty() {
            return;
        }

        let keep = self.cursor_node();
        let user_cursor = keep
            .filter(|_| !self.shimmer.cursor_followed)
            .map(|id| self.tree.path(id));

        for folder in due {
            if user_cursor
                .as_ref()
                .is_some_and(|cursor| cursor != &folder && cursor.starts_with(&folder))
            {
                // The user put the cursor in it, so it is theirs now.
                continue;
            }
            if let Some(id) = self.tree.find(&folder) {
                self.tree.collapse(id);
            }
        }

        self.refresh_rows(keep);
    }

    /// The folders between the root and `path`, as absolute paths, that are collapsed or not
    /// loaded.
    fn closed_ancestors(&self, path: &Path) -> Vec<PathBuf> {
        let Ok(relative) = path.strip_prefix(self.root()) else {
            return Vec::new();
        };
        relative
            .ancestors()
            .skip(1)
            .filter(|folder| !folder.as_os_str().is_empty())
            .filter(|folder| {
                self.tree
                    .find(folder)
                    .is_none_or(|id| !self.tree.node(id).is_expanded())
            })
            .map(|folder| self.root().join(folder))
            .collect()
    }

    /// Records `input` at `now` when it is a key press or a mouse event other than a move.
    pub fn note_input(&mut self, input: &Event, now: SystemTime) {
        let is_input = match input {
            Event::Key(key) => key.kind == KeyEventKind::Press,
            Event::Mouse(mouse) => mouse.kind != MouseEventKind::Moved,
            _ => false,
        };
        if let Event::Mouse(_) = input {
            self.note_mouse(now);
        }
        if is_input {
            self.note_user_move(now);
        }
    }

    /// Records that the user put the view where it is at `now`: activity leaves it alone for
    /// `HANDS_OFF`, and auto-collapse spares the folder the cursor is in.
    pub(super) fn note_user_move(&mut self, now: SystemTime) {
        self.shimmer.last_input = Some(now);
        self.shimmer.cursor_followed = false;
    }

    /// Brings the tree up to `now` before a frame: reveals the files the user's newest prompt
    /// named, then brings the live activity up to date. It reveals each file touched within
    /// `FOLLOW_FOR` of its start, keeping the cursor on its node, then, unless the preview
    /// shows or a key or click came within `HANDS_OFF`, scrolls the newest such row into view,
    /// which drags the cursor only as far as it must to stay on screen; and closes each folder
    /// that activity opened `delay_seconds` after the last call below it ends, unless the user
    /// put the cursor inside it.
    pub fn advance(&mut self, now: SystemTime, fs: &impl Fs) {
        self.end_hover(now);
        self.reveal_prompted(now, fs);

        let recent = self.recent(now);

        self.reveal_recent(&recent, fs);
        self.shimmer.revealed.retain(|_, at| is_followed(*at, now));

        if !self.hands_on(now) {
            self.follow(&recent);
        }

        self.collapse_due(now);
    }

    /// The shown family's touches under the root that started within `FOLLOW_FOR` of `now`,
    /// oldest first, whether or not the shimmer draws, less those `[activity] kinds` hides.
    fn recent(&self, now: SystemTime) -> Vec<(PathBuf, u64)> {
        let Some(touches) = self.shown_touches() else {
            return Vec::new();
        };
        let mut recent: Vec<_> = in_root(touches.rows, self.root())
            .filter_map(|(path, row)| {
                let shown = row.iter().filter(|touch| touches.shows(touch));
                let at = shown.map(|touch| touch.at).max()?;
                is_followed(at, now).then(|| (path.clone(), at))
            })
            .collect();

        recent.sort_by_key(|&(_, at)| at);

        recent
    }

    // ponytail: scans the shown family's touches under the root each turn of the loop; keep a
    // newest-touch time in the store if a family's touched files ever make that slow.
    // ponytail: counts a hand-back pass every ripple may not need, so the tick can run up to
    // one `RIPPLE_PASS` past a ripple; read each row's resting colour if those frames matter.
    /// Whether a shown touch under the root, other than one on the root itself, ripples at
    /// `now`.
    pub(super) fn any_lit(&self, now: SystemTime) -> bool {
        self.touches().is_some_and(|touches| {
            in_root(touches.rows, self.root())
                // The root has no row to ripple.
                .filter(|(path, _)| path.as_path() != self.root())
                .flat_map(|(_, row)| row)
                .any(|touch| touches.shows(touch) && ripple_of(touch, now, None).is_lit())
        })
    }

    /// Reveals each recent touch not yet revealed at its `at`, keeping the cursor on its node,
    /// and records the folders the reveal opened while auto-collapse is on.
    fn reveal_recent(&mut self, recent: &[(PathBuf, u64)], fs: &impl Fs) {
        let keep = self.cursor_node();
        let mut tree_changed = false;

        for (path, at) in recent {
            if self.shimmer.revealed.get(path) == Some(at) {
                continue;
            }
            let closed = self.closed_ancestors(path);
            if !closed.is_empty() {
                if let Err(error) = self.tree.reveal(path, fs) {
                    tracing::warn!(path = %path.display(), %error, "revealing a touched file failed");
                }
                tree_changed = true;
            }
            self.note_opened(path, closed, *at);
            self.shimmer.revealed.insert(path.clone(), *at);
        }

        if tree_changed {
            self.refresh_rows(keep);
        }
    }

    /// Records the `closed` folders the reveal of `path` opened, and stamps every folder
    /// activity opened above `path` with `at`, while auto-collapse is on.
    fn note_opened(&mut self, path: &Path, closed: Vec<PathBuf>, at: u64) {
        let Some(opened) = &mut self.shimmer.collapsing else {
            return;
        };

        for folder in closed {
            if self
                .tree
                .find(&folder)
                .is_some_and(|id| self.tree.node(id).is_expanded())
            {
                opened.insert(folder, at);
            }
        }

        for (folder, last_touch) in opened {
            if path.starts_with(folder) {
                *last_touch = (*last_touch).max(at);
            }
        }
    }

    pub(super) fn hands_on(&self, now: SystemTime) -> bool {
        !self.hands_off_in(now).is_zero()
    }

    /// How long from `now` until `HANDS_OFF` has passed since the last input; zero once it has.
    pub(super) fn hands_off_in(&self, now: SystemTime) -> Duration {
        self.shimmer
            .last_input
            .and_then(|input| now.duration_since(input).ok())
            .map_or(Duration::ZERO, |age| HANDS_OFF.saturating_sub(age))
    }

    /// Scrolls the newest recent path that has a row into view, unless the preview shows the
    /// cursor's file.
    fn follow(&mut self, recent: &[(PathBuf, u64)]) {
        if self.is_preview_visible() {
            return;
        }
        let newest_row = recent.iter().rev().find_map(|(path, _)| {
            let id = self.tree.find(path)?;
            self.rows.iter().position(|row| row.id == id)
        });
        let Some(newest_row) = newest_row else {
            return;
        };

        let cursor_before = self.view.cursor();
        self.view.show(newest_row, self.rows.len());
        self.shimmer.cursor_followed |= self.view.cursor() != cursor_before;
    }

    /// The touches [`App::shown_touches`] gives, while the shimmer is on.
    pub fn touches(&self) -> Option<ShownTouches<'_>> {
        if !self.sections.shimmer.enabled {
            return None;
        }
        self.shown_touches()
    }
}

/// The `touches` under `root`, which sort together.
pub(super) fn in_root<'a>(
    touches: &'a BTreeMap<PathBuf, Vec<Touch>>,
    root: &Path,
) -> impl Iterator<Item = (&'a PathBuf, &'a Vec<Touch>)> {
    touches
        .range::<Path, _>((Bound::Included(root), Bound::Unbounded))
        .take_while(move |(path, _)| path.starts_with(root))
}

#[cfg(test)]
pub(super) mod tests {
    use std::num::NonZeroU64;
    use std::path::Path;

    use agent_filetree::config::Config;
    use agent_filetree::follow::{Followed, SessionIds, Target};
    use agent_filetree_core::{Activity, Kind, Phase, RIPPLE_CAP};

    use super::*;
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};

    use crate::app::tests::{app, app_with_config, feed};
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs::{self, NOW_MS, ROOT};

    fn read(at: u64) -> Activity {
        Activity {
            tool: "read".into(),
            paths: vec![Path::new(ROOT).join("README.md")],
            at,
            ..test_fs::activity(&format!("call_{at}"), Kind::Read, Phase::Succeeded)
        }
    }

    /// Follows session `ses_a` at the root, then applies `activity`.
    fn touch(app: &mut App, activity: Activity) {
        let fs = test_fs::fixture_fs();
        let target = Followed::Target(Target {
            directory: PathBuf::from(ROOT),
            session: Some(SessionIds {
                id: "ses_a".into(),
                root: "ses_a".into(),
            }),
            at: 0,
        });
        flow_for_event(app, AppEvent::Followed(target), &fs);
        flow_for_event(
            app,
            AppEvent::Followed(Followed::Activity(vec![activity])),
            &fs,
        );
    }

    #[test]
    fn a_call_animates_until_its_last_pass_and_hand_back_end() {
        let now = test_fs::now();
        let mut ended = app();
        touch(&mut ended, started_edit_of("README.md", NOW_MS));
        touch(&mut ended, ended_edit_of("README.md", NOW_MS + 4_000));

        assert!(ended.is_animating(now + Duration::from_millis(4_999)));
        assert!(!ended.is_animating(now + Duration::from_millis(5_000)));

        let mut running = app();
        touch(&mut running, started_edit_of("README.md", NOW_MS));

        assert!(running.is_animating(now + secs(60)));
    }

    #[test]
    fn nothing_animates_without_a_touch() {
        assert!(!app().is_animating(test_fs::now()));
    }

    #[test]
    fn history_never_animates() {
        let mut app = app();
        touch(&mut app, read(NOW_MS - 10_000));

        assert!(!app.is_animating(test_fs::now()));
    }

    #[test]
    fn a_touch_past_the_ripple_cap_never_animates() {
        let mut app = app();
        touch(&mut app, started_edit_of("README.md", NOW_MS - 120_000));

        assert!(!app.is_animating(test_fs::now()));
    }

    #[test]
    fn a_subagent_touch_animates() {
        let mut app = app();
        touch(
            &mut app,
            Activity {
                session_id: "ses_child".into(),
                root_session_id: "ses_a".into(),
                agent_id: Some("agent_1".into()),
                ..read(NOW_MS)
            },
        );

        assert!(app.is_animating(test_fs::now()));
    }

    #[test]
    fn another_familys_touch_does_not_animate() {
        let mut app = app();
        touch(
            &mut app,
            Activity {
                root_session_id: "ses_b".into(),
                ..read(NOW_MS)
            },
        );

        assert!(!app.is_animating(test_fs::now()));
    }

    #[test]
    fn the_shimmer_setting_off_stops_the_frames() {
        let mut app = app_with_config("[shimmer]\nenabled = false\n");
        touch(&mut app, read(NOW_MS));

        assert!(!app.is_animating(test_fs::now()));
        assert!(app.touches().is_none());
    }

    fn read_of(file: &str, at: u64) -> Activity {
        Activity {
            paths: vec![Path::new(ROOT).join(file)],
            ..read(at)
        }
    }

    fn docs_expanded(app: &App) -> bool {
        let docs = app.tree().find(&Path::new(ROOT).join("docs")).unwrap();
        app.tree().node(docs).is_expanded()
    }

    fn row_of(app: &App, file: &str) -> Option<usize> {
        let path = Path::new(ROOT).join(file);
        app.rows()
            .iter()
            .position(|row| app.tree().path(row.id) == path)
    }

    fn cursor_path(app: &App) -> PathBuf {
        app.tree().path(app.rows()[app.cursor()].id)
    }

    fn readme_shown(app: &App) -> bool {
        let row = row_of(app, "README.md").unwrap();
        (app.offset()..app.offset() + 5).contains(&row)
    }

    fn key_press() -> Event {
        Event::Key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE))
    }

    #[test]
    fn a_touch_reveals_its_file_and_keeps_the_cursor() {
        let app = docs_opened_by_activity("");

        assert!(row_of(&app, "docs/config.md").is_some());
        assert_eq!(cursor_path(&app), Path::new(ROOT).join(".git"));
    }

    #[test]
    fn a_touch_past_follow_for_reveals_nothing() {
        let mut app = app();
        touch(&mut app, read_of("docs/config.md", NOW_MS - 10_000));

        app.advance(test_fs::now(), &test_fs::fixture_fs());

        assert!(!docs_expanded(&app));
    }

    #[test]
    fn another_familys_touch_reveals_nothing() {
        let mut app = app();
        touch(
            &mut app,
            Activity {
                root_session_id: "ses_b".into(),
                ..read_of("docs/config.md", NOW_MS)
            },
        );

        app.advance(test_fs::now(), &test_fs::fixture_fs());

        assert!(!docs_expanded(&app));
    }

    #[test]
    fn a_touch_is_revealed_once() {
        let fs = test_fs::fixture_fs();
        let mut app = docs_opened_by_activity("");

        feed(&mut app, "6jzc", &fs);
        app.advance(test_fs::now() + Duration::from_secs(1), &fs);

        assert!(!docs_expanded(&app));
    }

    #[test]
    fn the_newest_touched_row_scrolls_into_view() {
        let mut app = app();
        app.set_viewport(5);
        touch(&mut app, read(NOW_MS));

        app.advance(test_fs::now(), &test_fs::fixture_fs());

        assert!(readme_shown(&app));
    }

    #[test]
    fn a_key_within_five_seconds_holds_the_view() {
        let now = test_fs::now();
        for (ago, shown) in [(1, false), (5, true)] {
            let mut app = app();
            app.set_viewport(5);
            app.note_input(&key_press(), now - Duration::from_secs(ago));
            touch(&mut app, read(NOW_MS));

            app.advance(now, &test_fs::fixture_fs());

            assert_eq!(readme_shown(&app), shown, "key {ago} s ago");
            if !shown {
                assert_eq!(app.offset(), 0);
            }
        }
    }

    #[test]
    fn a_moving_pointer_is_not_input() {
        let now = test_fs::now();
        let mut app = app();
        app.set_viewport(5);
        let moved = Event::Mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        });
        app.note_input(&moved, now - Duration::from_secs(1));
        touch(&mut app, read(NOW_MS));

        app.advance(now, &test_fs::fixture_fs());

        assert!(readme_shown(&app));
    }

    #[test]
    fn the_tree_follows_with_the_shimmer_off() {
        docs_opened_by_activity("[shimmer]\nenabled = false\n");
    }

    pub(in crate::app) const AUTO_COLLAPSE_ON: &str = "[auto_collapse]\nenabled = true\n";

    fn secs(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    fn expanded(app: &App, folder: &str) -> bool {
        let id = app.tree().find(&Path::new(ROOT).join(folder)).unwrap();
        app.tree().node(id).is_expanded()
    }

    /// An app with `config` whose `activity` at `NOW_MS` opened `docs`.
    fn docs_opened_by(config: &str, activity: Activity) -> App {
        let mut app = app_with_config(config);
        app.set_viewport(20);
        touch(&mut app, activity);
        app.advance(test_fs::now(), &test_fs::fixture_fs());
        assert!(docs_expanded(&app));
        app
    }

    /// An app with `config` showing `ses_a` at [`ROOT`], whose read at `NOW_MS` opened `docs`.
    pub(in crate::app) fn docs_opened_by_activity(config: &str) -> App {
        docs_opened_by(config, read_of("docs/config.md", NOW_MS))
    }

    #[test]
    fn a_delay_too_long_for_the_clock_never_closes_a_folder() {
        let mut app = docs_opened_by(
            "[auto_collapse]\nenabled = true\ndelay_seconds = 9223372036854775807\n",
            read_of("docs/config.md", NOW_MS),
        );

        app.advance(test_fs::now() + secs(60), &test_fs::fixture_fs());

        assert!(docs_expanded(&app));
    }

    #[test]
    fn a_folder_activity_opened_closes_after_its_delay() {
        let fs = test_fs::fixture_fs();
        let now = test_fs::now();
        let mut app = docs_opened_by_activity(AUTO_COLLAPSE_ON);

        app.advance(now + Duration::from_millis(9_999), &fs);
        assert!(docs_expanded(&app));

        app.advance(now + secs(10), &fs);
        assert!(!docs_expanded(&app));
    }

    #[test]
    fn a_later_touch_below_keeps_it_open() {
        let fs = test_fs::fixture_fs();
        let now = test_fs::now();
        let mut app = docs_opened_by_activity(AUTO_COLLAPSE_ON);
        flow_for_event(
            &mut app,
            AppEvent::Followed(Followed::Activity(vec![read_of(
                "docs/config.md",
                NOW_MS + 8_000,
            )])),
            &fs,
        );

        app.advance(now + secs(10), &fs);
        assert!(docs_expanded(&app));

        app.advance(now + secs(18), &fs);
        assert!(!docs_expanded(&app));
    }

    #[test]
    fn a_folder_the_user_opened_is_never_closed() {
        let mut app = app_with_config(AUTO_COLLAPSE_ON);
        app.set_viewport(20);
        touch(&mut app, read_of("crates/Cargo.toml", NOW_MS));

        app.advance(test_fs::now(), &test_fs::fixture_fs());
        app.advance(test_fs::now() + secs(60), &test_fs::fixture_fs());

        assert!(expanded(&app, "crates"));
    }

    #[test]
    fn a_folder_the_user_reopened_is_theirs() {
        let fs = test_fs::fixture_fs();
        let mut app = docs_opened_by_activity(AUTO_COLLAPSE_ON);

        feed(&mut app, "6jzczo", &fs);
        app.advance(test_fs::now() + secs(60), &fs);

        assert!(docs_expanded(&app));
    }

    #[test]
    fn the_cursor_inside_keeps_it_open() {
        let fs = test_fs::fixture_fs();
        let now = test_fs::now();
        let mut app = docs_opened_by_activity(AUTO_COLLAPSE_ON);

        feed(&mut app, "7j", &fs);
        app.advance(now + secs(10), &fs);

        assert!(docs_expanded(&app));
        assert_eq!(app.next_collapse(now + secs(10)), None);
    }

    #[test]
    fn follow_dragging_the_cursor_in_does_not_claim_a_folder() {
        let fs = test_fs::fixture_fs();
        let now = test_fs::now();
        let mut app = app_with_config(AUTO_COLLAPSE_ON);
        app.set_viewport(3);
        feed(&mut app, "jzcG", &fs);
        touch(&mut app, read_of("crates/core/CLAUDE.md", NOW_MS));

        app.advance(now, &fs);
        assert!(expanded(&app, "crates"));
        app.advance(now + secs(10), &fs);

        assert!(!expanded(&app, "crates"));
    }

    #[test]
    fn the_shown_preview_keeps_its_file_while_activity_lands() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        app.set_viewport(5);
        app.enter_preview();
        app.take_preview_request();
        let before = app.preview_path().map(Path::to_path_buf);
        touch(&mut app, read_of("modified.rs", NOW_MS));

        app.advance(test_fs::now(), &fs);
        app.take_preview_request();

        assert_eq!(app.preview_path().map(Path::to_path_buf), before);
    }

    #[test]
    fn a_folder_the_user_opened_again_is_theirs() {
        let fs = test_fs::fixture_fs();
        for keys in ["6jzo", "zR"] {
            let mut app = docs_opened_by_activity(AUTO_COLLAPSE_ON);

            feed(&mut app, keys, &fs);
            app.advance(test_fs::now() + secs(60), &fs);

            assert!(docs_expanded(&app), "after {keys}");
        }
    }

    #[test]
    fn closing_every_fold_claims_them_all() {
        let mut app = docs_opened_by_activity(AUTO_COLLAPSE_ON);

        feed(&mut app, "zM", &test_fs::fixture_fs());

        assert_eq!(app.next_collapse(test_fs::now()), None);
    }

    #[test]
    fn a_touch_outside_the_root_does_not_animate() {
        let mut app = app();
        touch(
            &mut app,
            Activity {
                paths: vec![PathBuf::from("/elsewhere/lib.rs")],
                ..read(NOW_MS)
            },
        );

        assert!(!app.is_animating(test_fs::now()));
    }

    #[test]
    fn a_running_search_ripples_its_folder_but_not_the_root() {
        for (folder, animates) in [
            (Path::new(ROOT).join("docs"), true),
            (PathBuf::from(ROOT), false),
        ] {
            let mut app = app();
            touch(
                &mut app,
                Activity {
                    paths: vec![folder.clone()],
                    at: NOW_MS,
                    ..test_fs::activity("call_search", Kind::Search, Phase::Started)
                },
            );

            assert_eq!(
                app.is_animating(test_fs::now()),
                animates,
                "{}",
                folder.display()
            );
        }
    }

    #[test]
    fn auto_collapse_off_leaves_it_open() {
        let now = test_fs::now();
        let mut app = docs_opened_by_activity("");

        app.advance(now + secs(60), &test_fs::fixture_fs());

        assert!(docs_expanded(&app));
        assert_eq!(app.next_collapse(now), None);
    }

    #[test]
    fn next_collapse_counts_down_to_the_delay() {
        let now = test_fs::now();
        let app = docs_opened_by_activity(AUTO_COLLAPSE_ON);

        assert_eq!(app.next_collapse(now + secs(4)), Some(secs(6)));
        assert_eq!(app.next_collapse(now + secs(12)), Some(Duration::ZERO));
    }

    #[test]
    fn toggling_on_affects_only_later_activity() {
        let fs = test_fs::fixture_fs();
        let now = test_fs::now();
        let mut app = docs_opened_by_activity("");

        feed(&mut app, "zA", &fs);
        app.advance(now + secs(60), &fs);
        assert!(docs_expanded(&app));

        feed(&mut app, "jzc", &fs);
        assert!(!expanded(&app, "crates"));
        flow_for_event(
            &mut app,
            AppEvent::Followed(Followed::Activity(vec![read_of(
                "crates/core/lib.rs",
                NOW_MS + 60_000,
            )])),
            &fs,
        );
        app.advance(now + secs(60), &fs);
        assert!(expanded(&app, "crates"));

        app.advance(now + secs(70), &fs);
        assert!(!expanded(&app, "crates"));
    }

    #[test]
    fn reads_the_auto_collapse_section() {
        assert_eq!(
            Config::new("[auto_collapse]\nenabled = true\ndelay_seconds = 3\n")
                .section::<AutoCollapse>()
                .unwrap(),
            AutoCollapse {
                enabled: true,
                delay_seconds: NonZeroU64::new(3).unwrap()
            }
        );
        let error = Config::new("[auto_collapse]\ndelay_seconds = 0\n")
            .section::<AutoCollapse>()
            .unwrap_err()
            .to_string();
        assert!(error.contains("line 2"), "{error}");
    }

    #[test]
    fn reads_the_shimmer_section() {
        assert_eq!(
            Config::new("[shimmer]\nenabled = false\n")
                .section::<Shimmer>()
                .unwrap(),
            Shimmer { enabled: false }
        );
        let error = Config::new("[shimmer]\nenabled = \"yes\"\n")
            .section::<Shimmer>()
            .unwrap_err()
            .to_string();
        assert!(error.contains("line 2"), "{error}");
    }

    /// An edit `call_long` of `file`, starting at `at`, that has not ended.
    fn started_edit_of(file: &str, at: u64) -> Activity {
        Activity {
            tool: "edit".into(),
            paths: vec![Path::new(ROOT).join(file)],
            at,
            ..test_fs::activity("call_long", Kind::Write, Phase::Started)
        }
    }

    /// The end, at `at`, of `started_edit_of(file, _)`'s call.
    fn ended_edit_of(file: &str, at: u64) -> Activity {
        Activity {
            phase: Phase::Succeeded,
            ..started_edit_of(file, at)
        }
    }

    #[test]
    fn only_a_call_of_a_listed_kind_opens_folders_scrolls_and_animates() {
        let now = test_fs::now();
        let writes = "[activity]\nkinds = [\"write\"]\n";
        let writes_without_shimmer = format!("{writes}[shimmer]\nenabled = false\n");

        for (config, activity, moves, animates) in [
            (writes, read_of("docs/config.md", NOW_MS), false, false),
            (
                &writes_without_shimmer,
                read_of("docs/config.md", NOW_MS),
                false,
                false,
            ),
            (
                writes,
                started_edit_of("docs/config.md", NOW_MS),
                true,
                true,
            ),
            (
                &writes_without_shimmer,
                started_edit_of("docs/config.md", NOW_MS),
                true,
                false,
            ),
        ] {
            let case = format!("{:?} under {config:?}", activity.kind);
            let mut app = app_with_config(config);
            app.set_viewport(5);
            touch(&mut app, activity);

            app.advance(now, &test_fs::fixture_fs());

            assert_eq!(docs_expanded(&app), moves, "{case}");
            assert_eq!(app.offset() > 0, moves, "{case}");
            assert_eq!(app.is_animating(now), animates, "{case}");
        }
    }

    #[test]
    fn a_running_call_is_followed_for_three_seconds_from_its_start() {
        for (after, shown) in [(Duration::from_millis(2_999), true), (secs(3), false)] {
            let mut app = app();
            app.set_viewport(5);
            touch(&mut app, started_edit_of("README.md", NOW_MS));

            app.advance(test_fs::now() + after, &test_fs::fixture_fs());

            assert_eq!(readme_shown(&app), shown, "{after:?} after it started");
        }
    }

    #[test]
    fn scrolling_away_from_a_running_call_holds_once_the_hands_off_ends() {
        let fs = test_fs::fixture_fs();
        let now = test_fs::now();
        let mut app = app();
        app.set_viewport(5);
        touch(&mut app, started_edit_of("README.md", NOW_MS));
        app.advance(now, &fs);
        assert!(readme_shown(&app));

        app.note_input(&key_press(), now + secs(1));
        feed(&mut app, "gg", &fs);
        app.advance(now + secs(7), &fs);

        assert_eq!(app.offset(), 0);
    }

    #[test]
    fn a_folder_stays_open_while_a_call_below_it_runs() {
        let fs = test_fs::fixture_fs();
        let now = test_fs::now();
        let mut app = docs_opened_by(AUTO_COLLAPSE_ON, started_edit_of("docs/config.md", NOW_MS));

        app.advance(now + secs(30), &fs);
        assert!(docs_expanded(&app));
        assert_eq!(
            app.next_collapse(now + secs(30)),
            Some((RIPPLE_CAP + secs(10)).saturating_sub(secs(30)))
        );

        flow_for_event(
            &mut app,
            AppEvent::Followed(Followed::Activity(vec![ended_edit_of(
                "docs/config.md",
                NOW_MS + 40_000,
            )])),
            &fs,
        );
        assert_eq!(app.next_collapse(now + secs(45)), Some(secs(5)));
        app.advance(now + Duration::from_millis(49_999), &fs);
        assert!(docs_expanded(&app));

        app.advance(now + secs(50), &fs);
        assert!(!docs_expanded(&app));
    }

    #[test]
    fn a_folder_stays_open_until_the_last_overlapping_call_below_it_ends() {
        let fs = test_fs::fixture_fs();
        let now = test_fs::now();
        let mut app = docs_opened_by(AUTO_COLLAPSE_ON, started_edit_of("docs/config.md", NOW_MS));
        let short = |phase, at| Activity {
            call_id: "call_short".into(),
            phase,
            ..started_edit_of("docs/config.md", at)
        };
        for record in [
            short(Phase::Started, NOW_MS + 1_000),
            short(Phase::Succeeded, NOW_MS + 2_000),
        ] {
            flow_for_event(
                &mut app,
                AppEvent::Followed(Followed::Activity(vec![record])),
                &fs,
            );
        }

        app.advance(now + secs(30), &fs);
        assert!(docs_expanded(&app));

        flow_for_event(
            &mut app,
            AppEvent::Followed(Followed::Activity(vec![ended_edit_of(
                "docs/config.md",
                NOW_MS + 40_000,
            )])),
            &fs,
        );
        app.advance(now + Duration::from_millis(49_999), &fs);
        assert!(docs_expanded(&app));

        app.advance(now + secs(50), &fs);
        assert!(!docs_expanded(&app));
    }

    #[test]
    fn an_unended_call_closes_its_folder_its_delay_after_the_ripple_cap() {
        let fs = test_fs::fixture_fs();
        let closes = test_fs::now() + RIPPLE_CAP + secs(10);
        let mut app = docs_opened_by(AUTO_COLLAPSE_ON, started_edit_of("docs/config.md", NOW_MS));

        app.advance(closes - Duration::from_millis(1), &fs);
        assert!(docs_expanded(&app));

        app.advance(closes, &fs);
        assert!(!docs_expanded(&app));
    }

    #[test]
    fn a_folder_whose_family_left_closes_its_delay_after_its_last_touch() {
        let fs = test_fs::fixture_fs();
        let now = test_fs::now();
        let mut app = docs_opened_by(AUTO_COLLAPSE_ON, started_edit_of("docs/config.md", NOW_MS));
        let ses_b = Followed::Target(Target {
            directory: PathBuf::from(ROOT),
            session: Some(SessionIds {
                id: "ses_b".into(),
                root: "ses_b".into(),
            }),
            at: 0,
        });
        flow_for_event(&mut app, AppEvent::Followed(ses_b), &fs);

        app.advance(now + Duration::from_millis(9_999), &fs);
        assert!(docs_expanded(&app));

        app.advance(now + secs(10), &fs);
        assert!(!docs_expanded(&app));
    }
}
