//! The live activity on the tree: rows the agent is touching shimmer, folders open to them, and
//! folders activity opened close again.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsStr;
use std::num::NonZeroU64;
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agent_filetree::config::Section;
use agent_filetree::keymap::Action;
use agent_filetree::theme;
use agent_filetree::theme::shimmer::{AFTERGLOW, COOLING_FRAME, Motion};
use agent_filetree::tree::{Fs, NodeId, Row};
use agent_filetree_core::{Family, LIT_FOR, Touch};
use serde::Deserialize;

use super::corner::next_count;
use super::row_lines::LineAt;
use super::{App, Cause, Flow, Notice, ShownTouches, epoch_millis};

/// `[shimmer]`: whether rows the agent touches shimmer, whether a changed file's row moves, whether
/// a row's menu grows open, whether the tree glides to where a jump or the agent's work takes it,
/// whether a fast scroll slows to its rest, whether a folder's rows come out of it, and whether the
/// tree's rows fade in on a new root.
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

/// `touch`'s shimmer at `now`, in the colour of the badge its call leaves.
pub fn shimmer_of(touch: &Touch, now: SystemTime) -> theme::shimmer::Shimmer {
    theme::shimmer::Shimmer {
        colour: theme::call_color(touch.badge),
        age: age_at(touch.at, now),
        ran: Duration::from_millis(touch.ended_at().saturating_sub(touch.at)),
        motion: Motion::Cross,
        waits: Duration::ZERO,
    }
}

/// The most cells an icon and `name` can take: no name takes more cells than bytes.
pub(super) fn widest_name(name: &OsStr) -> u16 {
    u16::try_from(name.len())
        .unwrap_or(u16::MAX)
        .saturating_add(theme::ICON_WIDTH)
}

/// How long after its call ends a touch can still open the folders above its file.
const FOLLOW_FOR: Duration = Duration::from_secs(3);

/// The store must hold an ended touch for as long as its light can glow.
const _: () = assert!(
    LIT_FOR.as_millis()
        >= FOLLOW_FOR.as_millis() + theme::LIGHT_WAITS.as_millis() + AFTERGLOW.as_millis()
);

/// The longest any light can outlast its call: it may first wait for its row to come, for a
/// commit's light to reach it, or for the lights before it there.
fn longest_light() -> Duration {
    let waits = theme::CASCADE_SPREAD.max(theme::LIGHT_WAITS);

    FOLLOW_FOR + waits + theme::shimmer::longest_light()
}

/// Whether `touch` can still open folders and set its row in motion at `now`.
pub(super) fn is_followed(touch: &Touch, now: SystemTime) -> bool {
    !due_in(touch.ended_at(), FOLLOW_FOR, now).is_zero()
}

