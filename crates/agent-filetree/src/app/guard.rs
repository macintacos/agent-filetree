//! Guarding the marked paths, or the cursor row's, from agent edits.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agent_filetree::guards::{Change, GuardError, GuardToggle, Guards};
use agent_filetree::keymap::Action;
use agent_filetree_core::{Activity, GuardPath, Phase};

use super::corner::is_guard_denial;
use super::{App, Flow, Notice};

pub(super) const TOGGLE_GUARD: Action = Action {
    name: "toggle_guard",
    default_keys: &["x"],
    description: "guard or unguard from edits",
};
/// How long a denied edit's row flashes.
pub const FLASH: Duration = Duration::from_secs(2);
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&TOGGLE_GUARD];

/// Performs `action` when it is one of this module's.
pub(super) fn perform(app: &mut App, action: &Action) -> Option<Flow> {
    if action != &TOGGLE_GUARD {
        return None;
    }
    app.toggle_guard();

    Some(Flow::Redraw)
}

impl App {
    /// The tree root to open guards for, once per request.
    pub fn take_guards_request(&mut self) -> Option<PathBuf> {
        self.guards_request.take()
    }

    /// Folds an open's result into the app; a failure shows no notice, only missing locks.
    pub fn guards_opened(&mut self, opened: Result<Guards, GuardError>) {
        self.guards = opened;
    }

    /// The toggle the last `x` queued, handed over once.
    pub fn take_guard_toggle(&mut self) -> Option<GuardToggle> {
        self.guard_toggle.take()
    }

    /// Folds a toggle's result into the guards and the footer's notice.
    pub fn guards_toggled(&mut self, toggled: Result<(BTreeSet<GuardPath>, Change), GuardError>) {
        self.notice = Some(toggled.map_or_else(Notice::GuardFailed, |(paths, change)| {
            if let Ok(guards) = &mut self.guards {
                guards.paths = paths;
            }
            Notice::GuardsChanged(change)
        }));
    }

    /// The rows denied edits flash at `now`, each with how long ago its edit was denied.
    pub fn flashed(&self, now: SystemTime) -> Vec<(&Path, Duration)> {
        self.flash
            .iter()
            .filter_map(|(path, until)| {
                let left = until
                    .duration_since(now)
                    .ok()
                    .filter(|left| !left.is_zero())?;
                Some((path.as_path(), FLASH.saturating_sub(left)))
            })
            .collect()
    }

    /// Flashes, for `FLASH` after each denial, the nearest loaded or shown ghost row of every
    /// denied path under the root, skipping hidden names, so an old Backfilled denial ends before
    /// it is drawn. Flashes that had ended by the batch's newest denial are dropped.
    pub(super) fn flash_denied(&mut self, batch: &[Activity]) {
        let denied: Vec<&Activity> = batch.iter().filter(|a| a.phase == Phase::Denied).collect();
        let Some(newest_ms) = denied.iter().map(|a| a.at).max() else {
            return;
        };

        let newest_denial = UNIX_EPOCH + Duration::from_millis(newest_ms);
        self.flash.retain(|(_, until)| *until > newest_denial);

        let tree = &self.tree;
        let shown = &self.rows;
        let is_row = |p: &Path| {
            !tree.hides(p)
                && (tree.find(p).is_some() || shown.iter().any(|r| r.ghost && tree.path(r.id) == p))
        };
        let denied_rows = denied.iter().flat_map(|a| {
            a.paths.iter().filter_map(move |path| {
                let row = path.ancestors().find(|p| is_row(p))?;
                Some((row.to_path_buf(), ends(a.at)))
            })
        });
        self.flash.extend(denied_rows);
    }

    /// The root's guards; `None` until opened or when they could not be.
    pub fn guards(&self) -> Option<&Guards> {
        self.guards.as_ref().ok()
    }

    /// The files whose edits a guard denied in the shown family's newest turn, by absolute path,
    /// less those the agent has changed since.
    pub fn denied_files(&self) -> BTreeSet<&Path> {
        let Some(family) = self.shown_family() else {
            return BTreeSet::new();
        };

        let turn_start = family.turn_start();
        let changed_at = |path: &Path| family.badges.get(path).and_then(|file| file.changed_at);
        family
            .feed
            .iter()
            .filter(|line| turn_start.is_none_or(|start| line.at > start))
            .filter(|line| is_guard_denial(&line.outcome))
            .flat_map(|line| line.paths.iter().map(|path| (path.as_path(), line.at)))
            .filter(|&(path, denied_at)| changed_at(path).is_none_or(|at| at < denied_at))
            .map(|(path, _)| path)
            .collect()
    }

