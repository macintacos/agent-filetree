//! When each light starts and what it does: each call's crosses its rows from when they show, one
//! call after another; a commit's runs down the tree, a new file's writes its name once its row
//! comes, a moved file's goes along to its new row, and a deleted file's strikes the name once its
//! row says so.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agent_filetree::git_status::LineCounts;
use agent_filetree::theme;
use agent_filetree::theme::shimmer::{Motion, Shimmer, press_starts};
use agent_filetree_core::{Activity, Badge, Touch};

use super::flight::Flight;
use super::hands::file_touches;
use super::shimmer::{age_at, is_followed, late_touches, shimmer_of, widest_name};
use super::tally::{Tallied, Tallies};
use super::{App, ShownTouches, epoch_millis};

/// How the light of each call that can still be lit goes over the rows it touches.
#[derive(Debug, Default)]
pub struct Cascades {
    /// By call, when its light starts on each row and what it does there.
    starts: HashMap<String, HashMap<PathBuf, Start>>,
    /// The calls whose commit's light has already been sent down the tree.
    landed: HashSet<String>,
    /// The last light that started on each row.
    last_lights: HashMap<PathBuf, LastLight>,
    /// The rows yet to come, each with the call that touches it.
    awaited: HashMap<(String, PathBuf), Awaited>,
    /// The last file that moved alone, until its trail is cold.
    flight: Option<Flight>,
    pub(super) tallies: Tallies,
}

/// When the light of one call starts on one row, and what it does there.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Start {
    /// How long after the call touched the row.
    delay: Duration,
    motion: Motion,
    /// How long `motion` then waits: for the rows above, the file's flight, or the edit's size.
    waits: Duration,
}

/// A call's light on one row, about to start.
#[derive(Debug)]
struct Beginning {
    call_id: String,
    path: PathBuf,
    /// When the call touched the row, in epoch milliseconds.
    touched_at: u64,
    start: Start,
}

/// The light that started last on a row.
#[derive(Debug)]
struct LastLight {
    call_id: String,
    begins: SystemTime,
}

/// A row that a call touched before it showed.
#[derive(Debug, Clone, Copy)]
struct Awaited {
    /// When the call touched it.
    at: u64,
    /// What the light does once it shows.
    motion: Motion,
}

/// A row whose light starts in this frame.
#[derive(Debug)]
pub(super) struct Starting {
    pub(super) call_id: String,
    pub(super) path: PathBuf,
    pub(super) row: usize,
    /// When the call touched it.
    at: u64,
    delay: Duration,
    motion: Motion,
}

impl Start {
    /// When it does what it does, for a call that touched the row at `at`.
    fn begins(&self, at: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_millis(at) + self.delay + self.waits
    }
}

impl Cascades {
    /// The light of `touch` on the row at `path` at `now`; `None` until it starts.
    pub fn shimmer(&self, touch: &Touch, path: &Path, now: SystemTime) -> Option<Shimmer> {
        let start = self.start(&touch.call_id, path);
        let shimmer = shimmer_of(touch, now).after(start.delay)?;

        Some(Shimmer {
            motion: start.motion,
            waits: start.waits,
            ..shimmer
        })
    }

    /// What the row at `path`, which counts `to`, shows at `now`; `None` while its counts are at
    /// rest.
    pub fn tally(&self, path: &Path, to: LineCounts, now: SystemTime) -> Option<Tallied> {
        self.tallies.at(path, to, now)
    }

    /// Whether a moved file flies or counts run up at `now`.
    pub(super) fn is_running(&self, now: SystemTime) -> bool {
        let flight = self.flight.as_ref();

        self.tallies.is_counting(now) || flight.is_some_and(|flight| flight.at(now).is_some())
    }

    /// The last file that moved alone. It can be over by the frame being drawn, so check
    /// [`Flight::at`].
    pub fn flight(&self) -> Option<&Flight> {
        self.flight.as_ref()
    }

    /// When the name of the row at `path` comes whole: a new file's once `touch`'s light writes it,
    /// and a moved file's once it lands. `None` when it is there already.
    pub(super) fn name_comes(&self, touch: &Touch, path: &Path) -> Option<SystemTime> {
        let start = self.start(&touch.call_id, path);

        matches!(start.motion, Motion::Write | Motion::Land).then(|| start.begins(touch.at))
    }

    /// Has a light that crosses the row at `path` press on it as heavily as `weight`, from `now` at
    /// the soonest. A later call's light there would be lost under it, so then nothing presses.
    pub(super) fn press(&mut self, touch: &Touch, path: &Path, weight: f32, now: SystemTime) {
        let start = self.start(&touch.call_id, path);
        let last = self.last_lights.get(path);
        let is_last = last.is_none_or(|last| last.call_id == touch.call_id);
        if !is_last || !matches!(start.motion, Motion::Cross | Motion::Press(_)) {
            return;
        }

        let pressing = Start {
            motion: Motion::Press(weight),
            waits: age_at(touch.at, now).saturating_sub(start.delay),
            ..start
        };
        let rows = self.starts.entry(touch.call_id.clone()).or_default();
        rows.insert(path.to_path_buf(), pressing);
    }

