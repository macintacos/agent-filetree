//! Following the focused session: re-rooting on its directory and folding its Activity
//! into the store.

use std::path::Path;

use agent_filetree::opencode::{ConnectionState, Followed, Target};
use agent_filetree::tree::Fs;
use agent_filetree::watch::Changes;
use agent_filetree_core::Activity;

use super::{App, Flow};

/// Re-roots on a new session's directory and shows its family, folds Activity into the
/// store and relists the folders it rescans, and ends calls whose events may be lost.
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
        // Nothing draws the connection yet; naming the variants keeps them read.
        Followed::Connection(
            ConnectionState::Connected { .. }
            | ConnectionState::Reconnecting
            | ConnectionState::NoService,
        ) => Flow::Continue,
    }
}

/// Re-roots on a session's directory and shows its family; the home screen keeps the tree.
fn show(app: &mut App, target: Target, fs: &impl Fs) {
    let Some(root) = target.root_session_id else {
        return;
    };

    if target.directory != app.root() && app.re_root(&target.directory, None, fs) {
        app.clear_root_views();
    }
    app.store.show(&root);
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use agent_filetree_core::{Agent, Gap, Kind, Outcome, Phase};

    use super::*;
    use crate::app::tests::app;
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs::{self, ROOT};

    fn read(phase: Phase) -> Activity {
        Activity {
            agent: Agent::Opencode,
            session_id: "ses_a".into(),
            root_session_id: "ses_a".into(),
            parent_session_id: None,
            agent_id: None,
            agent_type: None,
            call_id: "call_1".into(),
            tool: "read".into(),
            kind: Kind::Read,
            write_kind: None,
            git_action: None,
            commit: None,
            paths: vec![Path::new(ROOT).join("README.md")],
            location: PathBuf::from(ROOT),
            commands: Vec::new(),
            phase,
            reason: None,
            error: None,
            truncated: None,
            at: 1,
        }
    }

    fn target(directory: PathBuf, session: Option<&str>) -> Followed {
        Followed::Target(Target {
            directory,
            session_id: session.map(Into::into),
            root_session_id: session.map(Into::into),
        })
    }

    fn follow(app: &mut App, followed: Followed) -> Flow {
        flow_for_event(app, AppEvent::Followed(followed), &test_fs::fixture_fs())
    }

    #[test]
    fn focus_re_roots_and_shows_its_family() {
        let mut app = app();
        let crates = Path::new(ROOT).join("crates");
        follow(&mut app, Followed::Activity(vec![read(Phase::Started)]));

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
    fn activity_reaches_the_store() {
        let mut app = app();
        follow(&mut app, target(PathBuf::from(ROOT), Some("ses_a")));

        follow(&mut app, Followed::Activity(vec![read(Phase::Succeeded)]));

        let feed = &app.store.shown().unwrap().feed;
        assert_eq!(feed.len(), 1);
        assert_eq!(feed[0].call_id, "call_1");
    }

    #[test]
    fn lost_events_end_calls_in_progress() {
        let mut app = app();
        follow(&mut app, Followed::Activity(vec![read(Phase::Started)]));
        let gap = Gap {
            agent: Agent::Opencode,
            from: 1,
            to: 2,
        };

        follow(&mut app, Followed::EventsLost(gap));

        let feed = &app.store.family("ses_a").unwrap().feed;
        assert_eq!(feed[0].outcome, Outcome::Unknown);
    }
}
