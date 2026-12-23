//! A commit's light running down the tree: how long each row on screen waits for it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use agent_filetree::theme;
use agent_filetree_core::{Badge, Touch};

use super::shimmer::shimmer_of;
use super::{App, ShownTouches};

/// For each commit that still shimmers, how long each row that was on screen when it landed waits
/// for its light.
#[derive(Debug, Default)]
pub struct Cascades(HashMap<String, HashMap<PathBuf, Duration>>);

impl Cascades {
    /// How long the shimmer of `call_id` waits on the row at `path`: not at all on a row that was
    /// off screen, which joins the pass under way.
    pub fn delay(&self, call_id: &str, path: &Path) -> Duration {
        let rows = self.0.get(call_id);
        rows.and_then(|rows| rows.get(path))
            .copied()
            .unwrap_or_default()
    }

    /// Whether `touch` still lights the row its light reaches last at `now`, or has yet to reach
    /// it. An icon and name there take `width` cells at most.
    pub(super) fn is_lit(&self, touch: &Touch, width: u16, now: SystemTime) -> bool {
        let rows = self.0.get(&touch.call_id).into_iter().flatten();
        let longest = rows.map(|(_, delay)| *delay).max().unwrap_or_default();

        shimmer_of(touch, now)
            .after(longest)
            .is_none_or(|shimmer| shimmer.is_lit(width))
    }
}

impl App {
    pub fn cascades(&self) -> &Cascades {
        &self.cascades
    }

    /// Times the light of each commit that landed since the last frame down the rows on screen,
    /// and forgets each commit whose light is out.
    pub(super) fn note_cascades(&mut self, now: SystemTime) {
        let Some(touches) = self.shown_touches().filter(|_| self.is_shimmer_on()) else {
            self.cascades = Cascades::default();
            return;
        };
        let lit: Vec<&Touch> = self.lit_touches(&touches, now).collect();

        let landed: HashSet<&str> = lit
            .iter()
            .filter(|touch| touch.badge == Some(Badge::Committed))
            .map(|touch| touch.call_id.as_str())
            .filter(|&call_id| !self.cascades.0.contains_key(call_id))
            .collect();
        let landed: Vec<_> = landed
            .into_iter()
            .map(|call_id| (call_id.to_owned(), self.delays_down(call_id, &touches)))
            .collect();
        let still_lit: HashSet<String> = lit.iter().map(|touch| touch.call_id.clone()).collect();

        self.cascades
            .0
            .retain(|call_id, _| still_lit.contains(call_id));
        self.cascades.0.extend(landed);
    }