/// How long from `now` until `delay` past `at`, an epoch-milliseconds stamp; zero once that
/// has passed.
pub(super) fn due_in(at: u64, delay: Duration, now: SystemTime) -> Duration {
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

/// What the live activity remembers between frames.
#[derive(Debug)]
pub(super) struct ShimmerState {
    /// Each recent path revealed, with the `at` of the touch that revealed it; dropped once
    /// `FOLLOW_FOR` passes, or when the tree moves to the agent's directory. One whose row has yet
    /// to come is not in it.
    pub(super) revealed: HashMap<PathBuf, u64>,
    /// `Some` while auto-collapse is on: each folder activity opened, with the `at` of the
    /// last touch revealed below it, which times its close once the shown family no longer
    /// holds that touch. Starts from `[auto_collapse] enabled`.
    collapsing: Option<HashMap<PathBuf, u64>>,
}

impl ShimmerState {
    pub(super) fn new(auto_collapse: bool) -> Self {
        Self {
            revealed: HashMap::new(),
            collapsing: auto_collapse.then(HashMap::new),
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
    /// waits, or while the tree shows only touched files, whose folders stay as they are.
    pub(super) fn next_collapse(&self, now: SystemTime) -> Option<Duration> {
        if self.is_touched_only() {
            return None;
        }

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

    /// Closes each folder activity opened `delay_seconds` after the last call below it ends, and
    /// forgets it. One holding the cursor is the user's now, so it is only forgotten.
    fn collapse_due(&mut self, now: SystemTime) {
        if self.is_touched_only() {
            return;
        }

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

        let cursor = self.row_or_folder_path(self.cursor());

        for folder in due {
            if is_inside(cursor.as_deref(), &folder) {
                continue;
            }
            if let Some(id) = self.tree.find(&folder) {
                self.tree.collapse(id);
            }
        }

        self.refresh_rows(Cause::Agent);
    }

    /// The folders between the root and `path`, as absolute paths, that are collapsed or not
    /// loaded.
    pub(super) fn closed_ancestors(&self, path: &Path) -> Vec<PathBuf> {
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

    /// Brings the tree up to `now` before a frame: cuts one that shows only touched files to those
    /// touched by now, reveals the files the user's newest prompt named and those the agent
    /// touches, closes each folder that activity opened `delay_seconds` after the last call below it
    /// ends, and scrolls to the agent's work.
    pub fn advance(&mut self, now: SystemTime, fs: &impl Fs) {
        self.end_hover(now);
        // First, because each step below asks what git ignores.
        self.note_ignored(fs);
        self.cut_to_touched(fs);
        self.reveal_prompted(now, fs);
        self.light_on_disk(now, fs);
        self.follow_agent(now, fs);
        self.collapse_due(now);
        // Before the lights, which start only on rows in view.
        self.scroll_to_work(now);
        self.note_cascades(now);
        self.note_tallies(now);
        self.note_shift(now);
        self.note_named(now);
        // Last, because it measures how far the steps above moved the view.
        self.glide(now);
        self.unfold(now);
    }

    /// The shown family's touches under the root that reveal their file and whose calls run at
    /// `now` or ended within `FOLLOW_FOR` of it, oldest first, whether or not the shimmer draws,
    /// less those `[activity]` hides.
    fn recent(&self, now: SystemTime) -> Vec<(PathBuf, u64)> {
        let Some(touches) = self.shown_touches() else {
            return Vec::new();
        };

        let mut recent: Vec<_> = in_root(touches.rows, self.root())
            .filter(|(_, row)| row.iter().any(|touch| is_followed(touch, now)))
            .filter_map(|(path, row)| {
                let shown = row
                    .iter()
                    .filter(|touch| touches.shows(touch) && touch.reveals);
                let newest = shown.max_by_key(|touch| touch.at)?;
                (is_followed(newest, now) && !touches.leaves_out(path))
                    .then(|| (path.clone(), newest.at))
            })
            .collect();

        recent.sort_by_key(|&(_, at)| at);

        recent
    }

    // ponytail: the frames for a cut name run on for as long as the whole one would take; time the
    // drawn row if those matter.
    /// Whether a touch's light moves on a row on screen at `now`, or is about to.
    pub(super) fn any_moving(&self, now: SystemTime) -> bool {
        self.any_light(now, |light, width| {
            light.is_none_or(|light| light.is_moving(width))
        })
    }

    /// How long until the rows on screen that only cool draw again; `None` while none does, or while
    /// a light's own frames show it.
    pub(super) fn next_cooling(&self, now: SystemTime) -> Option<Duration> {
        let is_cooling = self.any_light(now, |light, width| {
            light.is_some_and(|light| light.is_lit(width) && !light.is_moving(width))
        });

        (is_cooling && !self.any_moving(now)).then_some(COOLING_FRAME)
    }

    /// Whether a touch has a light at `now` on a row on screen that `does` something, given how many
    /// cells the row's icon and name take; `None` is a light that has yet to start.
    pub(super) fn any_light(
        &self,
        now: SystemTime,
        does: impl Fn(Option<theme::shimmer::Shimmer>, u16) -> bool,
    ) -> bool {
        if !self.is_shimmer_on() || self.is_tree_covered() {
            return false;
        }
        let Some(touches) = self.shown_touches() else {
            return false;
        };
        if late_touches(&touches, self.root(), now).next().is_none() {
            return false;
        }

        self.rows_on_screen().any(|row| {
            let path = self.tree.path(row.id);
            let width = widest_name(&self.tree.row_name(row));
            touches.on_row(row, &path).any(|(_, touch)| {
                let shimmer = self.cascades.shimmer(touch, &path, now);
                does(shimmer, width) && touches.is_lighting(touch)
            })
        })
    }

    /// The tree's rows that its scroll and height leave on screen.
    pub(super) fn rows_on_screen(&self) -> impl Iterator<Item = &Row> {
        self.row_indexes_on_screen()
            .filter_map(|row| self.rows.get(row))
    }

    pub(super) fn row_indexes_on_screen(&self) -> impl Iterator<Item = usize> {
        let lines = self.tree_lines();
        let shown = self.view.offset()..self.view.offset() + self.view.height().get();
        shown.filter_map(move |line| match lines.at(line)? {
            LineAt::Row(row) => Some(row),
            LineAt::Block(_) => None,
        })
    }

    /// Whether a file waits for the folders above it to open at `now`.
    pub(super) fn has_unrevealed(&self, now: SystemTime) -> bool {
        self.recent(now)
            .iter()
            .any(|(path, at)| self.shimmer.revealed.get(path) != Some(at) && !self.lacks_row(path))
    }

    /// Reveals each file whose touch [reveals it](Touch::reveals), until `FOLLOW_FOR` after the call
    /// ends and unless already revealed for that touch, keeping the cursor on its node.
    pub(super) fn reveal_recent(&mut self, now: SystemTime, fs: &impl Fs) {
        let revealed = std::mem::take(&mut self.shimmer.revealed);
        let is_revealed = |(path, at): &(PathBuf, u64)| revealed.get(path) == Some(at);
        let recent = self.recent(now);
        if recent.len() == revealed.len() && recent.iter().all(is_revealed) {
            self.shimmer.revealed = revealed;
            return;
        }

        let mut has_opened = false;
        for (path, at) in recent.iter().filter(|file| !is_revealed(file)) {
            has_opened |= self.open_above(path, *at, fs);
        }
        if has_opened {
            self.refresh_rows(Cause::Agent);
        }

        self.shimmer.revealed = recent
            .into_iter()
            .filter(|file| is_revealed(file) || !self.lacks_row(&file.0))
            .collect();
    }

    /// Whether the open folders above `path` show neither the file nor, once it is deleted, the
    /// row that stands for it.
    pub(super) fn lacks_row(&self, path: &Path) -> bool {
        self.tree.lacks(path) && self.row_of(path).is_none()
    }

    /// Opens the folders above `path`, which a call touched at `at`, to that file alone, keeping the
    /// cursor on its node, and records them while auto-collapse is on.
    pub(super) fn reveal_touched(&mut self, path: &Path, at: u64, fs: &impl Fs) {
        if self.open_above(path, at, fs) {
            self.refresh_rows(Cause::Agent);
        }
    }

    /// [`Self::reveal_touched`] for one of many files: returns whether the rows need a refresh,
    /// which walks the whole tree, instead of making it.
    fn open_above(&mut self, path: &Path, at: u64, fs: &impl Fs) -> bool {
        if self.tree.cuts(path) {
            return false;
        }

        let closed = self.closed_ancestors(path);
        let opens = !self.tree.shows(path) && !self.tree.lacks(path);
        if opens && let Err(error) = self.tree.sift(path, fs) {
            tracing::warn!(path = %path.display(), %error, "revealing a touched file failed");
        }

        self.note_opened(path, closed, at);

        opens
    }

    /// Records the `closed` folders the reveal of `path` opened, and stamps every folder
    /// activity opened above `path` with `at`, while auto-collapse is on.
    fn note_opened(&mut self, path: &Path, closed: Vec<PathBuf>, at: u64) {
        if self.is_touched_only() {
            return;
        }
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

    /// Whether `[shimmer]` is on; see [`Shimmer`].
    pub fn is_shimmer_on(&self) -> bool {
        self.sections.shimmer.enabled
    }

    /// How long until the seconds, or the minutes, a row counts for a running call go up; `None`
    /// while none runs, or while the shimmer's own frames keep the count.
    pub(super) fn next_running_count(&self, now: SystemTime) -> Option<Duration> {
        self.shown_touches()
            .filter(|_| !self.is_shimmer_on())?
            .within(self.root())
            .map(|(_, touch)| touch)
            .filter(|touch| touch.is_running(epoch_millis(now)))
            .map(|touch| next_count(age_at(touch.at, now)))
            .min()
    }
}

/// Whether `path` is below `folder`.
fn is_inside(path: Option<&Path>, folder: &Path) -> bool {
    path.is_some_and(|path| path != folder && path.starts_with(folder))
}

// ponytail: scans the shown family's touches under the root each turn of the loop; keep a
// newest-touch time in the store if a family's touched files ever make that slow.
/// Those of `touches` under `root` late enough that their light can still be on at `now`. Told by
/// their ends alone, so the thousands of old ones in a long session cost a frame next to nothing.
pub(super) fn late_touches<'a>(
    touches: &'a ShownTouches<'a>,
    root: &'a Path,
    now: SystemTime,
) -> impl Iterator<Item = (&'a PathBuf, &'a Touch)> {
    let oldest = epoch_millis(now - longest_light());

    in_root(touches.rows, root)
        .flat_map(|(path, row)| row.iter().map(move |touch| (path, touch)))
        .filter(move |(_, touch)| touch.ended_at() >= oldest)
}

/// The `touches` under `root`, which sort together.
pub(super) fn in_root<'a>(
    touches: &'a BTreeMap<PathBuf, Vec<Touch>>,
    root: &Path,
) -> impl Iterator<Item = (&'a PathBuf, &'a Vec<Touch>)> + use<'a> {
    // No name sorts between the root's own and this one, so it bounds them without comparing each
    // path to the root, which every frame would do for every file of a long session.
    let after = root.file_name().map(|name| {
        let mut after = name.to_owned();
        after.push("\0");
        root.with_file_name(after)
    });
    let end = after.as_deref().map_or(Bound::Unbounded, Bound::Excluded);

    touches.range::<Path, _>((Bound::Included(root), end))
}

#[cfg(test)]
pub(super) mod tests {
    use std::num::NonZeroU64;
    use std::path::Path;

    use agent_filetree::config::Config;
    use agent_filetree::follow::{Followed, SessionIds, Target};
    use agent_filetree::rex::Visibility;
    use agent_filetree::tree::GitStatus;
    use agent_filetree_core::{Activity, GitAction, Kind, Phase, RUN_CAP};
    use crossterm::event::Event;

    use super::*;

    use crate::app::hands::tests::{creation_of, fs_with, rescan};
    use crate::app::tests::{feed, relative_cursor_path};
    use crate::app::{AppEvent, flow_for_event, flow_for_input};
    use crate::test_fs::{self, MemFs, NOW_MS, ROOT, fs_ignoring_docs};

    fn app() -> App {
        app_with_config("")
    }

    /// An app tall enough to show every row, since only a row on screen animates.
    fn app_with_config(config: &str) -> App {
        let mut app = crate::app::tests::app_with_config(config);
        app.set_viewport(20);
        app
    }

    fn read(at: u64) -> Activity {
        Activity {
            tool: "read".into(),
            paths: vec![Path::new(ROOT).join("README.md")],
            at,
            ..test_fs::activity(&format!("call_{at}"), Kind::Read, Phase::Succeeded)
        }
    }

    /// Follows session `ses_a` at the root, then applies `activity`.
    pub(in crate::app) fn touch(app: &mut App, activity: Activity) {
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

    /// Applies `activity` of a session already followed.
    pub(in crate::app) fn hear(app: &mut App, activity: Activity) {
        flow_for_event(
            app,
            AppEvent::Followed(Followed::Activity(vec![activity])),
            &test_fs::fixture_fs(),
        );
    }

    #[test]
    fn a_call_animates_until_its_light_is_out_and_the_name_at_rest() {
        let now = test_fs::now();
        let mut ended = app();
        touch(&mut ended, started_edit_of("README.md", NOW_MS));
        touch(&mut ended, ended_edit_of("README.md", NOW_MS + 4_000));

        assert!(ended.is_animating(now + Duration::from_millis(4_740)));
        assert!(!ended.is_animating(now + Duration::from_millis(4_760)));

        let mut running = app();
        touch(&mut running, started_edit_of("README.md", NOW_MS));

        assert!(running.is_animating(now + secs(60)));
    }

    #[test]
    fn a_quick_call_animates_until_its_light_has_crossed_the_name() {
        let now = test_fs::now();
        let mut app = app();
        touch(&mut app, read(NOW_MS));

        // `README.md` and its icon are 11 cells, so the light is over them for 1.28 s.
        assert!(app.is_animating(now + Duration::from_millis(1_700)));
        assert!(!app.is_animating(now + Duration::from_millis(1_740)));
    }

    #[test]
    fn a_name_that_only_cools_draws_four_frames_a_second_until_it_is_cold() {
        let now = test_fs::now();
        let mut app = app();
        touch(&mut app, read_of("README.md", NOW_MS));
        app.advance(now, &test_fs::fixture_fs());

        for (after, wake) in [
            (1_000, None),
            (2_000, Some(COOLING_FRAME)),
            (7_000, Some(COOLING_FRAME)),
            (9_000, None),
        ] {
            let at = now + Duration::from_millis(after);
            assert_eq!(app.next_cooling(at), wake, "{after}");
            assert_eq!(app.is_animating(at), after == 1_000, "{after}");
        }
    }

    #[test]
    fn a_gitignored_file_opens_folders_only_when_asked_for_and_lights_the_closed_one_otherwise() {
        let on = "[activity]\ngitignored = true\n";
        for (config, keys, shows) in [
            ("", "gg", false),
            ("", "zg", true),
            (on, "gg", true),
            (on, "zg", false),
        ] {
            let case = format!("{keys} under {config:?}");
            let fs = test_fs::fixture_fs();
            let mut app = app_with_config(config);
            app.tree
                .set_git_statuses([(PathBuf::from("docs"), GitStatus::Ignored)].into());
            feed(&mut app, keys, &fs);
            touch(&mut app, started_edit_of("docs/config.md", NOW_MS));

            app.advance(test_fs::now(), &fs);
            assert_eq!(docs_expanded(&app), shows, "{case}");
            assert!(app.is_animating(test_fs::now()), "{case}");
            touch(&mut app, ended_edit_of("docs/config.md", NOW_MS));
            assert_eq!(
                app.shown_badges().unwrap().len(),
                usize::from(shows),
                "{case}"
            );

            feed(&mut app, "f", &fs);
            app.advance(test_fs::now(), &fs);
            let has_file = app.notice() != Some(Notice::NoAgentFile);
            assert_eq!(has_file, shows, "{case}");
        }
    }

    #[test]
    fn a_call_in_a_folder_git_has_yet_to_see_opens_it_only_when_no_rule_ignores_it() {
        for (fs, shows) in [(fs_ignoring_docs(), false), (test_fs::fixture_fs(), true)] {
            let mut app = app();
            touch(&mut app, started_edit_of("docs/config.md", NOW_MS));

            app.advance(test_fs::now(), &fs);

            assert_eq!(docs_expanded(&app), shows);
            assert!(app.is_animating(test_fs::now()));
        }
    }

    #[test]
    fn showing_only_touched_files_leaves_out_one_in_a_folder_git_has_yet_to_see() {
        let fs = fs_ignoring_docs();
        let mut app = app();
        feed(&mut app, "T", &fs);
        touch(&mut app, started_edit_of("docs/config.md", NOW_MS));

        app.advance(test_fs::now(), &fs);

        assert_eq!(row_of(&app, "docs/config.md"), None);
    }

    #[test]
    fn what_git_ignores_in_a_closed_folder_that_it_does_not_ignore_lights_nothing() {
        let fs = test_fs::fixture_fs();
        for (ignored, lights) in [("crates/core", false), ("crates", true)] {
            let mut app = app();
            app.tree.collapse_all();
            app.tree
                .set_git_statuses([(PathBuf::from(ignored), GitStatus::Ignored)].into());
            app.refresh_rows(Cause::Agent);
            touch(&mut app, started_edit_of("crates/core/lib.rs", NOW_MS));

            app.advance(test_fs::now(), &fs);

            assert_eq!(app.is_animating(test_fs::now()), lights, "{ignored}");
        }
    }

    #[test]
    fn a_search_result_that_a_rule_ignores_lights_no_folder_however_many_come_before_it() {
        let mut fs = test_fs::fixture_fs();
        fs.files
            .insert(Path::new(ROOT).join(".gitignore"), "core/\n".into());
        for before in [0, 10] {
            let mut app = app();
            app.tree.collapse_all();
            app.refresh_rows(Cause::Agent);
            let mut paths = vec![PathBuf::from("/elsewhere/a.rs"); before];
            paths.push(Path::new(ROOT).join("crates/core/lib.rs"));
            let search = Activity {
                paths,
                at: NOW_MS,
                ..test_fs::activity("search", Kind::Search, Phase::Succeeded)
            };
            touch(&mut app, search);

            app.advance(test_fs::now(), &fs);

            assert!(!app.is_animating(test_fs::now()), "after {before}");
        }
    }

    #[test]
    fn a_denied_call_never_animates() {
        let now = test_fs::now();
        let mut app = app();
        touch(
            &mut app,
            Activity {
                kind: Kind::Write,
                phase: Phase::Denied,
                ..read(NOW_MS)
            },
        );

        for ms in [0, 300, 1_000] {
            assert!(!app.is_animating(now + Duration::from_millis(ms)), "{ms}");
        }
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
    fn a_call_that_never_ends_stops_animating_after_two_minutes() {
        let mut app = app();
        touch(&mut app, started_edit_of("README.md", NOW_MS - 121_000));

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
    }

    #[test]
    fn a_pane_off_screen_turns_the_loop_only_for_events() {
        let (now, fs) = (test_fs::now(), test_fs::fixture_fs());
        let mut app = app();
        app.reread_colours_on_focus();
        let running = Activity {
            commands: vec!["cargo test".into()],
            ..started_edit_of("README.md", NOW_MS)
        };
        touch(&mut app, running);
        // A view shorter than the tree glides to where a key takes it.
        app.set_viewport(3);
        app.advance(now, &fs);
        feed(&mut app, "gg", &fs);
        app.advance(now, &fs);
        feed(&mut app, "G", &fs);
        app.advance(now, &fs);
        flow_for_input(&mut app, &Event::FocusLost, &fs);
        let turns = |app: &App| {
            [
                app.is_animating(now),
                app.is_gliding(),
                app.next_wake(now).is_some(),
                app.polls_colours(),
            ]
        };
        assert_eq!(turns(&app), [true; 4]);

        app.set_visibility(Visibility::Hidden);
        assert_eq!(turns(&app), [false; 4]);

        app.set_visibility(Visibility::Shown);
        assert_eq!(turns(&app), [true; 4]);
    }

    #[test]
    fn a_running_calls_seconds_turn_the_loop_with_the_shimmer_off() {
        let mut app = app_with_config("[shimmer]\nenabled = false\n");
        touch(&mut app, started_edit_of("README.md", NOW_MS));
        let wake_after = |app: &App, ms| {
            let now = test_fs::now() + Duration::from_millis(ms);
            app.next_wake(now).map(|wait| wait.as_millis())
        };

        assert_eq!(wake_after(&app, 14_300), Some(700));
        assert_eq!(wake_after(&app, 70_000), Some(50_000));

        hear(&mut app, ended_edit_of("README.md", NOW_MS + 71_000));
        assert_eq!(wake_after(&app, 90_000), None);
    }

    pub(in crate::app) fn read_of(file: &str, at: u64) -> Activity {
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

    /// An app whose folders were all closed until the agent read `file`.
    pub(in crate::app) fn sifted_to(file: &str, fs: &MemFs) -> App {
        let mut app = app();
        app.set_viewport(20);
        app.tree.collapse_all();
        app.refresh_rows(Cause::User(None));
        touch(&mut app, read_of(file, NOW_MS));
        app.advance(test_fs::now(), fs);
        app
    }

    /// The row for what a folder leaves out.
    pub(in crate::app) fn rest_row(app: &App) -> Option<usize> {
        app.rows().iter().position(Row::is_rest)
    }

    #[test]
    fn a_touch_opens_a_folder_to_its_own_file_and_the_next_adds_another() {
        let fs = test_fs::fixture_fs();
        let mut app = sifted_to("crates/core/lib.rs", &fs);
        assert!(row_of(&app, "crates/core/lib.rs").is_some());
        assert_eq!(row_of(&app, "crates/core/CLAUDE.md"), None);
        assert_eq!(row_of(&app, "crates/Cargo.toml"), None);

        hear(&mut app, read_of("crates/core/CLAUDE.md", NOW_MS + 10));
        app.advance(test_fs::now() + secs(1), &fs);
        assert!(row_of(&app, "crates/core/lib.rs").is_some());
        assert!(row_of(&app, "crates/core/CLAUDE.md").is_some());
    }

    #[test]
    fn a_click_opens_the_rest_of_a_folder_and_the_next_closes_it() {
        let fs = test_fs::fixture_fs();
        for clicked in ["the folder", "the rest"] {
            let mut app = sifted_to("crates/core/lib.rs", &fs);

            let row = if clicked == "the folder" {
                row_of(&app, "crates/core").unwrap()
            } else {
                rest_row(&app).unwrap()
            };
            app.flip_fold(row, &fs);
            assert!(row_of(&app, "crates/core/CLAUDE.md").is_some(), "{clicked}");
            assert!(!app.rows().iter().any(Row::is_rest), "{clicked}");

            app.flip_fold(row_of(&app, "crates/core").unwrap(), &fs);
            assert_eq!(row_of(&app, "crates/core/lib.rs"), None, "{clicked}");
        }
    }

    /// Types `keys`, which leave the shared row `crates/core` as `crates`, closed under the cursor.
    #[track_caller]
    fn assert_closes_to_crates(app: &mut App, keys: &str, fs: &MemFs) {
        feed(app, keys, fs);
        assert_eq!(relative_cursor_path(app), Path::new("crates"), "{keys}");
        assert_eq!(row_of(app, "crates/core"), None, "{keys}");
    }

    #[test]
    fn closing_a_shared_row_closes_every_folder_on_it() {
        let fs = test_fs::fixture_fs();
        // From the row as the agent left it, with its deepest folder whole, and with it closed.
        for keys in ["h", "zc", "lza", "l<CR>", "lh"] {
            let mut app = sifted_to("crates/core/lib.rs", &fs);
            app.view
                .move_to(row_of(&app, "crates/core").unwrap(), app.tree_lines());
            assert_closes_to_crates(&mut app, keys, &fs);

            feed(&mut app, "l", &fs);
            assert!(row_of(&app, "crates/Cargo.toml").is_some(), "{keys}");
            assert_eq!(row_of(&app, "crates/core/lib.rs"), None, "{keys}");
        }
    }

    #[test]
    fn a_shared_row_whose_deepest_folder_is_closed_closes_the_rest() {
        let fs = test_fs::fixture_fs();
        for keys in ["h", "zc"] {
            let mut app = sifted_to("crates/core/lib.rs", &fs);
            let core = app.tree.find(Path::new("crates/core")).unwrap();
            app.tree.collapse(core);
            app.refresh_rows(Cause::User(Some(core)));

            assert_closes_to_crates(&mut app, keys, &fs);
        }
    }

    #[test]
    fn the_cursor_stays_on_the_rest_of_a_folder_while_the_agent_adds_to_it() {
        let fs = test_fs::fixture_fs();
        let mut app = sifted_to("crates/core/lib.rs", &fs);
        app.view.move_to(rest_row(&app).unwrap(), app.tree_lines());

        app.tree.sift(Path::new("crates/Cargo.toml"), &fs).unwrap();
        app.refresh_rows(Cause::Agent);

        assert_eq!(Some(app.cursor()), rest_row(&app));
    }

    #[test]
    fn a_touch_past_follow_for_opens_no_folder_beside_the_newest() {
        let mut app = app();
        touch(&mut app, read_of("docs/config.md", NOW_MS - 3_000));
        hear(&mut app, read_of("README.md", NOW_MS));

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

        // As a click on the folder's icon does, which leaves the tree to the agent.
        app.flip_fold(row_of(&app, "docs").unwrap(), &fs);
        app.advance(test_fs::now() + Duration::from_secs(1), &fs);

        assert!(!docs_expanded(&app));
    }

    #[test]
    fn a_new_folder_opens_once_its_row_comes_for_a_file_created_in_it() {
        let files = ["one/a.rs", "two/deep/b.rs"];
        let fs = fs_with(&files);
        let mut app = app();
        app.set_viewport(20);
        touch(&mut app, creation_of(&files, Phase::Started, NOW_MS));
        app.advance(test_fs::now(), &test_fs::fixture_fs());
        hear(
            &mut app,
            creation_of(&files, Phase::Succeeded, NOW_MS + 60_000),
        );

        rescan(&mut app, &fs, 60_250);
        for file in files {
            assert!(row_of(&app, file).is_some(), "{file}");
        }

        // As a click on the folder's icon does, which leaves the tree to the agent.
        app.flip_fold(row_of(&app, "two/deep").unwrap(), &fs);
        app.advance(test_fs::now() + secs(61), &fs);
        assert!(!expanded(&app, "two/deep"));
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

    /// An app with `config` whose `activity` at `NOW_MS` opened `docs` before the agent went on to
    /// `README.md`.
    fn docs_opened_by(config: &str, activity: Activity) -> App {
        let mut app = app_with_config(config);
        app.set_viewport(20);
        touch(&mut app, activity);
        hear(&mut app, read_of("README.md", NOW_MS + 1));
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
        hear(&mut app, read_of("docs/config.md", NOW_MS + 8_000));
        hear(&mut app, read_of("README.md", NOW_MS + 8_001));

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

        feed(&mut app, "gg6jzczo", &fs);
        app.advance(test_fs::now() + secs(60), &fs);

        assert!(docs_expanded(&app));
    }

    #[test]
    fn a_folder_the_user_put_the_cursor_in_is_theirs() {
        let fs = test_fs::fixture_fs();
        let now = test_fs::now();
        let mut app = docs_opened_by_activity(AUTO_COLLAPSE_ON);

        feed(&mut app, "gg7j", &fs);
        app.advance(now + secs(10), &fs);

        assert!(docs_expanded(&app));
        assert_eq!(app.next_collapse(now + secs(10)), None);
    }

    #[test]
    fn an_open_peek_keeps_its_file_while_activity_lands() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        app.set_viewport(5);
        feed(&mut app, "Gl", &fs);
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
        for keys in ["gg6jzo", "zR"] {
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
    fn a_running_search_lights_its_folder_but_not_the_root() {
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
    fn a_call_of_any_kind_opens_the_folder_of_a_file_it_names() {
        let names_none = |kind| Activity {
            at: NOW_MS,
            ..test_fs::activity("call_1", kind, Phase::Started)
        };
        let names_file = |kind| Activity {
            paths: vec![Path::new(ROOT).join("docs/config.md")],
            ..names_none(kind)
        };
        let in_shell = |kind| vec![names_none(Kind::Shell), names_file(kind)];
        let commit = Activity {
            git_action: Some(GitAction::Commit),
            ..names_file(Kind::Git)
        };
        for (case, records) in [
            ("a search", vec![names_file(Kind::Search)]),
            ("a read", vec![names_file(Kind::Read)]),
            ("an edit", vec![names_file(Kind::Write)]),
            ("an unknown tool", vec![names_file(Kind::Other)]),
            ("another program", in_shell(Kind::Shell)),
            ("a shell search", in_shell(Kind::Search)),
            ("a shell read", in_shell(Kind::Read)),
            ("a commit", vec![names_none(Kind::Git), commit]),
        ] {
            for phase in [Phase::Started, Phase::Succeeded, Phase::Failed] {
                let mut app = app();
                app.set_viewport(20);
                for record in records.clone() {
                    touch(&mut app, Activity { phase, ..record });
                }

                app.advance(test_fs::now(), &test_fs::fixture_fs());

                assert!(row_of(&app, "docs/config.md").is_some(), "{case} {phase:?}");
                assert!(app.is_animating(test_fs::now()), "{case} {phase:?}");
            }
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

        feed(&mut app, "ggjzcf", &fs);
        assert!(!expanded(&app, "crates"));
        hear(&mut app, read_of("crates/core/lib.rs", NOW_MS + 60_000));
        hear(&mut app, read_of("README.md", NOW_MS + 60_001));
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
    pub(in crate::app) fn started_edit_of(file: &str, at: u64) -> Activity {
        Activity {
            tool: "edit".into(),
            paths: vec![Path::new(ROOT).join(file)],
            at,
            ..test_fs::activity("call_long", Kind::Write, Phase::Started)
        }
    }

    /// The end, at `at`, of `started_edit_of(file, _)`'s call.
    pub(in crate::app) fn ended_edit_of(file: &str, at: u64) -> Activity {
        Activity {
            phase: Phase::Succeeded,
            ..started_edit_of(file, at)
        }
    }

    #[test]
    fn only_a_call_of_a_listed_kind_opens_folders_and_animates() {
        let now = test_fs::now();
        let writes = "[activity]\nkinds = [\"write\"]\n";
        let writes_without_shimmer = format!("{writes}[shimmer]\nenabled = false\n");

        for (config, activity, opens, animates) in [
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
            app.set_viewport(20);
            touch(&mut app, activity);

            app.advance(now, &test_fs::fixture_fs());

            assert_eq!(docs_expanded(&app), opens, "{case}");
            assert_eq!(app.is_animating(now), animates, "{case}");
        }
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
            Some((RUN_CAP + secs(10)).saturating_sub(secs(30)))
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
        hear(&mut app, read_of("README.md", NOW_MS + 2_001));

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
    fn an_unended_call_closes_its_folder_its_delay_after_the_run_cap() {
        let fs = test_fs::fixture_fs();
        let closes = test_fs::now() + RUN_CAP + secs(10);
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
        let ses_b = test_fs::shows("ses_b", ROOT);
        flow_for_event(&mut app, AppEvent::Followed(ses_b), &fs);

        app.advance(now + Duration::from_millis(9_999), &fs);
        assert!(docs_expanded(&app));

        app.advance(now + secs(10), &fs);
        assert!(!docs_expanded(&app));
    }

    #[test]
    fn the_touches_under_a_root_are_its_own_and_those_below_it() {
        let paths = [
            "/a",
            "/a/b",
            "/a/b/c",
            "/a/b/c d/e",
            "/a/b/\u{10ffff}",
            "/a/b c",
            "/a/b-c/d",
            "/a/ba",
            "/c",
        ];
        let touches: BTreeMap<PathBuf, Vec<Touch>> = paths
            .iter()
            .map(|path| (PathBuf::from(path), Vec::new()))
            .collect();

        for root in ["/", "/a", "/a/b", "/a/b/c", "/a/b/x", "/b"] {
            let found: Vec<_> = in_root(&touches, Path::new(root))
                .map(|(path, _)| path)
                .collect();
            let below: Vec<_> = touches
                .keys()
                .filter(|path| path.starts_with(root))
                .collect();
            assert_eq!(found, below, "{root}");
        }
    }
}