    fn toggle_guard(&mut self) {
        let guards = match &self.guards {
            Ok(guards) => guards,
            Err(error) => {
                self.notice = Some(Notice::GuardFailed(*error));
                return;
            }
        };
        let picked = self.picked_paths();
        if picked.is_empty() {
            return;
        }

        let entries: Vec<GuardPath> = picked.iter().filter_map(|p| guards.entry(p)).collect();
        if entries.is_empty() {
            self.notice = Some(Notice::NothingToGuard);
            return;
        }
        self.guard_toggle = Some(GuardToggle {
            file: guards.file.clone(),
            entries,
            case: guards.case,
        });
    }
}

/// When a flash for a denial at `at` milliseconds ends.
fn ends(at: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(at) + FLASH
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use agent_filetree::follow::Followed;
    use agent_filetree::tree::{SortOrder, Tree};

    use super::*;
    use crate::app::outside::tests::{app_in, edit, fold};
    use crate::app::tests::{app, app_with_tree, feed};
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs::{self, MemFs, ROOT};

    fn guard_path(path: &str) -> GuardPath {
        GuardPath::try_from(path.to_owned()).unwrap()
    }

    fn opened(paths: &[&str]) -> App {
        let mut app = app();
        app.guards_opened(Ok(Guards {
            dir: PathBuf::from(ROOT),
            prefix: PathBuf::new(),
            file: PathBuf::from("/state/g.json"),
            paths: paths.iter().map(|&p| guard_path(p)).collect(),
            case: agent_filetree::guards::paths::PathCase::Sensitive,
        }));
        app
    }

    fn queued(app: &mut App) -> Option<Vec<GuardPath>> {
        app.take_guard_toggle().map(|job| {
            assert_eq!(job.file, Path::new("/state/g.json"));
            job.entries
        })
    }

    #[test]
    fn a_denied_edit_to_a_hidden_file_flashes_its_nearest_shown_folder() {
        let fs = MemFs {
            dirs: HashMap::from([
                (
                    "/w".into(),
                    vec![test_fs::dir("src", 0), test_fs::file(".env", 1, 0)],
                ),
                ("/w/src".into(), vec![test_fs::file(".env", 1, 0)]),
            ]),
            ..MemFs::default()
        };

        // The root has no row to flash.
        for (denied, flashed) in [
            ("/w/src/.env", vec![(Path::new("/w/src"), Duration::ZERO)]),
            ("/w/.env", vec![]),
        ] {
            let tree = Tree::new(Path::new("/w"), SortOrder::default(), &fs).unwrap();
            let mut app = app_with_tree(tree);
            feed(&mut app, "jlH", &fs);
            let denied_edit = Activity {
                at: test_fs::NOW_MS,
                ..edit("1", denied, Phase::Denied)
            };

            fold(&mut app, denied_edit, &fs);

            assert_eq!(app.flashed(test_fs::now()), flashed, "{denied}");
        }
    }

    /// An app without a guard list that showed `ses_a` after an edit of README.md was denied at
    /// 100, for `reason`.
    fn app_after_a_denial(reason: &str, fs: &MemFs) -> App {
        let mut app = app_in(ROOT, fs);
        let denied = Activity {
            at: 100,
            reason: Some(reason.into()),
            ..edit("1", readme(), Phase::Denied)
        };
        fold(&mut app, denied, fs);
        app
    }

    fn readme() -> PathBuf {
        Path::new(ROOT).join("README.md")
    }

    const GUARDED: &str = "agent-filetree: README.md is guarded; ask the user before changing it";

    #[test]
    fn a_guards_denial_stays_on_its_file_until_the_next_turn() {
        let fs = test_fs::fixture_fs();
        let mut app = app_after_a_denial(GUARDED, &fs);
        let mut denied = vec![app.denied_files().len()];

        let ends = Followed::TurnEnds {
            root: "ses_a".into(),
            ats: vec![200],
        };
        flow_for_event(&mut app, AppEvent::Followed(ends), &fs);
        denied.push(app.denied_files().len());
        let next = Activity {
            at: 300,
            ..edit("2", Path::new(ROOT).join("modified.rs"), Phase::Succeeded)
        };
        fold(&mut app, next, &fs);
        denied.push(app.denied_files().len());

        assert_eq!(denied, [1, 1, 0]);
    }

    #[test]
    fn the_users_refusal_of_an_edit_denies_no_file() {
        let fs = test_fs::fixture_fs();

        let app = app_after_a_denial("The user doesn't want to proceed", &fs);

        assert_eq!(app.denied_files(), BTreeSet::new());
    }

    #[test]
    fn a_file_the_agent_changes_after_a_denial_is_not_denied() {
        let fs = test_fs::fixture_fs();
        let mut app = app_after_a_denial(GUARDED, &fs);
        assert_eq!(app.denied_files(), BTreeSet::from([readme().as_path()]));

        let landed = Activity {
            at: 150,
            ..edit("2", readme(), Phase::Succeeded)
        };
        fold(&mut app, landed, &fs);

        assert_eq!(app.denied_files(), BTreeSet::new());
    }

    #[test]
    fn x_queues_the_cursor_row() {
        let fs = test_fs::fixture_fs();
        let mut app = opened(&[]);

        feed(&mut app, "5jx", &fs);

        assert_eq!(
            queued(&mut app),
            Some(vec![guard_path("crates/Cargo.toml")])
        );
        assert_eq!(app.take_guard_toggle(), None);
    }

    #[test]
    fn x_queues_every_marked_row() {
        let fs = test_fs::fixture_fs();
        let mut app = opened(&[]);

        feed(&mut app, "5jvkvGx", &fs);

        assert_eq!(
            queued(&mut app),
            Some(vec![
                guard_path("crates/Cargo.toml"),
                guard_path("crates/core/lib.rs")
            ])
        );
    }

    #[test]
    fn without_guards_x_says_why() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        feed(&mut app, "x", &fs);

        assert_eq!(app.take_guard_toggle(), None);
        assert_eq!(
            app.notice(),
            Some(Notice::GuardFailed(GuardError::Unavailable))
        );

        app.guards_opened(Err(GuardError::Invalid));
        feed(&mut app, "x", &fs);

        assert_eq!(app.take_guard_toggle(), None);
        assert_eq!(app.notice(), Some(Notice::GuardFailed(GuardError::Invalid)));
    }

    #[test]
    fn a_failed_open_shows_no_notice() {
        let mut app = app();

        app.guards_opened(Err(GuardError::Invalid));

        assert_eq!(app.notice(), None);
    }

    #[test]
    fn marks_outside_the_root_are_skipped() {
        let fs = test_fs::fixture_fs();
        let mut app = opened(&[]);
        feed(&mut app, "5jv", &fs);
        app.guards = app.guards.map(|g| Guards {
            dir: PathBuf::from("/elsewhere"),
            ..g
        });

        feed(&mut app, "x", &fs);

        assert_eq!(app.take_guard_toggle(), None);
        assert_eq!(app.notice(), Some(Notice::NothingToGuard));
    }

    #[test]
    fn a_toggle_updates_the_guards_and_the_notice() {
        let mut app = opened(&[]);

        app.guards_toggled(Ok((BTreeSet::from([guard_path("a")]), Change::Guarded(1))));

        assert_eq!(
            app.guards().unwrap().paths,
            BTreeSet::from([guard_path("a")])
        );
        assert_eq!(
            app.notice(),
            Some(Notice::GuardsChanged(Change::Guarded(1)))
        );
    }

    #[test]
    fn a_failed_save_keeps_the_old_guards() {
        let mut app = opened(&["a"]);

        app.guards_toggled(Err(GuardError::NotSaved));

        assert_eq!(
            app.guards().unwrap().paths,
            BTreeSet::from([guard_path("a")])
        );
        assert_eq!(
            app.notice(),
            Some(Notice::GuardFailed(GuardError::NotSaved))
        );
    }

    #[test]
    fn guards_are_requested_at_start_and_after_a_re_root() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        let crates = Path::new(ROOT).join("crates");

        assert_eq!(app.take_guards_request(), Some(PathBuf::from(ROOT)));
        assert_eq!(app.take_guards_request(), None);
        app.re_root(&crates, None, &fs);

        assert_eq!(app.take_guards_request(), Some(crates));
    }
}
