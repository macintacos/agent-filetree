//! The keys that open what the cursor is on outside the companion.

use std::num::NonZeroUsize;
use std::path::PathBuf;

use agent_filetree::keymap::Action;
use agent_filetree::launch::{Launch, editor_float};
use agent_filetree::rex::Request;
use agent_filetree::tree::{Kind, NodeId};
use agent_filetree_core::{Kind as CallKind, Outcome, WriteKind};

use super::feed::subject_path;
use super::{App, Flow, Notice};

pub(super) const EDIT: Action = Action {
    name: "edit",
    default_keys: &["e"],
    description: "edit the file you are on in your editor, over the window",
};
pub(super) const SHELL: Action = Action {
    name: "shell",
    default_keys: &["t"],
    description: "shell in a split below",
};
const DEFAULT_APP: Action = Action {
    name: "default_app",
    default_keys: &["gx"],
    description: "open with the default app",
};
pub(super) const QUICK_LOOK: Action = Action {
    name: "quick_look",
    default_keys: &["gq"],
    description: "Quick Look",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&EDIT, &SHELL, &DEFAULT_APP, &QUICK_LOOK];

/// Performs `action` when it is one of this module's; with no node under the cursor it
/// does nothing.
pub(super) fn perform(app: &mut App, action: &Action) -> Option<Flow> {
    if action == &EDIT {
        app.edit();
        return Some(Flow::Redraw);
    }

    let build: fn(&App, NodeId, PathBuf) -> Launch = match action {
        a if a == &SHELL => |app, id, path| Launch::Shell {
            dir: shell_dir(app, id, path),
        },
        a if a == &DEFAULT_APP => |_, _, path| Launch::DefaultApp { path },
        a if a == &QUICK_LOOK => |_, _, path| Launch::QuickLook { path },
        _ => return None,
    };
    let Some(id) = app.cursor_node() else {
        return Some(Flow::Continue);
    };

    let path = app.tree.path(id);
    app.launch = Some(build(app, id, path));

    // The loop takes the launch only before a draw.
    Some(Flow::Redraw)
}

/// What the edit key is pressed on.
#[derive(Debug)]
pub(super) struct ToEdit {
    pub(super) path: PathBuf,
    pub(super) line: Option<NonZeroUsize>,
    pub(super) kind: ToEditKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ToEditKind {
    /// A file that is there, as far as is known.
    File,
    /// A file that is no longer there, which an editor would create again.
    Gone,
    /// Anything else, such as a folder, which opens but is not named as a file to edit.
    Other,
}

/// A folder itself; for anything else, the folder holding it.
fn shell_dir(app: &App, id: NodeId, path: PathBuf) -> PathBuf {
    match (app.tree.node(id).kind(), path.parent()) {
        (Kind::Dir, _) | (_, None) => path,
        (_, Some(parent)) => parent.to_owned(),
    }
}

impl App {
    /// Asks Rex for an editor on what the keys are on, started in the tree's root so the editor finds
    /// the project.
    pub(super) fn edit(&mut self) {
        let Some(ToEdit { path, line, kind }) = self.to_edit() else {
            return;
        };
        if kind == ToEditKind::Gone {
            self.notice = Some(Notice::FileIsGone);
            return;
        }
        let Some(float) = editor_float(&self.sections.editor, &path, line, self.root()) else {
            tracing::warn!(path = %path.display(), "can't edit a path that is not UTF-8");
            return;
        };

        self.rex_requests.push(Request::Float(float));
    }

    /// Whether the keys are on a file, for the edit key to be named there.
    pub(super) fn is_on_file(&self) -> bool {
        self.to_edit().is_some_and(|it| it.kind == ToEditKind::File)
    }

    /// Whether the open peek is of a file to edit, whatever has the keys.
    pub(super) fn is_peek_on_file(&self) -> bool {
        self.peeked_row()
            .and_then(|row| self.row_to_edit(row))
            .is_some_and(|it| it.kind == ToEditKind::File)
    }