    /// Starts `light`. The light before it on its row goes on crossing the name, but no longer
    /// presses it.
    fn begin(&mut self, light: Beginning) {
        let begins = light.start.begins(light.touched_at);
        let Beginning {
            call_id,
            path,
            start,
            ..
        } = light;

        let last = LastLight {
            call_id: call_id.clone(),
            begins,
        };
        let before = self.last_lights.insert(path.clone(), last);
        if let Some(before) = before.filter(|before| before.call_id != call_id)
            && let Some(rows) = self.starts.get_mut(&before.call_id)
            && let Some(earlier) = rows.get_mut(&path)
            && matches!(earlier.motion, Motion::Press(_))
            && begins < before.begins + press_starts(earlier.waits, width_of(&path))
        {
            earlier.motion = Motion::Cross;
            earlier.waits = Duration::ZERO;
        }

        self.starts.entry(call_id).or_default().insert(path, start);
    }

    pub(super) fn is_awaited(&self, path: &Path) -> bool {
        self.awaited.keys().any(|(_, awaited)| awaited == path)
    }

    fn has_start(&self, call_id: &str, path: &Path) -> bool {
        let rows = self.starts.get(call_id);
        rows.is_some_and(|rows| rows.contains_key(path))
    }

    /// When the light of `call_id` starts on the row at `path`: as it touched the row, where no
    /// frame has started it.
    fn start(&self, call_id: &str, path: &Path) -> Start {
        let rows = self.starts.get(call_id);
        rows.and_then(|rows| rows.get(path))
            .copied()
            .unwrap_or_default()
    }
}

impl App {
    pub fn cascades(&self) -> &Cascades {
        &self.cascades
    }

    /// Times the light of each commit that landed since the last frame down the rows on screen,
    /// starts the light of each row that came or was deleted and of each other call on a row on
    /// screen, and forgets each call too old to be lit. Nothing starts where nobody can see it, so
    /// a light still to come plays once the pane, or the tree under a page or a review, shows again.
    pub(super) fn note_cascades(&mut self, now: SystemTime) {
        if !self.is_shown() || self.is_tree_covered() {
            return;
        }
        let Some(touches) = self.shown_touches().filter(|_| self.is_shimmer_on()) else {
            self.cascades = Cascades::default();
            return;
        };

        // Lights outlast FOLLOW_FOR, so every followed touch is late: one pass over a long session
        // finds both.
        let late: Vec<_> = late_touches(&touches, self.root(), now).collect();
        let followed: Vec<_> = late
            .iter()
            .copied()
            .filter(|(_, touch)| touches.shows_file_touch(touch) && is_followed(touch, now))
            .collect();
        let landed: HashMap<&str, u64> = late
            .iter()
            .filter(|(_, touch)| touch.badge == Some(Badge::Committed))
            // A running commit's touch has the badge already, and keeps the time it was lit.
            .filter(|(_, touch)| !touch.is_running(epoch_millis(now)))
            .map(|(_, touch)| (touch.call_id.as_str(), touch.ended_at()))
            .filter(|(call_id, _)| !self.cascades.landed.contains(*call_id))
            .collect();
        let commit_lights: Vec<Beginning> = landed
            .iter()
            .flat_map(|(call_id, &at)| self.lights_down(call_id, at, &touches))
            .collect();
        let landed: Vec<String> = landed.into_keys().map(str::to_owned).collect();
        let late_calls: HashSet<String> = late
            .iter()
            .map(|(_, touch)| touch.call_id.clone())
            .collect();
        let starting = self.starting(&touches, &followed, now);
        let flight = self.flight_among(&starting, &followed, now);
        let starting = self.in_turn(starting);
        let awaited = self.awaited_rows(&followed);

        let cascades = &mut self.cascades;
        cascades.starts.retain(|call, _| late_calls.contains(call));
        cascades.landed.extend(landed);
        cascades.landed.retain(|call| late_calls.contains(call));
        let last = &mut cascades.last_lights;
        last.retain(|_, light| late_calls.contains(&light.call_id));
        for light in commit_lights {
            cascades.begin(light);
        }
        for mut light in starting {
            if let Some(flight) = flight.as_ref().filter(|flight| flight.to == light.path) {
                light.start.motion = Motion::Land;
                light.start.waits = flight.takes;
            }
            cascades.begin(light);
        }
        cascades.awaited = awaited;
        cascades.flight = flight.or(cascades.flight.take());
        cascades.flight.take_if(|flight| flight.at(now).is_none());

        if !late_calls.is_empty() {
            self.light_in_turn(now);
        }
    }

    /// Starts the light of each call that runs or has just ended on each row on screen where it has
    /// yet to start, after those of the calls before it there.
    fn light_in_turn(&mut self, now: SystemTime) {
        let Some(touches) = self.shown_touches() else {
            return;
        };

        let mut lights = Vec::new();
        for row in self.rows_on_screen() {
            let path = self.tree.path(row.id);
            let mut waiting: Vec<&Touch> = touches
                .on_row(row, &path)
                .filter(|(_, touch)| {
                    is_followed(touch, now) && !self.cascades.has_start(&touch.call_id, &path)
                })
                .filter(|(_, touch)| touches.is_lighting(touch))
                .map(|(_, touch)| touch)
                .collect();
            if waiting.is_empty() {
                continue;
            }
            waiting.sort_by_key(|touch| touch.at);
            let mut calls = HashSet::new();
            waiting.retain(|touch| calls.insert(touch.call_id.as_str()));

            let mut last = self
                .cascades
                .last_lights
                .get(&path)
                .map(|light| light.begins);
            for touch in waiting {
                let begins = theme::light_starts(last, now);
                last = Some(begins);
                lights.push(Beginning {
                    call_id: touch.call_id.clone(),
                    path: path.clone(),
                    touched_at: touch.at,
                    start: Start {
                        delay: age_at(touch.at, begins),
                        ..Start::default()
                    },
                });
            }
        }

        for light in lights {
            self.cascades.begin(light);
        }
    }

