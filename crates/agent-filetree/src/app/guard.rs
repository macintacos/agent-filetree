//! Guarding the marked paths, or the cursor row's, from agent edits.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agent_filetree::guards::{Change, GuardError, GuardToggle, Guards};
use agent_filetree::keymap::Action;
use agent_filetree_core::{Activity, Phase};

use super::{App, Flash, Flow, Notice};

const TOGGLE_GUARD: Action = Action {
    name: "toggle_guard",
    default_keys: &["x"],
    group: "Marks",
    description: "guard from agent edits",
};
/// How long a denied edit's row flashes.
pub(super) const FLASH: Duration = Duration::from_secs(2);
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

    pub fn guards_opened(&mut self, opened: Result<Guards, GuardError>) {
        if let Err(error) = opened {
            self.notice = Some(Notice::GuardFailed(error));
        }
        self.guards = opened;
    }

    /// The toggle the last `x` queued, handed over once.
    pub fn take_guard_toggle(&mut self) -> Option<GuardToggle> {
        self.guard_toggle.take()
    }

    pub fn guards_toggled(&mut self, toggled: Result<(BTreeSet<String>, Change), GuardError>) {
        match toggled {
            Ok((paths, change)) => {
                if let Ok(guards) = &mut self.guards {
                    guards.paths = paths;
                }
                self.notice = Some(match change {
                    Change::Guarded(n) => Notice::Guarded(n),
                    Change::Unguarded(n) => Notice::Unguarded(n),
                });
            }
            Err(error) => self.notice = Some(Notice::GuardFailed(error)),
        }
    }

    /// The paths a denied edit flashes, empty once `now` passes the flash's end.
    pub fn flashed(&self, now: SystemTime) -> &[PathBuf] {
        match &self.flash {
            Some(flash) if now < flash.until => &flash.paths,
            _ => &[],
        }
    }

    /// Flashes the rows of the batch's denied edits under the root, until `FLASH` after
    /// the batch's latest time, so an old Backfilled denial never flashes.
    pub(super) fn flash_denied(&mut self, batch: &[Activity]) {
        let paths: Vec<PathBuf> = batch
            .iter()
            .filter(|a| a.phase == Phase::Denied)
            .flat_map(|a| &a.paths)
            .filter(|p| p.starts_with(self.root()))
            .cloned()
            .collect();
        if paths.is_empty() {
            return;
        }

        let latest = batch.iter().map(|a| a.at).max().unwrap_or_default();
        self.flash = Some(Flash {
            paths,
            until: UNIX_EPOCH + Duration::from_millis(latest) + FLASH,
        });
    }

    /// The root's guards; `None` until opened or when they could not be.
    pub fn guards(&self) -> Option<&Guards> {
        self.guards.as_ref().ok()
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

        let entries: Vec<String> = picked.iter().filter_map(|p| guards.entry(p)).collect();
        if entries.is_empty() {
            self.notice = Some(Notice::GuardFailed(GuardError::Outside));
            return;
        }
        self.guard_toggle = Some(GuardToggle {
            file: guards.file.clone(),
            entries,
        });
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::app::tests::{app, feed};
    use crate::test_fs::{self, ROOT};

    fn opened(paths: &[&str]) -> App {
        let mut app = app();
        app.guards_opened(Ok(Guards {
            dir: PathBuf::from(ROOT),
            prefix: PathBuf::new(),
            file: PathBuf::from("/state/g.json"),
            paths: paths.iter().map(|&p| p.to_owned()).collect(),
        }));
        app
    }

    fn queued(app: &mut App) -> Option<Vec<String>> {
        app.take_guard_toggle().map(|job| {
            assert_eq!(job.file, Path::new("/state/g.json"));
            job.entries
        })
    }

    #[test]
    fn x_queues_the_cursor_row() {
        let fs = test_fs::fixture_fs();
        let mut app = opened(&[]);

        feed(&mut app, "5jx", &fs);

        assert_eq!(queued(&mut app), Some(vec!["crates/Cargo.toml".to_owned()]));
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
                "crates/Cargo.toml".to_owned(),
                "crates/core/lib.rs".to_owned()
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
        assert_eq!(app.notice(), Some(Notice::GuardFailed(GuardError::Outside)));
    }

    #[test]
    fn a_toggle_updates_the_guards_and_the_notice() {
        let mut app = opened(&[]);

        app.guards_toggled(Ok((BTreeSet::from(["a".to_owned()]), Change::Guarded(1))));

        assert_eq!(
            app.guards().unwrap().paths,
            BTreeSet::from(["a".to_owned()])
        );
        assert_eq!(app.notice(), Some(Notice::Guarded(1)));
    }

    #[test]
    fn a_failed_save_keeps_the_old_guards() {
        let mut app = opened(&["a"]);

        app.guards_toggled(Err(GuardError::NotSaved));

        assert_eq!(
            app.guards().unwrap().paths,
            BTreeSet::from(["a".to_owned()])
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
