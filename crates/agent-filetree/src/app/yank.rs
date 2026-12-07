//! Copying the marked paths, or the cursor row's, to the clipboard.

use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use agent_filetree::keymap::Action;

use super::{App, Flow, Notice};

const YANK_RELATIVE: Action = Action {
    name: "yank_relative",
    default_keys: &["y"],
    group: "Marks",
    description: "copy the relative path",
};
const YANK_ABSOLUTE: Action = Action {
    name: "yank_absolute",
    default_keys: &["Y"],
    group: "Marks",
    description: "copy the absolute path",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&YANK_RELATIVE, &YANK_ABSOLUTE];

/// Performs `action` when it is one of this module's.
pub(super) fn perform(app: &mut App, action: &Action) -> Option<Flow> {
    let form = match action {
        a if a == &YANK_RELATIVE => Form::Relative,
        a if a == &YANK_ABSOLUTE => Form::Absolute,
        _ => return None,
    };
    app.yank(form);

    Some(Flow::Redraw)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    /// Relative to the tree's root; a path outside it stays absolute.
    Relative,
    Absolute,
}

/// `paths` in `form`, one per line, as raw bytes.
fn clipboard_text(paths: &[PathBuf], form: Form, root: &Path) -> Vec<u8> {
    let shown = paths.iter().map(|path| match form {
        Form::Relative => path.strip_prefix(root).unwrap_or(path),
        Form::Absolute => path,
    });

    shown
        .map(|path| path.as_os_str().as_bytes())
        .collect::<Vec<_>>()
        .join(&b'\n')
}

impl App {
    /// The bytes the last yank copied, handed over once.
    pub fn take_clipboard(&mut self) -> Option<Vec<u8>> {
        self.clipboard.take()
    }

    /// Copies the marked paths, or the cursor row's when nothing is marked.
    fn yank(&mut self, form: Form) {
        let paths: Vec<PathBuf> = if self.marks.is_empty() {
            self.row_path(self.cursor()).into_iter().collect()
        } else {
            self.marks.iter().map(Path::to_path_buf).collect()
        };
        if paths.is_empty() {
            return;
        }

        self.clipboard = Some(clipboard_text(&paths, form, self.tree.root()));
        self.notice = Some(Notice::Copied(paths.len()));
    }
}

#[cfg(test)]
mod tests {
    use agent_filetree::tree::{SortOrder, Tree};

    use super::*;
    use crate::app::tests::{app, app_with_tree, feed};
    use crate::test_fs::{self, MemFs};

    #[test]
    fn y_copies_the_cursor_rows_relative_path() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        feed(&mut app, "5jy", &fs);

        assert_eq!(app.take_clipboard().unwrap(), b"crates/Cargo.toml");
        assert_eq!(app.notice(), Some(Notice::Copied(1)));
    }

    #[test]
    fn capital_y_copies_the_absolute_path() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        feed(&mut app, "5jY", &fs);

        assert_eq!(
            app.take_clipboard().unwrap(),
            b"/work/agent-filetree/crates/Cargo.toml"
        );
    }

    #[test]
    fn yank_copies_every_marked_path_one_per_line() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        feed(&mut app, "5jvkvGy", &fs);

        assert_eq!(
            String::from_utf8(app.take_clipboard().unwrap()).unwrap(),
            "crates/Cargo.toml\ncrates/core/lib.rs"
        );
        assert_eq!(app.notice(), Some(Notice::Copied(2)));
        assert_eq!(app.marks().len(), 2);
    }

    #[test]
    fn yank_on_an_empty_tree_copies_nothing() {
        let fs = MemFs {
            dirs: [(PathBuf::from("/w"), Vec::new())].into(),
            ..MemFs::default()
        };
        let tree = Tree::new(Path::new("/w"), SortOrder::default(), &fs).unwrap();
        let mut app = app_with_tree(tree);

        feed(&mut app, "y", &fs);

        assert_eq!(app.take_clipboard(), None);
        assert_eq!(app.notice(), None);
    }

    #[test]
    fn the_clipboard_is_taken_once() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        feed(&mut app, "y", &fs);

        assert!(app.take_clipboard().is_some());
        assert_eq!(app.take_clipboard(), None);
    }
}
