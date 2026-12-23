//! Following the focused session: re-rooting on its directory and folding its Activity
//! into the store.

use std::path::Path;

use agent_filetree::follow::{Followed, Target};
use agent_filetree::tree::Fs;
use agent_filetree::watch::Changes;
use agent_filetree_core::{Activity, Kind, Phase};

use super::{App, Flow, Focused};

/// Re-roots on a new session's directory and shows its family, folds Activity into the
/// store, flashes the rows of denied edits and relists the folders it rescans, ends calls
/// whose events may be lost, ends calls a turn left running, keeps the files a prompt named for
/// the next frame to reveal, lists the lines a reply named, and marks a family whose Backfill
/// left older calls out.
pub(super) fn followed(app: &mut App, followed: Followed, fs: &impl Fs) -> Flow {
    match followed {
        Followed::Target(target) => {
            show(app, target, fs);
            Flow::Redraw
        }
        Followed::Activity(batch) => {
            app.fold_activity(&batch, fs);
            tracing::debug!(calls = batch.len(), "folded activity into the store");
            app.flash_denied(&batch);

            if batch.iter().any(changes_git) {
                app.request_git();
            }

            let folders = batch
                .iter()
                .filter_map(Activity::rescan_dir)
                .filter(|dir| dir.starts_with(app.root()))
                .map(Path::to_path_buf)
                .collect();
            let changes = Changes {
                folders,
                ..Default::default()
            };

            // A folded call can add a badge or a ghost row without changing a listing.
            if app.apply_changes(changes, fs) == Flow::Continue {
                app.refresh_rows(app.cursor_node());
            }
            Flow::Redraw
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
        Followed::TurnEnds { root, ats } => {
            for at in ats {
                app.store.turn_ended(&root, at);
                app.forget_agent_calls(&root, at);
            }
            Flow::Redraw
        }
        Followed::Prompts { root, prompts } => app.note_prompts(&root, prompts),
        Followed::Replies { root, replies } => {
            app.references.record(&root, replies);
            Flow::Continue
        }
        Followed::Truncated(root) => {
            app.store.mark_truncated(&root);
            Flow::Redraw
        }
        Followed::Exited(agent) => {
            app.exited = Some(agent);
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

/// Shows a session's family, re-rooting on its directory when the family is new, or when the
/// directory is and the tree follows the agent; the home screen keeps the tree. A switch to
/// either closes inspect.
fn show(app: &mut App, target: Target, fs: &impl Fs) {
    app.exited = None;

    // A switch inside a family keeps the feed's cursor and keys, so nothing else closes inspect.
    if app.session() != target.session.as_ref().map(|session| session.id.as_str()) {
        app.close_inspect();
    }

    let Some(session) = target.session else {
        app.session = None;
        // The next Focus is a fresh start, also for the same session.
        app.agent_directory = None;
        return;
    };
    app.session = Some(Focused {
        id: session.id,
        directory: target.directory.clone(),
    });
    // Feed lines are indexed per family, so a new family hands the keys back and starts at its
    // newest line.
    if app.store.shown_root() != Some(session.root.as_str()) {
        app.show_newest_activity();
        app.start_with_agent();
    }

    // A repeated Focus leaves the tree where the agent took it.
    let goes_there = app.show_agent(&session.root, &target.directory, target.at);
    if goes_there && target.directory != app.root() && app.re_root(&target.directory, None, fs) {
        app.clear_root_views();
    }
    app.store.show(&session.root);
    app.follow_project(&session.root, &target.directory, fs);
    // Ghost rows belong to the shown family.
    app.refresh_rows(app.cursor_node());
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use agent_filetree::follow::SessionIds;
    use agent_filetree_core::{Agent, Gap, Outcome};

    use super::*;
    use crate::app::tests::app;
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs::{self, ROOT};
    use agent_filetree::theme::shimmer::FLASH;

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
            at: 0,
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
        assert_eq!(app.session.as_ref().map(|s| &s.directory), Some(&crates));

        follow(&mut app, target(crates, None));
        assert!(app.session.is_none());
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
    fn a_claude_code_turn_end_ends_its_familys_running_calls() {
        let mut app = app();
        let running = Activity {
            agent: Agent::ClaudeCode,
            ..activity(Kind::Read, Phase::Started)
        };
        follow(&mut app, Followed::Activity(vec![running]));
        let at = 5_000;

        let flow = follow(
            &mut app,
            Followed::TurnEnds {
                root: "ses_a".into(),
                ats: vec![at],
            },
        );

        assert_eq!(flow, Flow::Redraw);
        let family = app.store.family("ses_a").unwrap();
        assert_eq!(family.feed[0].outcome, Outcome::Unknown);
        let touch = &family.touches[&Path::new(ROOT).join("README.md")][0];
        assert!(!touch.is_running(at));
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

    const REASON: &str = "agent-filetree: src/a.rs is guarded; ask the user before changing it";

    fn denied(path: PathBuf, at: u64) -> Followed {
        Followed::Activity(vec![Activity {
            paths: vec![path],
            reason: Some(REASON.into()),
            at,
            ..activity(Kind::Write, Phase::Denied)
        }])
    }

    #[test]
    fn a_denied_edit_flashes_its_row_until_it_ends() {
        let mut app = app();
        let path = Path::new(ROOT).join("modified.rs");
        let at = 1_700_000_000_000;
        let start = UNIX_EPOCH + Duration::from_millis(at);

        follow(&mut app, denied(path.clone(), at));

        assert_eq!(app.flashed(start), [(path.as_path(), Duration::ZERO)]);
        assert!(app.is_animating(start));
        assert_eq!(app.flashed(start + FLASH), []);
        assert!(!app.is_animating(start + FLASH));
        let feed = &app.store.family("ses_a").unwrap().feed;
        assert_eq!(
            feed.back().unwrap().outcome,
            Outcome::Denied {
                reason: Some(REASON.into())
            }
        );
    }

    #[test]
    fn a_denial_outside_the_root_does_not_flash() {
        let mut app = app();
        let at = 1_700_000_000_000;

        follow(&mut app, denied(PathBuf::from("/elsewhere/a.rs"), at));

        assert_eq!(app.flashed(UNIX_EPOCH + Duration::from_millis(at)), []);
    }

    #[test]
    fn a_backfilled_denial_does_not_flash() {
        let mut app = app();

        follow(&mut app, denied(Path::new(ROOT).join("modified.rs"), 1_000));

        assert_eq!(app.flashed(SystemTime::now()), []);
    }

    #[test]
    fn a_backfilled_denial_released_with_live_calls_does_not_flash() {
        let mut app = app();
        let now = SystemTime::now();
        let at = u64::try_from(now.duration_since(UNIX_EPOCH).unwrap().as_millis()).unwrap();
        let Followed::Activity(mut batch) = denied(Path::new(ROOT).join("modified.rs"), 1_000)
        else {
            unreachable!()
        };
        batch.push(Activity {
            at,
            ..activity(Kind::Read, Phase::Succeeded)
        });

        follow(&mut app, Followed::Activity(batch));

        assert_eq!(app.flashed(now), []);
    }

    #[test]
    fn a_later_denial_keeps_an_earlier_flash_to_its_own_end() {
        let mut app = app();
        let first = Path::new(ROOT).join("modified.rs");
        let second = Path::new(ROOT).join("README.md");
        let at = 1_700_000_000_000;
        let start = UNIX_EPOCH + Duration::from_millis(at);

        follow(&mut app, denied(first.clone(), at));
        follow(&mut app, denied(second.clone(), at + 400));

        assert_eq!(
            app.flashed(start + Duration::from_millis(600)),
            [
                (first.as_path(), Duration::from_millis(600)),
                (second.as_path(), Duration::from_millis(200)),
            ]
        );
        assert_eq!(
            app.flashed(start + FLASH),
            [(
                second.as_path(),
                FLASH.saturating_sub(Duration::from_millis(400))
            )]
        );
    }

    #[test]
    fn a_denied_new_file_flashes_its_nearest_loaded_folder() {
        let mut app = app();
        let at = 1_700_000_000_000;

        follow(
            &mut app,
            denied(Path::new(ROOT).join("crates/core/new.rs"), at),
        );

        assert_eq!(
            app.flashed(UNIX_EPOCH + Duration::from_millis(at)),
            [(
                Path::new(ROOT).join("crates/core").as_path(),
                Duration::ZERO
            )]
        );
    }

    #[test]
    fn a_denied_edit_on_a_ghost_flashes_the_ghost_row() {
        let mut app = app();
        let gone = Path::new(ROOT).join("gone.rs");
        let at = 1_700_000_000_000;
        delete_gone(&mut app);

        follow(&mut app, denied(gone.clone(), at));

        assert_eq!(
            app.flashed(UNIX_EPOCH + Duration::from_millis(at)),
            [(gone.as_path(), Duration::ZERO)]
        );
    }

    #[test]
    fn activity_redraws() {
        let mut app = app();

        let flow = follow(
            &mut app,
            Followed::Activity(vec![activity(Kind::Read, Phase::Succeeded)]),
        );

        assert_eq!(flow, Flow::Redraw);
    }

    fn has_ghost(app: &App, path: &Path) -> bool {
        app.rows()
            .iter()
            .any(|row| row.ghost && app.tree().path(row.id) == path)
    }

    fn delete_gone(app: &mut App) {
        follow(app, target(PathBuf::from(ROOT), Some("ses_a")));
        follow(
            app,
            Followed::Activity(vec![Activity {
                write_kind: Some(agent_filetree_core::WriteKind::Deleted),
                paths: vec![Path::new(ROOT).join("gone.rs")],
                ..test_fs::activity("call_2", Kind::Write, Phase::Succeeded)
            }]),
        );
    }

    #[test]
    fn a_deleted_file_stays_as_a_ghost_row() {
        let mut app = app();

        delete_gone(&mut app);

        assert!(has_ghost(&app, &Path::new(ROOT).join("gone.rs")));
    }

    #[test]
    fn a_ghost_row_stays_once_its_deletion_is_committed() {
        let mut app = app();
        let gone = Path::new(ROOT).join("gone.rs");
        delete_gone(&mut app);

        follow(
            &mut app,
            Followed::Activity(vec![Activity {
                git_action: Some(agent_filetree_core::GitAction::Commit),
                paths: vec![gone.clone()],
                ..test_fs::activity("call_3", Kind::Git, Phase::Succeeded)
            }]),
        );

        assert!(has_ghost(&app, &gone));
    }

    #[test]
    fn ghost_rows_follow_focus_and_come_back() {
        let mut app = app();
        let gone = Path::new(ROOT).join("gone.rs");
        delete_gone(&mut app);

        follow(&mut app, target(PathBuf::from(ROOT), Some("ses_b")));
        assert!(!app.rows().iter().any(|row| row.ghost));

        follow(&mut app, target(PathBuf::from(ROOT), Some("ses_a")));
        assert!(has_ghost(&app, &gone));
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
