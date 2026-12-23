//! Stepping through the files the agent changed.

use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use agent_filetree::keymap::Action;
use agent_filetree::tree::Fs;
use agent_filetree_core::Badge;

use super::step::Direction;
use super::{App, Flow, Notice};

pub const NEXT_CHANGED: Action = Action {
    name: "next_changed",
    default_keys: &["w"],
    description: "next file the agent changed",
};
pub(super) const PREV_CHANGED: Action = Action {
    name: "prev_changed",
    default_keys: &["b"],
    description: "previous file the agent changed",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&NEXT_CHANGED, &PREV_CHANGED];

/// Performs `action` when it is one of this module's.
pub(super) fn perform(
    app: &mut App,
    action: &Action,
    count: Option<NonZeroUsize>,
    fs: &impl Fs,
) -> Option<Flow> {
    let direction = match action {
        a if a == &NEXT_CHANGED => Direction::Next,
        a if a == &PREV_CHANGED => Direction::Prev,
        _ => return None,
    };
    app.leave_feed();
    let mut files = app.changed_files();
    if files.is_empty() {
        app.notice = Some(Notice::NoAgentFile);
        return Some(Flow::Redraw);
    }

    app.step_through(
        &mut files,
        direction,
        count.map_or(1, NonZeroUsize::get),
        fs,
    );

    Some(Flow::Redraw)
}

impl App {
    /// The files under the root the agent changed, or those it read when it changed none.
    fn changed_files(&self) -> Vec<PathBuf> {
        let badges = self.shown_badges().unwrap_or_default();
        let (read, changed): (Vec<_>, Vec<_>) = badges
            .iter()
            .filter(|(path, _)| self.has_place_for(path))
            .partition(|(_, file)| file.badge == Badge::Read);
        let files = if changed.is_empty() { read } else { changed };

        files.into_iter().map(|(path, _)| path.clone()).collect()
    }

    /// How many files under the root the agent changed in its last turn; `None` when it changed
    /// none, while the turn goes on, and once the user has acted since its end.
    pub(super) fn changed_last_turn(&self) -> Option<usize> {
        let family = self.shown_family()?;
        let turn_end = family.last_turn_end()?;
        let turn_start = family.turn_start();
        if turn_start == Some(turn_end) || self.has_acted_since(turn_end) {
            return None;
        }

        let changed = self
            .shown_badges()?
            .iter()
            .filter(|(path, _)| self.has_place_for(path))
            .filter_map(|(_, file)| file.changed_at)
            .filter(|&at| turn_start.is_none_or(|start| at > start))
            .count();

        (changed > 0).then_some(changed)
    }

    /// Whether the tree can show `path`.
    fn has_place_for(&self, path: &Path) -> bool {
        path.starts_with(self.root()) && !self.tree.hides(path)
    }
}

#[cfg(test)]
mod tests {
    use agent_filetree_core::{Activity, WriteKind};

    use super::*;
    use crate::app::Region;
    use crate::app::shimmer::tests::{ended_edit_of, hear, read_of, touch};
    use crate::app::tests::{app, feed};
    use crate::test_fs::{self, NOW_MS};

    /// The path under the cursor, below the root.
    fn cursor_file(app: &App) -> String {
        let path = app.row_path(app.cursor()).unwrap();
        path.strip_prefix(app.root()).unwrap().display().to_string()
    }

    /// The files the cursor is on after each press in `keys`.
    fn visits(app: &mut App, keys: &[&str]) -> Vec<String> {
        keys.iter()
            .map(|key| {
                feed(app, key, &test_fs::fixture_fs());
                cursor_file(app)
            })
            .collect()
    }

    fn deleted(file: &str, at: u64) -> Activity {
        Activity {
            call_id: "call_delete".into(),
            write_kind: Some(WriteKind::Deleted),
            ..ended_edit_of(file, at)
        }
    }

    #[test]
    fn w_and_b_step_through_changed_files_in_row_order_and_wrap() {
        let mut app = app();
        touch(&mut app, ended_edit_of("README.md", NOW_MS));
        hear(&mut app, read_of("modified.rs", NOW_MS));
        hear(&mut app, ended_edit_of("docs/config.md", NOW_MS));

        assert_eq!(
            visits(&mut app, &["gg", "w", "w", "w", "b"]),
            [
                ".git",
                "docs/config.md",
                "README.md",
                "docs/config.md",
                "README.md"
            ]
        );
        assert_eq!(visits(&mut app, &["gg", "2w"])[1], "README.md");
    }

    #[test]
    fn w_reaches_a_deleted_file_in_a_closed_folder() {
        let mut app = app();
        touch(&mut app, deleted("docs/gone.md", NOW_MS));

        assert_eq!(visits(&mut app, &["gg", "w"])[1], "docs/gone.md");
    }

    #[test]
    fn w_steps_through_the_files_the_agent_read_when_it_changed_none() {
        let mut app = app();
        touch(&mut app, read_of("README.md", NOW_MS));

        assert_eq!(visits(&mut app, &["gg", "w"])[1], "README.md");
    }

    #[test]
    fn w_says_so_when_the_agent_touched_no_file_here() {
        let mut app = app();
        assert_eq!(visits(&mut app, &["j", "w"])[1], "crates");
        assert_eq!(app.notice(), Some(Notice::NoAgentFile));
    }

    #[test]
    fn w_takes_an_open_preview_along() {
        let mut app = app();
        touch(&mut app, ended_edit_of("README.md", NOW_MS));
        hear(&mut app, ended_edit_of("docs/config.md", NOW_MS));

        feed(&mut app, "Gl", &test_fs::fixture_fs());
        app.take_preview_request();

        assert_eq!(visits(&mut app, &["w"]), ["docs/config.md"]);
        assert_eq!(app.active_region(), Region::Preview);
        let previewed = app.take_preview_request().unwrap().path;
        assert_eq!(previewed, app.root().join("docs/config.md"));
    }
}
