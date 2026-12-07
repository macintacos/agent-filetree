//! Sending the marked paths, or the cursor row's, to the focused session as context.

use std::path::{Path, PathBuf};

use agent_filetree::keymap::Action;
use agent_filetree::opencode::{ContextDone, ContextJob, context_entry};

use super::{App, Flow, Focused, Notice};

const SEND_CONTEXT: Action = Action {
    name: "send_context",
    default_keys: &["a"],
    group: "Marks",
    description: "send to the agent as context",
};
const CLEAR_CONTEXT: Action = Action {
    name: "clear_context",
    default_keys: &["A"],
    group: "Marks",
    description: "clear the agent's context",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&SEND_CONTEXT, &CLEAR_CONTEXT];

/// Performs `action` when it is one of this module's.
pub(super) fn perform(app: &mut App, action: &Action) -> Option<Flow> {
    if action == &SEND_CONTEXT {
        app.send_context();
    } else if action == &CLEAR_CONTEXT {
        app.clear_context();
    } else {
        return None;
    }

    Some(Flow::Redraw)
}

/// Folds a finished send or clear into the footer's state.
pub(super) fn done(app: &mut App, done: ContextDone) -> Flow {
    match done {
        ContextDone::Attached { session, files } => {
            app.attached_by_session.insert(session, files);
        }
        ContextDone::Cleared { session } => {
            app.attached_by_session.remove(&session);
        }
        ContextDone::Failed(error) => app.notice = Some(Notice::ContextFailed(error)),
    }
    Flow::Redraw
}

impl App {
    /// The send or clear the last key queued, handed over once.
    pub fn take_context_job(&mut self) -> Option<ContextJob> {
        self.context_job.take()
    }

    /// How many files this companion attached to the focused session.
    pub fn attached_files(&self) -> Option<usize> {
        self.attached_by_session.get(self.session()?).copied()
    }

    fn send_context(&mut self) {
        let Some(Focused { id, directory }) = &self.session else {
            self.notice = Some(Notice::NoSession);
            return;
        };
        let paths: Vec<PathBuf> = if self.marks.is_empty() {
            self.row_path(self.cursor()).into_iter().collect()
        } else {
            self.marks.iter().map(Path::to_path_buf).collect()
        };
        if paths.is_empty() {
            return;
        }

        self.context_job = Some(ContextJob::Put {
            session: id.clone(),
            text: context_entry(&paths, directory),
            files: paths.len(),
        });
    }

    fn clear_context(&mut self) {
        let Some(session) = self.session() else {
            self.notice = Some(Notice::NoSession);
            return;
        };
        self.context_job = Some(ContextJob::Remove {
            session: session.to_owned(),
        });
    }
}

#[cfg(test)]
mod tests {
    use agent_filetree::opencode::{ContextError, Followed, SessionIds, Target};
    use agent_filetree::tree::{SortOrder, Tree};

    use super::*;
    use crate::app::tests::{app_with_tree, feed};
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs::{self, MemFs};

    fn flat_app(fs: &MemFs) -> App {
        app_with_tree(Tree::new(Path::new("/w"), SortOrder::default(), fs).unwrap())
    }

    fn focus(app: &mut App, session: &str, directory: &str, fs: &MemFs) {
        let target = Target {
            directory: PathBuf::from(directory),
            session: Some(SessionIds {
                id: session.into(),
                root: session.into(),
            }),
        };
        flow_for_event(app, AppEvent::Followed(Followed::Target(target)), fs);
    }

    fn put_text(job: Option<ContextJob>) -> (String, usize) {
        match job {
            Some(ContextJob::Put { text, files, .. }) => (text, files),
            other => panic!("expected a put, got {other:?}"),
        }
    }

    #[test]
    fn send_queues_the_marks_relative_to_the_session_directory() {
        let fs = test_fs::flat_fs(3);
        let mut app = flat_app(&fs);
        focus(&mut app, "ses_a", "/w", &fs);

        feed(&mut app, "vjjva", &fs);

        let (text, files) = put_text(app.take_context_job());
        assert_eq!(files, 2);
        assert!(text.ends_with("\n- \"f000\"\n- \"f002\""), "{text}");
    }

