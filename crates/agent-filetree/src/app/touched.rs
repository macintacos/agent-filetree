//! Showing every file, or only those the agent touched in the shown session.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

use agent_filetree::keymap::Action;
use agent_filetree::tree::Fs;

use super::{App, Cause, Flow, Notice};

pub const TOGGLE_TOUCHED: Action = Action {
    name: "toggle_touched",
    default_keys: &["T"],
    description: "all files, or only those the agent touched",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&TOGGLE_TOUCHED];

/// Performs `action` when it is this module's: shows the touched files alone, or every file again.
/// With none touched it only says so.
pub(super) fn perform(app: &mut App, action: &Action, fs: &impl Fs) -> Option<Flow> {
    if action != &TOGGLE_TOUCHED {
        return None;
    }

    if app.is_touched_only() {
        app.show_all_files(fs);
    } else {
        app.note_ignored(fs);
        if app.has_touched_files() {
            app.touched = Some(BTreeSet::new());
            app.cut_to_touched(fs);
            app.repeat_search();
        } else {
            app.notice = Some(Notice::NoAgentFile);
        }
    }

    Some(Flow::Redraw)
}

impl App {
    /// Whether the tree shows only the files the agent touched.
    pub fn is_touched_only(&self) -> bool {
        self.touched.is_some()
    }

    /// The files under the root the shown session read, changed or committed, and those a running
    /// call reads or changes, less those `[activity]` or the tree's names hide.
    pub fn touched_files(&self) -> BTreeSet<&Path> {
        self.each_touched_file().collect()
    }

    /// Whether [`Self::touched_files`] has any, without listing them all.
    pub fn has_touched_files(&self) -> bool {
        self.each_touched_file().next().is_some()
    }

    /// The files of [`Self::touched_files`], some of them twice.
    fn each_touched_file(&self) -> impl Iterator<Item = &Path> {
        let badged = self
            .shown_family()
            .into_iter()
            .flat_map(|family| &family.badges)
            .filter(|(path, file)| self.sections.activity.shows_file(&self.tree, path, file))
            .map(|(path, _)| path.as_path());
        // A running call has yet to leave its badge, and a failed one has none to leave.
        let running = std::iter::once_with(|| self.shown_touches())
            .flatten()
            .flat_map(|touches| {
                touches
                    .rows
                    .iter()
                    .filter(move |(path, row)| {
                        !touches.leaves_out(path)
                            && row.iter().any(|touch| touches.shows_file_touch(touch))
                    })
                    .map(|(path, _)| path.as_path())
            });

        badged
            .chain(running)
            .filter(|path| self.has_place_for(path))
    }

    /// Brings a tree that shows only touched files up to those touched since, on a new root too.
    pub(super) fn cut_to_touched(&mut self, fs: &impl Fs) {
        let Some(shown) = &self.touched else {
            return;
        };
        let files: BTreeSet<PathBuf> = self
            .touched_files()
            .into_iter()
            .map(Path::to_path_buf)
            .collect();
        if self.tree.is_cut() && *shown == files {
            return;
        }

        if let Err(error) = self.tree.show_only(files.iter().map(PathBuf::as_path), fs) {
            tracing::warn!(%error, "listing a touched file's folder failed");
        }
        self.touched = Some(files);
        self.refresh_rows(Cause::User(self.cursor_node()));
    }

    /// Shows every file again, with the folders as they were before the touched ones showed alone.
    fn show_all_files(&mut self, fs: &impl Fs) {
        self.touched = None;
        self.tree.show_all(fs);
        // A file touched meanwhile opens its folders again.
        self.shimmer.revealed.clear();
        self.refresh_rows(Cause::User(self.cursor_node()));
        self.repeat_search();
    }