    /// Awaits each row that a call of `batch` touches and the tree has yet to show, so one that
    /// comes with the batch still counts as new in the next frame.
    pub(super) fn await_rows(&mut self, batch: &[Activity]) {
        let Some(newest) = batch.iter().map(|activity| activity.at).max() else {
            return;
        };
        let Some(touches) = self.shown_touches() else {
            return;
        };

        let now = UNIX_EPOCH + Duration::from_millis(newest);
        let followed: Vec<_> = file_touches(&touches, self.root())
            .filter(|(_, touch)| is_followed(touch, now))
            .collect();
        let awaited = self.awaited_rows(&followed);

        self.cascades.awaited.extend(awaited);
    }

    /// Each row that one of `followed` waits for: its file's, and those of the new folders above. A
    /// closed folder hides a file, so one waits there only when its call created it.
    fn awaited_rows(&self, followed: &[(&PathBuf, &Touch)]) -> HashMap<(String, PathBuf), Awaited> {
        followed
            .iter()
            .flat_map(|&(file, touch)| {
                let motion = match touch.badge {
                    // An edit whose row has yet to come made the file: OpenCode's write tool does
                    // not say so.
                    Some(Badge::Edited | Badge::Created) if self.can_fade() => Motion::Write,
                    _ => Motion::Cross,
                };
                let is_new = touch.badge == Some(Badge::Created);
                let is_hidden = move |path: &Path| path == file && self.row_of(path).is_none();

                file.ancestors()
                    .take_while(move |path| self.lacks_row(path) || is_new && is_hidden(path))
                    .map(move |path| {
                        let row = (touch.call_id.clone(), path.to_path_buf());
                        let at = touch.at;
                        (row, Awaited { at, motion })
                    })
            })
            .collect()
    }

    /// The awaited rows of `followed` that show at `now`, and those that say since the last frame
    /// that their file was deleted.
    fn starting(
        &self,
        touches: &ShownTouches<'_>,
        followed: &[(&PathBuf, &Touch)],
        now: SystemTime,
    ) -> Vec<Starting> {
        let followed_calls: HashSet<&str> =
            followed.iter().map(|(_, t)| t.call_id.as_str()).collect();

        let came = self
            .cascades
            .awaited
            .iter()
            .filter(|((call_id, _), _)| followed_calls.contains(call_id.as_str()))
            .map(|((call_id, path), awaited)| (call_id, path, awaited.at, awaited.motion));
        let struck = followed
            .iter()
            .filter(|_| self.can_fade())
            .filter(|(_, touch)| touch.badge == Some(Badge::Deleted))
            .filter(|(_, touch)| touches.is_lighting(touch))
            .filter(|(path, touch)| {
                self.cascades.start(&touch.call_id, path).motion != Motion::Strike
            })
            .map(|(path, touch)| (&touch.call_id, *path, touch.at, Motion::Strike));

        came.chain(struck)
            .filter_map(|(call_id, path, at, motion)| {
                let row = self.row_of(path)?;
                let is_deleted = motion == Motion::Strike;
                (self.rows[row].is_ghost() == is_deleted).then(|| Starting {
                    call_id: call_id.clone(),
                    path: path.clone(),
                    row,
                    at,
                    delay: age_at(at, now),
                    motion,
                })
            })
            .collect()
    }

    /// When each of `starting` starts: those on screen that change their names one after another
    /// down the tree, and the rest at once.
    fn in_turn(&self, starting: Vec<Starting>) -> Vec<Beginning> {
        let on_screen: HashSet<usize> = self.row_indexes_on_screen().collect();
        let mut changing: Vec<usize> = starting
            .iter()
            .filter(|starting_row| {
                starting_row.motion != Motion::Cross && on_screen.contains(&starting_row.row)
            })
            .map(|starting_row| starting_row.row)
            .collect();
        changing.sort_unstable();
        changing.dedup();
        let step = theme::stroke_step(changing.len());

        starting
            .into_iter()
            .map(|starting_row| {
                let turn = changing
                    .binary_search(&starting_row.row)
                    .unwrap_or_default();
                let start = Start {
                    delay: starting_row.delay,
                    motion: starting_row.motion,
                    waits: step * u32::try_from(turn).unwrap_or(u32::MAX),
                };
                Beginning {
                    call_id: starting_row.call_id,
                    path: starting_row.path,
                    touched_at: starting_row.at,
                    start,
                }
            })
            .collect()
    }

    /// The light of `call_id`, whose commit landed at `at`, on each row on screen that it touches:
    /// the top one's starts at once, and each other's after the one above.
    fn lights_down(&self, call_id: &str, at: u64, touches: &ShownTouches<'_>) -> Vec<Beginning> {
        let lit: Vec<(PathBuf, u64)> = self
            .rows_on_screen()
            .filter_map(|row| {
                let path = self.tree.path(row.id);
                let on_row = touches.on_row(row, &path);
                let touched_at = on_row
                    .filter(|(_, touch)| touch.call_id == call_id)
                    .map(|(_, touch)| touch.at)
                    .max()?;
                Some((path, touched_at))
            })
            .collect();

        let landed_at = UNIX_EPOCH + Duration::from_millis(at);
        let step = theme::cascade_step(lit.len());

        (0..)
            .zip(lit)
            .map(|(index, (path, touched_at))| Beginning {
                call_id: call_id.to_owned(),
                path,
                touched_at,
                start: Start {
                    delay: age_at(touched_at, landed_at) + step * index,
                    ..Start::default()
                },
            })
            .collect()
    }
}