    #[test]
    fn send_resolves_paths_against_the_session_directory_not_the_root() {
        let fs = test_fs::flat_fs(1);
        let mut app = flat_app(&fs);
        focus(&mut app, "ses_a", "/w", &fs);

        feed(&mut app, "v-a", &fs);

        assert_eq!(app.root(), Path::new("/"));
        let (text, _) = put_text(app.take_context_job());
        assert!(text.ends_with("\n- \"f000\""), "{text}");
    }

    #[test]
    fn send_without_marks_queues_the_cursor_row() {
        let fs = test_fs::flat_fs(3);
        let mut app = flat_app(&fs);
        focus(&mut app, "ses_a", "/w", &fs);

        feed(&mut app, "ja", &fs);

        let (text, files) = put_text(app.take_context_job());
        assert_eq!(files, 1);
        assert!(text.ends_with("\n- \"f001\""), "{text}");
    }

    #[test]
    fn send_lists_all_one_hundred_marks() {
        let fs = test_fs::flat_fs(100);
        let mut app = flat_app(&fs);
        focus(&mut app, "ses_a", "/w", &fs);

        feed(&mut app, "V99Ja", &fs);

        let (text, files) = put_text(app.take_context_job());
        assert_eq!(files, 100);
        assert_eq!(text.lines().filter(|l| l.starts_with("- ")).count(), 100);
    }

    #[test]
    fn clear_queues_a_remove() {
        let fs = test_fs::flat_fs(1);
        let mut app = flat_app(&fs);
        focus(&mut app, "ses_a", "/w", &fs);

        feed(&mut app, "A", &fs);

        assert_eq!(
            app.take_context_job(),
            Some(ContextJob::Remove {
                session: "ses_a".into()
            })
        );
    }

    #[test]
    fn without_a_session_nothing_is_queued() {
        let fs = test_fs::flat_fs(1);
        let mut app = flat_app(&fs);

        for key in ["a", "A"] {
            feed(&mut app, key, &fs);

            assert_eq!(app.take_context_job(), None);
            assert_eq!(app.notice(), Some(Notice::NoSession));
        }
    }

    #[test]
    fn attached_shows_only_for_its_session() {
        let fs = test_fs::flat_fs(1);
        let mut app = flat_app(&fs);
        focus(&mut app, "ses_a", "/w", &fs);

        done(
            &mut app,
            ContextDone::Attached {
                session: "ses_a".into(),
                files: 3,
            },
        );
        assert_eq!(app.attached_files(), Some(3));

        focus(&mut app, "ses_b", "/w", &fs);
        assert_eq!(app.attached_files(), None);
    }

    #[test]
    fn each_session_keeps_its_own_attached_count() {
        let fs = test_fs::flat_fs(1);
        let mut app = flat_app(&fs);
        for (session, files) in [("ses_a", 3), ("ses_b", 5)] {
            focus(&mut app, session, "/w", &fs);
            done(
                &mut app,
                ContextDone::Attached {
                    session: session.into(),
                    files,
                },
            );
        }

        focus(&mut app, "ses_a", "/w", &fs);

        assert_eq!(app.attached_files(), Some(3));
    }

    #[test]
    fn cleared_drops_the_attached_count() {
        let fs = test_fs::flat_fs(1);
        let mut app = flat_app(&fs);
        focus(&mut app, "ses_a", "/w", &fs);
        let session = || "ses_a".to_string();
        done(
            &mut app,
            ContextDone::Attached {
                session: session(),
                files: 3,
            },
        );

        done(&mut app, ContextDone::Cleared { session: session() });

        assert_eq!(app.attached_files(), None);
    }

    #[test]
    fn a_failure_sets_a_readable_notice() {
        let fs = test_fs::flat_fs(1);
        let mut app = flat_app(&fs);

        let flow = done(&mut app, ContextDone::Failed(ContextError::Status(404)));

        assert_eq!(flow, Flow::Redraw);
        assert_eq!(
            app.notice(),
            Some(Notice::ContextFailed(ContextError::Status(404)))
        );
    }
}