    fn to_edit(&self) -> Option<ToEdit> {
        if self.is_reviewing() {
            return self.reviewed_to_edit();
        }
        if let Some(hit) = self.grep.hit() {
            return Some(ToEdit {
                path: hit.path.clone(),
                line: Some(hit.line),
                kind: ToEditKind::File,
            });
        }
        if self.is_feed_active() {
            return self.call_to_edit();
        }

        self.row_to_edit(self.cursor())
    }

    /// What the tree's row at `index` shows, at the line its peek or page is on.
    fn row_to_edit(&self, index: usize) -> Option<ToEdit> {
        let row = self.rows.get(index)?;
        let path = self.tree.path(row.id);
        let kind = if row.is_ghost() {
            ToEditKind::Gone
        } else if self.tree.node(row.id).kind() == &Kind::Dir {
            ToEditKind::Other
        } else {
            ToEditKind::File
        };

        Some(ToEdit {
            line: self.preview_line(&path),
            path,
            kind,
        })
    }

    /// What the call under the feed's cursor names, at the line its page is on.
    fn call_to_edit(&self) -> Option<ToEdit> {
        let call = self.feed_line()?;
        let path = subject_path(call, self.root())?;

        let is_delete = call.write_kind == Some(WriteKind::Deleted);
        let names_a_file = matches!(call.kind, CallKind::Read | CallKind::Write);
        let kind = match self.tree.find(path) {
            Some(id) if self.tree.node(id).kind() == &Kind::Dir => ToEditKind::Other,
            Some(_) => ToEditKind::File,
            None if is_delete && call.outcome == Outcome::Succeeded => ToEditKind::Gone,
            None if names_a_file && self.tree.lacks(path) => ToEditKind::Gone,
            // In a folder not read yet.
            None if names_a_file && !is_delete => ToEditKind::File,
            None => ToEditKind::Other,
        };

        Some(ToEdit {
            path: path.to_path_buf(),
            line: self.inspected().and_then(|_| self.page_line()),
            kind,
        })
    }

    /// Hands over the launch a key asked for, once; the loop calls it before each draw.
    pub fn take_launch(&mut self) -> Option<Launch> {
        self.launch.take()
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;
    use std::path::Path;

    use agent_filetree::git_diff::Change;
    use agent_filetree::review::ReviewFile;
    use agent_filetree::tree::Row;
    use agent_filetree_core::{Activity, Kind, Phase, WriteKind};

    use crate::app::feed::tests::{app_with, call};
    use crate::app::preview::tests::{answer, diff_of, launched_edit};
    use crate::app::review::tests::{SPLIT, file, reviewing};
    use crate::app::tests::feed;
    use crate::app::{App, Notice};
    use crate::test_fs::{self, ROOT};

    fn moved_call() -> Activity {
        Activity {
            write_kind: Some(WriteKind::Moved),
            ..call("1", &["gone.rs", "docs/config.md"])
        }
    }

    #[test]
    fn the_feed_edits_the_file_its_call_names() {
        for call in [call("1", &["docs/config.md"]), moved_call()] {
            let mut app = app_with(vec![call]);

            feed(&mut app, "<C-w>je", &test_fs::fixture_fs());

            let expected = (Path::new(ROOT).join("docs/config.md"), None);
            assert_eq!(launched_edit(&mut app), expected);
        }
    }

    #[test]
    fn a_moves_page_shows_and_edits_the_file_where_it_is_now() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(vec![moved_call()]);
        app.set_viewport(20);
        feed(&mut app, "<C-w>j<Space>", &fs);
        let path = Path::new(ROOT).join("docs/config.md");
        assert_eq!(app.page_path(), Some(&*path));
        answer(&mut app, diff_of(&["one", "two"]));
        app.lay_out_inspect(34, 20, 3);

        feed(&mut app, "G]ce", &fs);

        let (edited, line) = launched_edit(&mut app);
        assert_eq!(edited, path);
        assert!(line.is_some());
    }