    /// How long each row on screen that `call_id` touches waits for its light, the top one not at
    /// all.
    fn delays_down(&self, call_id: &str, touches: &ShownTouches<'_>) -> HashMap<PathBuf, Duration> {
        let lines = self.tree_lines();
        let shown = self.view.offset()..self.view.offset() + self.view.height().get();
        let rows = self.rows.iter().enumerate();
        let lit: Vec<PathBuf> = rows
            .filter(|&(row, _)| shown.contains(&lines.line_of(row)))
            .map(|(_, row)| (self.tree.node(row.id), self.tree.path(row.id)))
            .filter(|(node, path)| {
                let mut on_row = touches.on_row(node, path);
                on_row.any(|touch| touch.call_id == call_id)
            })
            .map(|(_, path)| path)
            .collect();

        let step = theme::cascade_step(lit.len());
        lit.into_iter()
            .zip((0..).map(|index| step * index))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use agent_filetree::tree::{SortOrder, Tree};
    use agent_filetree_core::{Activity, GitAction, Kind, Phase};

    use super::*;
    use crate::app::preview::tests::{answer, diff_of};
    use crate::app::shimmer::tests::touch;
    use crate::app::tests::{app, app_with_tree, feed};
    use crate::test_fs::{self, MemFs, NOW_MS, ROOT};

    const CALL: &str = "call_commit";

    /// The end, at `NOW_MS`, of a commit of `files`, which is when a commit first names them.
    fn commit(files: Vec<PathBuf>) -> Activity {
        Activity {
            git_action: Some(GitAction::Commit),
            paths: files,
            at: NOW_MS,
            ..test_fs::activity(CALL, Kind::Git, Phase::Succeeded)
        }
    }

    fn at(ms: u64) -> SystemTime {
        test_fs::now() + Duration::from_millis(ms)
    }

    fn delay_ms(app: &App, path: &Path) -> u128 {
        app.cascades().delay(CALL, path).as_millis()
    }

    fn long_fs() -> MemFs {
        let files = (0..30).map(|i| test_fs::file(&format!("f{i:03}"), 1, 1));
        MemFs {
            dirs: [(PathBuf::from(ROOT), files.collect())].into(),
            ..MemFs::default()
        }
    }

    /// A root of thirty files, twenty of them on screen, once a commit of all thirty lands.
    fn long_commit() -> App {
        let fs = long_fs();
        let tree = Tree::new(Path::new(ROOT), SortOrder::default(), &fs).unwrap();
        let mut app = app_with_tree(tree);
        app.set_viewport(20);
        touch(&mut app, commit((0..30).map(long_file).collect()));
        app.advance(at(0), &fs);
        app
    }

    fn long_file(index: usize) -> PathBuf {
        Path::new(ROOT).join(format!("f{index:03}"))
    }

    #[test]
    fn a_commits_light_reaches_each_row_on_screen_after_the_one_above() {
        let mut app = app();
        app.set_viewport(20);
        let files = ["README.md", "docs/config.md", "AGENTS.md"];
        let files = files.map(|file| Path::new(ROOT).join(file));
        touch(&mut app, commit(files.to_vec()));

        app.advance(at(0), &test_fs::fixture_fs());

        // `docs` is closed, so its row stands for the file inside it.
        let rows = ["docs", "AGENTS.md", "README.md"];
        let delays = rows.map(|row| delay_ms(&app, &Path::new(ROOT).join(row)));
        assert_eq!(delays, [0, 120, 240]);
    }

    #[test]
    fn the_last_row_on_screen_lights_within_1200_ms_of_the_first() {
        let app = long_commit();

        assert_eq!(delay_ms(&app, &long_file(0)), 0);
        assert_eq!(delay_ms(&app, &long_file(1)), 63);
        assert!((1_190..=1_200).contains(&delay_ms(&app, &long_file(19))));
    }

    #[test]
    fn a_peek_leaves_the_rows_it_pushes_off_screen_out_of_the_pass() {
        let fs = long_fs();
        let tree = Tree::new(Path::new(ROOT), SortOrder::default(), &fs).unwrap();
        let mut app = app_with_tree(tree);
        app.set_viewport(20);
        feed(&mut app, "l", &fs);
        answer(&mut app, diff_of(&["new"]));
        let pushed = app.tree_lines().len() - app.rows().len();
        assert!(pushed > 0, "no peek is open");

        touch(&mut app, commit((0..30).map(long_file).collect()));
        app.advance(at(0), &fs);

        let delays = [19 - pushed, 20 - pushed].map(|row| delay_ms(&app, &long_file(row)));
        assert!(delays[0] > 0, "the last row on screen waits its turn");
        assert_eq!(delays[1], 0, "the row below it has none");
    }

    #[test]
    fn a_row_that_scrolls_in_joins_the_pass_under_way() {
        let fs = long_fs();
        let mut app = long_commit();
        let last = delay_ms(&app, &long_file(19));

        feed(&mut app, "G", &fs);
        app.advance(at(300), &fs);

        assert_eq!(delay_ms(&app, &long_file(25)), 0);
        assert_eq!(delay_ms(&app, &long_file(19)), last);
    }

    #[test]
    fn the_frames_last_until_the_last_row_is_at_rest() {
        let mut app = app();
        app.set_viewport(20);
        let files = ["README.md", "AGENTS.md"].map(|file| Path::new(ROOT).join(file));
        touch(&mut app, commit(files.to_vec()));
        app.advance(at(0), &test_fs::fixture_fs());

        // 120 ms after the first, 1.28 s to cross 11 cells, and 0.45 s to settle.
        assert!(app.is_animating(at(1_840)));
        assert!(!app.is_animating(at(1_860)));
    }

    #[test]
    fn a_commit_is_forgotten_once_its_light_is_out() {
        let mut app = long_commit();

        app.advance(at(4_000), &long_fs());

        assert_eq!(delay_ms(&app, &long_file(19)), 0);
    }

    #[test]
    fn an_edit_of_several_files_lights_them_at_once() {
        let mut app = app();
        app.set_viewport(20);
        let files = ["README.md", "AGENTS.md"].map(|file| Path::new(ROOT).join(file));
        let patch = Activity {
            paths: files.to_vec(),
            at: NOW_MS,
            ..test_fs::activity(CALL, Kind::Write, Phase::Succeeded)
        };
        touch(&mut app, patch);

        app.advance(at(0), &test_fs::fixture_fs());

        assert_eq!(files.map(|file| delay_ms(&app, &file)), [0, 0]);
    }
}