/// The most cells the icon and name of the file at `path` can take.
fn width_of(path: &Path) -> u16 {
    path.file_name().map_or(theme::ICON_WIDTH, widest_name)
}

#[cfg(test)]
mod tests {
    use agent_filetree::follow::Followed;
    use agent_filetree::rex::Visibility;
    use agent_filetree::tree::{GitStatus, SortOrder, Tree};
    use agent_filetree_core::{Activity, GitAction, Kind, Phase, WriteKind};
    use ratatui::style::Modifier;

    use super::*;
    use crate::app::hands::tests::{creation_of, fs_with, rescan};
    use crate::app::preview::tests::{answer, diff_of};
    use crate::app::shimmer::tests::{hear, read_of, touch};
    use crate::app::tests::{app, app_with_tree, feed};
    use crate::app::{AppEvent, Cause, flow_for_event};
    use crate::test_fs::{self, Folders, MemFs, NOW_MS, ROOT};
    use crate::ui::tests::{render_after, van_helsing_shades};

    const CALL: &str = "call_commit";

    /// The end, at `NOW_MS`, of a commit of `files`, which is when a commit first names them.
    fn commit(files: Vec<PathBuf>) -> Activity {
        Activity {
            git_action: Some(GitAction::Commit),
            paths: files,
            at: NOW_MS,
            ..test_fs::activity(CALL, Kind::Git, Phase::Succeeded)
        }
    }

    fn at(ms: u64) -> SystemTime {
        test_fs::now() + Duration::from_millis(ms)
    }

    fn delay_ms(app: &App, path: &Path) -> u128 {
        app.cascades().start(CALL, path).delay.as_millis()
    }

    fn long_fs() -> MemFs {
        let files = (0..30).map(|i| test_fs::file(&format!("f{i:03}"), 1, 1));
        MemFs {
            dirs: [(PathBuf::from(ROOT), files.collect())].into(),
            ..MemFs::default()
        }
    }

    /// A root of thirty files, twenty of them on screen, once a commit of all thirty lands.
    fn long_commit() -> App {
        let fs = long_fs();
        let tree = Tree::new(Path::new(ROOT), SortOrder::default(), &fs).unwrap();
        let mut app = app_with_tree(tree);
        app.set_viewport(20);
        touch(&mut app, commit((0..30).map(long_file).collect()));
        app.advance(at(0), &fs);
        app
    }

    fn long_file(index: usize) -> PathBuf {
        Path::new(ROOT).join(format!("f{index:03}"))
    }

    #[test]
    fn a_commits_light_reaches_each_row_on_screen_after_the_one_above() {
        let mut app = app();
        app.set_viewport(20);
        let files = ["README.md", "docs/config.md", "AGENTS.md"];
        let files = files.map(|file| Path::new(ROOT).join(file));
        touch(&mut app, commit(files.to_vec()));

        app.advance(at(0), &test_fs::fixture_fs());

        // `docs` is closed, so its row stands for the file inside it.
        let rows = ["docs", "AGENTS.md", "README.md"];
        let delays = rows.map(|row| delay_ms(&app, &Path::new(ROOT).join(row)));
        assert_eq!(delays, [0, 120, 240]);
    }

    #[test]
    fn a_commits_light_waits_for_no_folder_that_only_holds_ignored_files_of_it() {
        let mut app = app();
        app.set_viewport(20);
        app.tree.collapse_all();
        app.tree
            .set_git_statuses([(PathBuf::from("crates/core"), GitStatus::Ignored)].into());
        app.refresh_rows(Cause::Agent);
        let root = Path::new(ROOT);
        let (ignored, readme) = (root.join("crates/core/lib.rs"), root.join("README.md"));
        touch(&mut app, commit(vec![ignored, readme.clone()]));

        app.advance(at(0), &test_fs::fixture_fs());

        assert_eq!(delay_ms(&app, &readme), 0);
    }

    #[test]
    fn the_last_row_on_screen_lights_within_1200_ms_of_the_first() {
        let app = long_commit();

        assert_eq!(delay_ms(&app, &long_file(0)), 0);
        assert_eq!(delay_ms(&app, &long_file(1)), 63);
        assert!((1_190..=1_200).contains(&delay_ms(&app, &long_file(19))));
    }

    #[test]
    fn a_commit_lights_the_rows_in_turn_after_its_call_has_already_lit_one() {
        let fs = long_fs();
        let tree = Tree::new(Path::new(ROOT), SortOrder::default(), &fs).unwrap();
        let mut app = app_with_tree(tree);
        app.set_viewport(20);
        let started = Activity {
            phase: Phase::Started,
            ..commit(vec![long_file(0)])
        };
        touch(&mut app, started);
        app.advance(at(0), &fs);

        let landed = Activity {
            at: NOW_MS + 500,
            ..commit((0..30).map(long_file).collect())
        };
        hear(&mut app, landed);
        app.advance(at(500), &fs);

        let touches = app.shown_touches().unwrap();
        let starts = [0, 1, 19].map(|index| {
            let path = long_file(index);
            let start = app.cascades().start(CALL, &path);
            let begins = start.begins(touches.rows[&path][0].at);
            begins.duration_since(at(500)).unwrap().as_millis()
        });
        assert_eq!(starts[..2], [0, 63]);
        assert!((1_190..=1_200).contains(&starts[2]), "{starts:?}");
    }

