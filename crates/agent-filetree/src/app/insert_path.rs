//! Adding the marked paths, or the cursor row's, to the prompt in the agent's pane.

use agent_filetree::keymap::Action;
use agent_filetree::pane_paste::{Paste, PasteError, paste_paths};

use super::{App, Flow, Notice};

pub(super) const INSERT_PATH: Action = Action {
    name: "insert_path",
    default_keys: &["@"],
    description: "add the path to the prompt",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&INSERT_PATH];

/// Performs `action` when it is one of this module's.
pub(super) fn perform(app: &mut App, action: &Action) -> Option<Flow> {
    if action != &INSERT_PATH {
        return None;
    }
    app.insert_path();

    // Even with no notice: the loop hands the paste over only before a draw.
    Some(Flow::Redraw)
}

/// Shows why a paste did not reach the prompt.
pub(super) fn failed(app: &mut App, error: PasteError) -> Flow {
    app.notice = Some(Notice::PasteFailed(error));
    Flow::Redraw
}

impl App {
    /// The paste the last key queued, handed over once.
    pub fn take_paste(&mut self) -> Option<Paste> {
        self.paste.take()
    }

    fn insert_path(&mut self) {
        let paths = self.picked_paths();
        if paths.is_empty() {
            return;
        }

        let directory = self.session.as_ref().map(|s| s.directory.as_path());
        match paste_paths(&paths, directory) {
            Ok(paste) => self.paste = Some(paste),
            Err(error) => self.notice = Some(Notice::PasteFailed(error)),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use agent_filetree::follow::{Followed, SessionIds, Target};
    use agent_filetree::pane_paste::{PasteKind, Pasted};
    use agent_filetree::tree::{SortOrder, Tree};

    use super::*;
    use crate::app::tests::{app_with_tree, feed};
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs::{self, MemFs};

    fn flat_app(fs: &MemFs) -> App {
        app_with_tree(Tree::new(Path::new("/w"), SortOrder::default(), fs).unwrap())
    }

    fn focus(app: &mut App, directory: &str, fs: &MemFs) {
        let target = Target {
            directory: PathBuf::from(directory),
            session: Some(SessionIds {
                id: "ses_a".into(),
                root: "ses_a".into(),
            }),
            at: 0,
        };
        flow_for_event(app, AppEvent::Followed(Followed::Target(target)), fs);
    }

    #[test]
    fn inserts_every_mark() {
        let fs = test_fs::flat_fs(3);
        let mut app = flat_app(&fs);
        focus(&mut app, "/w", &fs);

        feed(&mut app, "vjjv@", &fs);

        assert_eq!(
            app.take_paste().unwrap().text,
            "\x1b[200~ @f000 \x1b[201~\x1b[200~ @f002 \x1b[201~"
        );
    }

    #[test]
    fn inserts_the_cursor_row_without_marks() {
        let fs = test_fs::flat_fs(3);
        let mut app = flat_app(&fs);
        focus(&mut app, "/w", &fs);

        feed(&mut app, "j@", &fs);

        assert_eq!(app.take_paste().unwrap().text, "\x1b[200~ @f001 \x1b[201~");
    }

    #[test]
    fn paths_follow_the_session_directory_not_the_root() {
        let fs = test_fs::flat_fs(1);
        let mut app = flat_app(&fs);
        focus(&mut app, "/w", &fs);

        feed(&mut app, "v-@", &fs);

        assert_eq!(app.root(), Path::new("/"));
        assert_eq!(app.take_paste().unwrap().text, "\x1b[200~ @f000 \x1b[201~");
    }

    #[test]
    fn without_a_session_the_path_is_absolute() {
        let fs = test_fs::flat_fs(1);
        let mut app = flat_app(&fs);

        feed(&mut app, "@", &fs);

        assert_eq!(
            app.take_paste().unwrap().text,
            "\x1b[200~ @/w/f000 \x1b[201~"
        );
    }

    #[test]
    fn an_empty_tree_queues_nothing() {
        let fs = test_fs::flat_fs(0);
        let mut app = flat_app(&fs);

        feed(&mut app, "@", &fs);

        assert_eq!(app.take_paste(), None);
        assert_eq!(app.notice(), None);
    }

    #[test]
    fn an_unsafe_name_is_refused_at_once() {
        let fs = MemFs {
            dirs: [(PathBuf::from("/w"), vec![test_fs::file("a\x1bb", 1, 1)])].into(),
            ..MemFs::default()
        };
        let mut app = flat_app(&fs);

        feed(&mut app, "@", &fs);

        assert_eq!(app.take_paste(), None);
        assert_eq!(
            app.notice(),
            Some(Notice::PasteFailed(PasteError::UnsafeName))
        );
    }

    #[test]
    fn a_failed_paste_sets_its_notice() {
        let fs = test_fs::flat_fs(1);
        let mut app = flat_app(&fs);

        let failed = Pasted {
            kind: PasteKind::Paths,
            outcome: Err(PasteError::NotSent),
        };

        let flow = flow_for_event(&mut app, AppEvent::Pasted(failed), &fs);

        assert_eq!(flow, Flow::Redraw);
        assert_eq!(app.notice(), Some(Notice::PasteFailed(PasteError::NotSent)));
    }
}