    /// [`Tree::reveal`](agent_filetree::tree::Tree::reveal), showing every file again when the tree
    /// shows only touched ones and `path` is not among them.
    pub(super) fn reveal(&mut self, path: &Path, fs: &impl Fs) -> io::Result<Option<usize>> {
        if self.tree.cuts(path) && !self.tree.hides(path) {
            self.show_all_files(fs);
        }

        self.tree.reveal(path, fs)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::app::shimmer::tests::{ended_edit_of, hear, read_of, started_edit_of, touch};
    use crate::app::tests::{app, app_with_config, feed};
    use crate::test_fs::{self, MemFs, NOW_MS, ROOT};

    fn rows(app: &App) -> Vec<String> {
        app.rows()
            .iter()
            .map(|row| app.tree().row_name(row).to_string_lossy().into_owned())
            .collect()
    }

    /// An app whose agent read `docs/config.md` and edited `README.md`, a minute ago.
    fn touched_app(config: &str) -> (App, MemFs) {
        let mut app = app_with_config(config);
        touch(&mut app, read_of("docs/config.md", NOW_MS - 60_000));
        hear(&mut app, ended_edit_of("README.md", NOW_MS - 60_000));
        (app, test_fs::fixture_fs())
    }

    #[test]
    fn t_shows_the_touched_files_alone_and_then_every_file_as_before() {
        let (mut app, fs) = touched_app("");
        let before = rows(&app);

        feed(&mut app, "T", &fs);
        assert!(app.is_touched_only());
        assert_eq!(rows(&app), ["docs", "config.md", "README.md"]);

        feed(&mut app, "T", &fs);
        assert!(!app.is_touched_only());
        assert_eq!(rows(&app), before);
    }

    #[test]
    fn with_nothing_touched_t_keeps_every_file_and_says_why() {
        let mut app = app();
        let before = rows(&app);

        feed(&mut app, "T", &test_fs::fixture_fs());

        assert!(!app.is_touched_only());
        assert_eq!(rows(&app), before);
        assert_eq!(app.notice(), Some(Notice::NoAgentFile));
    }

    #[test]
    fn t_leaves_out_an_old_touch_that_only_a_repo_below_the_root_ignores() {
        let mut fs = test_fs::fixture_fs();
        for (file, holds) in [("crates/.git/HEAD", ""), ("crates/.gitignore", "core/\n")] {
            fs.files.insert(Path::new(ROOT).join(file), holds.into());
        }
        let mut app = app();
        touch(&mut app, read_of("crates/core/lib.rs", NOW_MS - 60_000));

        feed(&mut app, "T", &fs);
        assert_eq!(app.notice(), Some(Notice::NoAgentFile));

        hear(&mut app, ended_edit_of("README.md", NOW_MS - 60_000));
        feed(&mut app, "T", &fs);
        assert_eq!(rows(&app), ["README.md"]);
    }

    #[test]
    fn a_file_joins_as_its_call_starts_and_goes_when_the_call_fails() {
        let (mut app, fs) = touched_app("");
        feed(&mut app, "T", &fs);
        let now = test_fs::now();

        let started = agent_filetree_core::Activity {
            call_id: "call_next".into(),
            ..started_edit_of("modified.rs", NOW_MS)
        };
        hear(&mut app, started.clone());
        app.advance(now, &fs);
        assert!(rows(&app).contains(&"modified.rs".to_owned()));

        let failed = agent_filetree_core::Activity {
            phase: agent_filetree_core::Phase::Failed,
            ..started
        };
        hear(&mut app, failed);
        app.advance(now, &fs);
        assert!(!rows(&app).contains(&"modified.rs".to_owned()));
    }

    #[test]
    fn auto_collapse_waits_while_touched_files_show_alone() {
        let (mut app, fs) = touched_app("[auto_collapse]\nenabled = true\n");
        app.advance(test_fs::now(), &fs);
        feed(&mut app, "T", &fs);
        let later = test_fs::now() + Duration::from_hours(1);

        app.advance(later, &fs);

        assert_eq!(rows(&app), ["docs", "config.md", "README.md"]);
        assert_eq!(app.next_collapse(later), None);
    }

    #[test]
    fn going_to_an_untouched_file_shows_every_file() {
        let (mut app, fs) = touched_app("");
        feed(&mut app, "T", &fs);
        let path = Path::new(ROOT).join("modified.rs");

        app.reveal(&path, &fs).unwrap();

        assert!(!app.is_touched_only());
        assert!(app.tree().shows(&path));
    }

    #[test]
    fn a_new_root_shows_its_touched_files_alone_too() {
        let (mut app, fs) = touched_app("");
        feed(&mut app, "T", &fs);

        assert!(app.re_root(&Path::new(ROOT).join("docs"), None, &fs));
        app.advance(test_fs::now(), &fs);

        assert_eq!(rows(&app), ["config.md"]);
    }
}