    #[test]
    fn a_peek_leaves_the_rows_it_pushes_off_screen_out_of_the_pass() {
        let fs = long_fs();
        let tree = Tree::new(Path::new(ROOT), SortOrder::default(), &fs).unwrap();
        let mut app = app_with_tree(tree);
        app.set_viewport(20);
        feed(&mut app, "l", &fs);
        answer(&mut app, diff_of(&["new"]));
        let pushed = app.tree_lines().len() - app.rows().len();
        assert!(pushed > 0, "no peek is open");

        touch(&mut app, commit((0..30).map(long_file).collect()));
        app.advance(at(0), &fs);

        let delays = [19 - pushed, 20 - pushed].map(|row| delay_ms(&app, &long_file(row)));
        assert!(delays[0] > 0, "the last row on screen waits its turn");
        assert_eq!(delays[1], 0, "the row below it has none");
    }

    #[test]
    fn a_row_that_scrolls_in_after_a_commit_is_lit_from_when_it_shows() {
        let fs = long_fs();
        let mut app = long_commit();
        let last = delay_ms(&app, &long_file(19));

        feed(&mut app, "G", &fs);
        app.advance(at(300), &fs);

        assert_eq!(delay_ms(&app, &long_file(25)), 300);
        assert_eq!(delay_ms(&app, &long_file(19)), last);
    }

    #[test]
    fn the_frames_last_until_the_last_row_is_at_rest() {
        let mut app = app();
        app.set_viewport(20);
        let files = ["README.md", "AGENTS.md"].map(|file| Path::new(ROOT).join(file));
        touch(&mut app, commit(files.to_vec()));
        app.advance(at(0), &test_fs::fixture_fs());

        // 120 ms after the first, 1.28 s to cross 11 cells, and 0.45 s to settle.
        assert!(app.is_animating(at(1_840)));
        assert!(!app.is_animating(at(1_860)));
    }

    #[test]
    fn a_commit_too_old_to_be_lit_is_forgotten() {
        let mut app = long_commit();

        app.advance(at(60_000), &long_fs());

        assert_eq!(delay_ms(&app, &long_file(19)), 0);
    }

    /// An app whose agent creates `file` in a call that starts at the fixture's now and ends
    /// `end` ms later, before the watcher has said so.
    fn created(file: &str, end: u64) -> App {
        let mut app = coloured_app();
        app.set_viewport(20);
        touch(&mut app, creation_of(&[file], Phase::Started, NOW_MS));
        app.advance(at(0), &test_fs::fixture_fs());
        hear(
            &mut app,
            creation_of(&[file], Phase::Succeeded, NOW_MS + end),
        );
        app.advance(at(end), &test_fs::fixture_fs());
        app
    }

    /// An app that knows the terminal's colours.
    fn coloured_app() -> App {
        let mut app = app();
        app.set_shades(&van_helsing_shades());
        app
    }

    /// An app 200 ms after one call created `files`, as their rows come, and that call.
    fn created_together(files: &[&str]) -> (App, Activity) {
        let mut app = coloured_app();
        app.set_viewport(40);
        let call = creation_of(files, Phase::Succeeded, NOW_MS);
        touch(&mut app, call.clone());
        app.advance(at(0), &test_fs::fixture_fs());

        rescan(&mut app, &fs_with(files), 200);

        (app, call)
    }

    /// The columns underlined on the row that names `file`, `ms` after the fixture's now.
    fn underlined(app: &mut App, file: &str, ms: u64) -> Vec<u16> {
        let drawn = render_after(app, (34, 24), Duration::from_millis(ms));
        let buffer = drawn.backend().buffer();
        let text = |y| -> String { (0..34).map(|x| buffer[(x, y)].symbol()).collect() };
        let row = (0..24).find(|&y| text(y).contains(&format!(" {file} ")));
        let row = row.unwrap_or_else(|| panic!("no row {file}"));

        (0..34)
            .filter(|&x| buffer[(x, row)].modifier.contains(Modifier::UNDERLINED))
            .collect()
    }

    /// Checks that an underline moves along `file`, whose row changed 200 ms after the fixture's
    /// now, and asks for no more than the shimmer's own frames.
    #[track_caller]
    fn assert_underline_crosses(app: &mut App, file: &str) {
        let middles: Vec<u16> = (200..1_200)
            .step_by(33)
            .filter_map(|ms| {
                assert!(!app.is_stroking(at(ms)), "at {ms} ms");
                let columns = underlined(app, file, ms);
                columns.get(columns.len() / 2).copied()
            })
            .collect();

        assert!(middles.is_sorted(), "{middles:?}");
        assert!(middles.first() < middles.last(), "{middles:?}");
    }