    #[test]
    fn a_file_that_is_gone_opens_nothing_and_says_so() {
        let fs = test_fs::fixture_fs();
        let delete = |path| Activity {
            kind: Kind::Write,
            write_kind: Some(WriteKind::Deleted),
            ..call("1", &[path])
        };
        let on_call = |call, keys: &str| {
            let mut app = app_with(vec![call]);
            app.set_viewport(20);
            feed(&mut app, keys, &fs);
            app
        };
        let mut in_tree = app_with(vec![delete("gone.rs")]);
        let ghost = in_tree.rows().iter().position(Row::is_ghost);
        let ghost = ghost.expect("the deleted file's row");
        in_tree.view.move_to(ghost, in_tree.tree_lines());

        let gone = ReviewFile {
            change: Change::Deleted,
            ..file("src/b.rs", "@1 \n-one")
        };
        let in_review = reviewing(vec![gone], SPLIT);

        let assert_gone = |mut app: App, place: &str| {
            // A review asks Rex for its place as it opens.
            app.take_rex_requests();

            feed(&mut app, "e", &fs);

            assert_eq!(app.take_rex_requests(), [], "{place}");
            assert_eq!(app.notice(), Some(Notice::FileIsGone), "{place}");
        };
        assert_gone(in_tree, "tree");
        assert_gone(in_review, "review");
        for (call, keys) in [
            (delete("gone.rs"), "<C-w>j"),
            (delete("gone.rs"), "<C-w>j<Space>"),
            // In a folder the tree has not read.
            (delete("docs/new/a.md"), "<C-w>j"),
            (call("1", &["gone.rs"]), "<C-w>j"),
        ] {
            let place = format!("{keys} on {call:?}");
            assert_gone(on_call(call, keys), &place);
        }
    }

    #[test]
    fn a_delete_that_failed_still_edits_its_file() {
        let failed = Activity {
            kind: Kind::Write,
            write_kind: Some(WriteKind::Deleted),
            phase: Phase::Failed,
            ..call("1", &["docs/new/a.md"])
        };
        let mut app = app_with(vec![failed]);

        feed(&mut app, "<C-w>je", &test_fs::fixture_fs());

        let expected = (Path::new(ROOT).join("docs/new/a.md"), None);
        assert_eq!(launched_edit(&mut app), expected);
    }

    #[test]
    fn a_review_comment_edits_its_file_at_its_first_line() {
        let fs = test_fs::fixture_fs();
        let diff = "@7 \n+seven\n+eight\n+nine";
        for (comment, in_list, expected) in [
            ("gg]cjvjc", false, Some(8)),
            ("gg]cjvjc", true, Some(8)),
            ("ggC", false, None),
            ("ggC", true, None),
        ] {
            let mut app = reviewing(vec![file("src/a.rs", diff)], SPLIT);
            feed(&mut app, &format!("{comment}Why<C-s>"), &fs);
            assert!(app.review().is_on_comment());
            if in_list {
                // The list starts with the comments, under their heading.
                feed(&mut app, "gg<Tab>ggj", &fs);
            }
            app.take_rex_requests();

            feed(&mut app, "e", &fs);

            let (path, line) = launched_edit(&mut app);
            assert_eq!(path, Path::new(ROOT).join("src/a.rs"));
            assert_eq!(line.map(NonZeroUsize::get), expected, "{comment} {in_list}");
        }
    }

    #[test]
    fn a_call_that_names_no_file_has_none_to_edit() {
        let mut app = app_with(vec![call("1", &[])]);

        feed(&mut app, "<C-w>je", &test_fs::fixture_fs());

        assert_eq!(app.take_rex_requests(), []);
    }

    #[test]
    fn a_calls_page_edits_its_file_at_the_line_it_is_on() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(vec![call("1", &["README.md"])]);
        app.set_viewport(20);
        feed(&mut app, "<C-w>j<Space>", &fs);
        answer(&mut app, diff_of(&["one", "two"]));
        app.lay_out_inspect(34, 20, 3);

        feed(&mut app, "Ge", &fs);

        let (path, line) = launched_edit(&mut app);
        assert_eq!(path, Path::new(ROOT).join("README.md"));
        assert_eq!(line, app.page_line());
        assert!(line.is_some());
    }
}
