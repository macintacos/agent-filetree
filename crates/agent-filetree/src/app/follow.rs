//! Following the focused session: re-rooting on its directory and folding its Activity
//! into the store.

use std::path::Path;

use agent_filetree::opencode::{Followed, Target};
use agent_filetree::tree::Fs;
use agent_filetree::watch::Changes;
use agent_filetree_core::{Activity, Kind, Phase};

use super::{App, Flow};

/// Re-roots on a new session's directory and shows its family, folds Activity into the
/// store and relists the folders it rescans, ends calls whose events may be lost, and marks a
/// family whose Backfill left older calls out.
pub(super) fn followed(app: &mut App, followed: Followed, fs: &impl Fs) -> Flow {
    match followed {
        Followed::Target(target) => {
            show(app, target, fs);
            Flow::Redraw
        }
        Followed::Activity(batch) => {
            for activity in &batch {
                app.store.apply(activity);
            }
            tracing::debug!(calls = batch.len(), "folded activity into the store");

            if batch.iter().any(changes_git) {
                app.request_git();
            }

            let folders = batch
                .iter()
                .filter_map(Activity::rescan_dir)
                .filter(|dir| dir.starts_with(app.root()))
                .map(Path::to_path_buf)
                .collect();
            app.apply_changes(
                Changes {
                    folders,
                    ..Default::default()
                },
                fs,
            )
        }
        Followed::EventsLost(gap) => {
            app.store.events_lost(gap.agent);
            app.apply_changes(
                Changes {
                    git: true,
                    rescan: true,
                    ..Default::default()
                },
                fs,
            )
        }
        Followed::GitRescan => app.apply_changes(
            Changes {
                git: true,
                ..Default::default()
            },
            fs,
        ),
        Followed::Truncated(root) => {
            app.store.mark_truncated(&root);
            Flow::Redraw
        }
        Followed::Connection(state) => {
            app.connection = Some(state);
            Flow::Redraw
        }
    }
}

/// Whether a finished call may have changed what git reports.
fn changes_git(activity: &Activity) -> bool {
    matches!(activity.phase, Phase::Succeeded | Phase::Failed)
        && matches!(activity.kind, Kind::Write | Kind::Shell | Kind::Git)
}

/// Re-roots on a session's directory and shows its family; the home screen keeps the tree.
fn show(app: &mut App, target: Target, fs: &impl Fs) {
    let Some(session) = target.session else {
        app.session = None;
        app.session_directory = None;
        return;
    };
    app.session = Some(session.id);
    app.session_directory = Some(target.directory.clone());
    // Feed lines are indexed per family, so a new family hands the keys back.
    if app.store.shown_root() != Some(session.root.as_str()) {
        app.leave_feed();
    }

    if target.directory != app.root() && app.re_root(&target.directory, None, fs) {
        app.clear_root_views();
    }
    app.store.show(&session.root);
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use agent_filetree::opencode::SessionIds;
    use agent_filetree_core::{Agent, Gap, Outcome};

    use super::*;
    use crate::app::tests::app;
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs::{self, ROOT};

    fn activity(kind: Kind, phase: Phase) -> Activity {
        let tool = match kind {
            Kind::Read => "read",
            Kind::Write => "edit",
            Kind::Search => "grep",
            Kind::Shell | Kind::Git => "bash",
            Kind::Other => "other",
        };
        Activity {
            tool: tool.into(),
            paths: vec![Path::new(ROOT).join("README.md")],
            ..test_fs::activity("call_1", kind, phase)
        }
    }

    fn target(directory: PathBuf, session: Option<&str>) -> Followed {
        Followed::Target(Target {
            directory,
            session: session.map(|id| SessionIds {
                id: id.into(),
                root: id.into(),
            }),
        })
    }

    fn follow(app: &mut App, followed: Followed) -> Flow {
        flow_for_event(app, AppEvent::Followed(followed), &test_fs::fixture_fs())
    }

    #[test]
    fn focus_re_roots_and_shows_its_family() {
        let mut app = app();
        let crates = Path::new(ROOT).join("crates");
        follow(
            &mut app,
            Followed::Activity(vec![activity(Kind::Read, Phase::Started)]),
        );

        let flow = follow(&mut app, target(crates.clone(), Some("ses_a")));

        assert_eq!(flow, Flow::Redraw);
        assert_eq!(app.root(), crates);
        assert_eq!(app.store.shown().unwrap().feed.len(), 1);
    }

    #[test]
    fn home_screen_keeps_the_tree() {
        let mut app = app();

        let flow = follow(&mut app, target(Path::new(ROOT).join("crates"), None));

        assert_eq!(flow, Flow::Redraw);
        assert_eq!(app.root(), Path::new(ROOT));
    }

    #[test]
    fn a_target_sets_the_session_directory_and_the_home_screen_clears_it() {
        let mut app = app();
        let crates = Path::new(ROOT).join("crates");

        follow(&mut app, target(crates.clone(), Some("ses_a")));
        assert_eq!(app.session_directory, Some(crates.clone()));

        follow(&mut app, target(crates, None));
        assert_eq!(app.session_directory, None);
    }

    #[test]
    fn activity_reaches_the_store() {
        let mut app = app();
        follow(&mut app, target(PathBuf::from(ROOT), Some("ses_a")));

        follow(
            &mut app,
            Followed::Activity(vec![activity(Kind::Read, Phase::Succeeded)]),
        );

        let feed = &app.store.shown().unwrap().feed;
        assert_eq!(feed.len(), 1);
        assert_eq!(feed[0].call_id, "call_1");
    }

    #[test]
    fn a_truncated_backfill_marks_the_family() {
        let mut app = app();
        follow(
            &mut app,
            Followed::Activity(vec![activity(Kind::Read, Phase::Succeeded)]),
        );

        follow(&mut app, Followed::Truncated("ses_a".into()));

        assert!(app.store.family("ses_a").unwrap().truncated);
    }

    #[test]
    fn lost_events_end_calls_in_progress() {
        let mut app = app();
        follow(
            &mut app,
            Followed::Activity(vec![activity(Kind::Read, Phase::Started)]),
        );
        let gap = Gap {
            agent: Agent::Opencode,
            from: 1,
            to: 2,
        };

        follow(&mut app, Followed::EventsLost(gap));

        let feed = &app.store.family("ses_a").unwrap().feed;
        assert_eq!(feed[0].outcome, Outcome::Unknown);
    }

    #[test]
    fn a_write_or_a_commit_asks_for_git_and_a_read_does_not() {
        let mut app = app();
        app.take_git_request();

        for (kind, phase, asks) in [
            (Kind::Read, Phase::Succeeded, false),
            (Kind::Write, Phase::Started, false),
            (Kind::Write, Phase::Succeeded, true),
            (Kind::Shell, Phase::Failed, true),
            (Kind::Git, Phase::Succeeded, true),
        ] {
            follow(&mut app, Followed::Activity(vec![activity(kind, phase)]));

            assert_eq!(app.take_git_request().is_some(), asks, "{kind:?} {phase:?}");
        }
    }

    #[test]
    fn lost_events_ask_for_git() {
        let mut app = app();
        app.take_git_request();
        let gap = Gap {
            agent: Agent::Opencode,
            from: 1,
            to: 2,
        };

        follow(&mut app, Followed::EventsLost(gap));

        assert_eq!(app.take_git_request(), Some(PathBuf::from(ROOT)));
    }
}