    /// What the light of `call`, once its row shows, does on `file` in the frame `ms` after the
    /// fixture's now: its motion, how long into it the light is, and how long it waits.
    #[track_caller]
    fn motion_of(app: &App, call: &Activity, file: &str, ms: u64) -> (Motion, u128, u128) {
        let path = Path::new(ROOT).join(file);
        let touches = app.shown_touches().unwrap();
        let mut on_file = touches.rows[&path].iter();
        let touch = on_file
            .find(|touch| touch.call_id == call.call_id)
            .unwrap_or_else(|| panic!("no touch on {file}"));
        let shimmer = app.cascades().shimmer(touch, &path, at(ms)).unwrap();

        (
            shimmer.motion,
            shimmer.age.as_millis(),
            shimmer.waits.as_millis(),
        )
    }

    /// `files` gone from the fixture's root.
    fn fs_without(files: &[&str]) -> MemFs {
        let mut fs = test_fs::fixture_fs();
        let root = fs.dirs.get_mut(Path::new(ROOT)).unwrap();
        root.retain(|entry| !files.iter().any(|file| entry.name == *file));
        fs
    }

    fn deletion_of(file: &str, at: u64) -> Activity {
        Activity {
            write_kind: Some(WriteKind::Deleted),
            ..creation_of(&[file], Phase::Succeeded, at)
        }
    }

    /// A call `id` that edits `README.md`, starting at `start` and ending 10 ms later.
    fn edit_of_readme(id: &str, start: u64) -> [Activity; 2] {
        [(Phase::Started, 0), (Phase::Succeeded, 10)]
            .map(|(phase, after)| Activity {
                call_id: id.into(),
                at: start + after,
                ..creation_of(&["README.md"], phase, start)
            })
            .map(|activity| Activity {
                write_kind: Some(WriteKind::Modified),
                ..activity
            })
    }

    /// How long after the fixture's now each call's light starts on `README.md`.
    fn light_starts_on_readme(app: &App) -> Vec<(String, u64)> {
        let path = Path::new(ROOT).join("README.md");
        let touches = app.shown_touches().unwrap();
        let mut starts: Vec<_> = touches.rows[&path]
            .iter()
            .filter(|touch| app.cascades().has_start(&touch.call_id, &path))
            .map(|touch| {
                let start = app.cascades().start(&touch.call_id, &path);
                let ms = start.begins(touch.at).duration_since(at(0)).unwrap();
                let ms = u64::try_from(ms.as_millis()).unwrap();
                (touch.call_id.clone(), ms)
            })
            .collect();
        starts.sort_by_key(|&(_, ms)| ms);
        starts
    }

    #[test]
    fn a_file_read_and_then_edited_is_lit_by_both_calls() {
        let fs = test_fs::fixture_fs();
        let mut app = coloured_app();
        app.set_viewport(20);
        let read = read_of("README.md", NOW_MS);
        touch(&mut app, read.clone());
        app.advance(at(0), &fs);

        for activity in edit_of_readme("edit", NOW_MS + 100) {
            hear(&mut app, activity);
        }
        app.advance(at(120), &fs);

        let expected = [(read.call_id, 0), ("edit".to_owned(), 450)];
        assert_eq!(light_starts_on_readme(&app), expected);
        // The edit's light has yet to start, so frames go on until it has.
        assert!(app.is_animating(at(440)));
    }

    #[test]
    fn quick_calls_on_one_file_each_light_it_and_none_falls_far_behind() {
        let fs = test_fs::fixture_fs();
        let mut app = coloured_app();
        app.set_viewport(20);
        app.advance(at(0), &fs);
        for call in 0..6 {
            for activity in edit_of_readme(&format!("e{call}"), NOW_MS + call * 20) {
                hear_or_touch(&mut app, activity);
            }
        }

        app.advance(at(150), &fs);

        let starts = light_starts_on_readme(&app).into_iter().map(|(_, ms)| ms);
        let starts: Vec<u64> = starts.collect();
        assert_eq!(starts, [150, 600, 1_050, 1_050, 1_050, 1_050]);
    }

    /// Hears `activity`, showing its family first when none shows.
    fn hear_or_touch(app: &mut App, activity: Activity) {
        if app.shown_family().is_none() {
            touch(app, activity);
        } else {
            hear(app, activity);
        }
    }

    #[test]
    fn a_light_waits_until_somebody_can_see_its_row() {
        let fs = test_fs::fixture_fs();
        let mut app = coloured_app();
        app.set_viewport(20);
        app.set_visibility(Visibility::Hidden);
        touch(&mut app, read_of("README.md", NOW_MS));
        app.advance(at(50), &fs);
        assert!(light_starts_on_readme(&app).is_empty(), "off screen");

        app.set_visibility(Visibility::Shown);
        app.advance(at(1_000), &fs);

        let starts = light_starts_on_readme(&app);
        assert_eq!(
            starts.iter().map(|&(_, ms)| ms).collect::<Vec<_>>(),
            [1_000]
        );
    }

    #[test]
    fn an_edit_presses_the_name_only_while_its_light_is_the_last_there() {
        let fs = test_fs::fixture_fs();
        let path = Path::new(ROOT).join("README.md");
        let mut app = coloured_app();
        app.set_viewport(20);
        let motion_of_touch = |app: &App, call: &str| app.cascades().start(call, &path).motion;
        let press = |app: &mut App, call: &str, ms| {
            let row = app.shown_family().unwrap().touches[&path].clone();
            let touch = row.iter().find(|touch| touch.call_id == call).unwrap();
            app.cascades.press(touch, &path, 1.0, at(ms));
        };
        for activity in edit_of_readme("first", NOW_MS) {
            hear_or_touch(&mut app, activity);
        }
        app.advance(at(0), &fs);
        press(&mut app, "first", 200);
        assert_eq!(motion_of_touch(&app, "first"), Motion::Press(1.0));

        for activity in edit_of_readme("second", NOW_MS + 300) {
            hear(&mut app, activity);
        }
        app.advance(at(310), &fs);
        press(&mut app, "first", 320);

        assert_eq!(motion_of_touch(&app, "first"), Motion::Cross);
        press(&mut app, "second", 500);
        assert_eq!(motion_of_touch(&app, "second"), Motion::Press(1.0));
    }

    #[test]
    fn a_new_file_is_written_from_when_its_row_comes() {
        for end in [50, 60_000] {
            let mut app = created("lib/new.rs", end);
            let call = creation_of(&["lib/new.rs"], Phase::Started, NOW_MS);
            app.advance(at(end + 250), &test_fs::fixture_fs());

            rescan(&mut app, &fs_with(&["lib/new.rs"]), end + 260);

            let lib = Path::new(ROOT).join("lib");
            assert!(app.tree().find(&lib).is_some());
            assert_eq!(
                motion_of(&app, &call, "lib/new.rs", end + 300),
                (Motion::Write, 40, 60),
                "ended after {end} ms, below its new folder"
            );
        }
    }

    #[test]
    fn each_of_several_new_files_is_written_after_the_one_above() {
        let files = ["a.rs", "b.rs", "c.rs"];

        let (app, call) = created_together(&files);

        let motions = files.map(|file| motion_of(&app, &call, file, 200));
        assert_eq!(
            motions,
            [
                (Motion::Write, 0, 0),
                (Motion::Write, 0, 60),
                (Motion::Write, 0, 120)
            ]
        );
        assert!(app.is_animating(at(1_100)), "the last is still lit");
    }

    #[test]
    fn without_colours_an_underline_crosses_a_new_files_name() {
        let mut app = app();
        app.set_viewport(24);
        touch(&mut app, creation_of(&["new.rs"], Phase::Succeeded, NOW_MS));
        app.advance(at(0), &test_fs::fixture_fs());

        rescan(&mut app, &fs_with(&["new.rs"]), 200);

        assert_underline_crosses(&mut app, "new.rs");
    }

    #[test]
    fn without_colours_an_underline_crosses_a_deleted_files_name() {
        let mut app = app();
        app.set_viewport(24);
        touch(&mut app, deletion_of("AGENTS.md", NOW_MS));
        app.advance(at(0), &test_fs::fixture_fs());

        rescan(&mut app, &fs_without(&["AGENTS.md"]), 200);

        assert_underline_crosses(&mut app, "AGENTS.md");
    }

    #[test]
    fn only_a_light_that_writes_or_strikes_takes_the_faster_frames() {
        let mut app = created("new.rs", 50);
        assert!(!app.is_stroking(at(50)), "the row has yet to come");

        rescan(&mut app, &fs_with(&["new.rs"]), 300);

        assert!(app.is_stroking(at(300)));
        assert!(app.is_stroking(at(510)));
        // Its light still cools, which the shimmer's own frames show.
        assert!(!app.is_stroking(at(600)));
        assert!(app.is_animating(at(600)));

        app.set_visibility(Visibility::Hidden);
        assert!(!app.is_stroking(at(300)));
    }

    #[test]
    fn many_new_files_are_all_under_way_within_600_ms() {
        let files: Vec<String> = (0..18).map(|index| format!("a{index:02}.rs")).collect();
        let files: Vec<&str> = files.iter().map(String::as_str).collect();

        let (app, call) = created_together(&files);

        let (_, _, last) = motion_of(&app, &call, "a17.rs", 200);
        assert!((590..=600).contains(&last), "{last}");
    }

    #[test]
    fn a_file_whose_call_and_row_come_together_is_written() {
        let fs = fs_with(&["new.rs"]);
        let mut app = coloured_app();
        app.set_viewport(20);
        touch(&mut app, read_of("README.md", NOW_MS - 60_000));
        app.advance(at(0), &test_fs::fixture_fs());
        let call = Activity {
            commands: vec!["touch new.rs".into()],
            write_kind: None,
            ..creation_of(&["new.rs"], Phase::Succeeded, NOW_MS)
        };
        assert!(call.rescan_dir().is_some());

        flow_for_event(
            &mut app,
            AppEvent::Followed(Followed::Activity(vec![call.clone()])),
            &fs,
        );
        app.advance(at(30), &fs);

        assert_eq!(motion_of(&app, &call, "new.rs", 30), (Motion::Write, 0, 0));
    }

    #[test]
    fn a_new_file_in_a_closed_folder_is_written_as_the_folder_opens() {
        let fs = fs_with(&["docs/new.md"]);
        let mut app = coloured_app();
        app.set_viewport(30);
        let call = creation_of(&["docs/new.md"], Phase::Succeeded, NOW_MS);
        touch(&mut app, call.clone());

        app.advance(at(30), &fs);

        assert_eq!(
            motion_of(&app, &call, "docs/new.md", 30),
            (Motion::Write, 0, 0)
        );
    }

    #[test]
    fn a_new_file_that_showed_before_its_call_ended_keeps_its_name() {
        let mut app = coloured_app();
        app.set_viewport(20);
        touch(&mut app, read_of("README.md", NOW_MS - 60_000));
        rescan(&mut app, &fs_with(&["new.rs"]), 0);
        let call = creation_of(&["new.rs"], Phase::Succeeded, NOW_MS + 5_000);

        hear(&mut app, call.clone());
        app.advance(at(5_000), &fs_with(&["new.rs"]));

        let (motion, ..) = motion_of(&app, &call, "new.rs", 5_000);
        assert_eq!(motion, Motion::Cross);
    }

    #[test]
    fn a_row_an_old_call_made_comes_without_a_light() {
        let mut app = coloured_app();
        app.set_viewport(20);
        let call = creation_of(&["new.rs"], Phase::Succeeded, NOW_MS - 60_000);
        touch(&mut app, call);

        rescan(&mut app, &fs_with(&["new.rs"]), 0);

        assert!(!app.is_animating(at(0)));
    }

    #[test]
    fn a_row_that_comes_once_its_call_is_no_longer_followed_is_not_written() {
        let mut app = created("new.rs", 50);

        rescan(&mut app, &fs_with(&["new.rs"]), 10_000);

        assert!(!app.cascades.is_running(at(10_000)));
    }

    #[test]
    fn a_deleted_file_is_struck_once_when_its_row_says_so() {
        let mut app = coloured_app();
        app.set_viewport(20);
        let call = deletion_of("README.md", NOW_MS);
        touch(&mut app, call.clone());
        app.advance(at(0), &test_fs::fixture_fs());
        let gone = fs_without(&["README.md"]);

        rescan(&mut app, &gone, 200);

        assert_eq!(
            motion_of(&app, &call, "README.md", 230),
            (Motion::Strike, 30, 0)
        );
        // 150 ms to strike it, 120 ms before the light cools, and 300 ms to cool.
        assert!(app.is_animating(at(760)));
        for ms in [780, 1_500, 2_900, 4_000] {
            app.advance(at(ms), &gone);
            assert!(!app.is_animating(at(ms)), "struck again at {ms} ms");
        }
    }

    #[test]
    fn a_new_folder_the_user_keeps_closed_lights_from_when_its_row_comes() {
        let mut app = created("lib/new.rs", 60_000);
        app.give_to_user();
        app.advance(at(60_250), &test_fs::fixture_fs());

        rescan(&mut app, &fs_with(&["lib/new.rs"]), 60_260);

        let call_id = creation_of(&["lib/new.rs"], Phase::Started, 0).call_id;
        let lib = Path::new(ROOT).join("lib");
        let start = app.cascades().start(&call_id, &lib);
        assert_eq!(start.delay, Duration::from_millis(60_260));
    }

    #[test]
    fn an_edit_of_several_files_lights_them_at_once() {
        let mut app = app();
        app.set_viewport(20);
        let files = ["README.md", "AGENTS.md"].map(|file| Path::new(ROOT).join(file));
        let patch = Activity {
            paths: files.to_vec(),
            at: NOW_MS,
            ..test_fs::activity(CALL, Kind::Write, Phase::Succeeded)
        };
        touch(&mut app, patch);

        app.advance(at(0), &test_fs::fixture_fs());

        assert_eq!(files.map(|file| delay_ms(&app, &file)), [0, 0]);
    }

    #[test]
    fn a_light_off_screen_asks_for_no_frames_until_its_row_scrolls_into_view() {
        let fs = long_fs();
        let tree = Tree::new(Path::new(ROOT), SortOrder::default(), &fs).unwrap();
        let mut app = app_with_tree(tree);
        app.set_viewport(20);
        let read = |index, at| Activity {
            paths: vec![long_file(index)],
            at,
            ..test_fs::activity(&format!("call_{index}"), Kind::Read, Phase::Started)
        };
        touch(&mut app, read(0, NOW_MS - 600_000));
        app.give_to_user();

        hear(&mut app, read(25, NOW_MS));
        app.advance(at(0), &fs);
        assert!(!app.is_animating(at(0)));

        feed(&mut app, "G", &fs);
        assert!(app.is_animating(at(0)));
    }

    #[test]
    fn a_pane_where_nothing_was_touched_for_a_while_looks_at_no_row_for_a_light() {
        let mut app = app();
        app.set_viewport(20);
        touch(&mut app, commit(vec![Path::new(ROOT).join("README.md")]));
        app.advance(at(0), &test_fs::fixture_fs());
        // Of a node that only a larger tree has, so looking at one of these panics.
        let unknown = *test_fs::synthetic_tree(Folders::Open)
            .visible_rows()
            .last()
            .unwrap();
        app.rows = vec![unknown; 20];

        assert!(!app.is_animating(at(120_000)));
    }

    #[test]
    fn a_light_under_a_page_over_the_tree_asks_for_no_frames() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        app.set_viewport(20);
        touch(&mut app, commit(vec![Path::new(ROOT).join("README.md")]));
        app.advance(at(0), &fs);
        assert!(app.is_animating(at(0)));

        feed(&mut app, "G<CR>", &fs);

        assert!(app.is_page_covering());
        assert!(!app.is_animating(at(0)));
    }

    #[test]
    fn a_light_under_a_review_asks_for_no_frames_until_it_closes() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        app.set_viewport(20);

        feed(&mut app, "r", &fs);
        touch(&mut app, commit(vec![Path::new(ROOT).join("README.md")]));
        app.advance(at(0), &fs);
        assert!(!app.is_animating(at(0)));

        feed(&mut app, "r", &fs);
        app.advance(at(0), &fs);
        assert!(app.is_animating(at(0)));
    }
}
