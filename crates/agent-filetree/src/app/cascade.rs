//! Lights that start later than their calls: a commit's, which runs down the tree, and a new
//! file's, which waits for the file's row.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use agent_filetree::theme;
use agent_filetree_core::{Badge, Touch};

use super::hands::file_touches;
use super::shimmer::{age_at, shimmer_of};
use super::{App, ShownTouches};

/// How long the rows of the calls that still shimmer wait for their light.
#[derive(Debug, Default)]
pub struct Cascades {
    /// By call, each row that was on screen when a commit landed, and each that came after its
    /// call touched it.
    delays: HashMap<String, HashMap<PathBuf, Duration>>,
    /// The rows yet to come, each with the call that touches it, and when that touch started.
    awaited: HashMap<(String, PathBuf), u64>,
}

impl Cascades {
    /// How long the shimmer of `call_id` waits on the row at `path`: not at all on a row that was
    /// off screen, which joins the pass under way.
    pub fn delay(&self, call_id: &str, path: &Path) -> Duration {
        let rows = self.delays.get(call_id);
        rows.and_then(|rows| rows.get(path))
            .copied()
            .unwrap_or_default()
    }

    /// Whether `touch` still lights the row its light reaches last at `now`, or has yet to reach
    /// it. An icon and name there take `width` cells at most.
    pub(super) fn is_lit(&self, touch: &Touch, width: u16, now: SystemTime) -> bool {
        let rows = self.delays.get(&touch.call_id).into_iter().flatten();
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
    /// starts the light of each awaited row that came, and forgets each call whose light is out.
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
            .filter(|&call_id| !self.cascades.delays.contains_key(call_id))
            .collect();
        let landed: Vec<_> = landed
            .into_iter()
            .map(|call_id| (call_id.to_owned(), self.delays_down(call_id, &touches)))
            .collect();
        let still_lit: HashSet<String> = lit.iter().map(|touch| touch.call_id.clone()).collect();
        let awaited = self.awaited_rows(&touches, now);
        let came: Vec<_> = self
            .cascades
            .awaited
            .iter()
            .filter(|((_, path), _)| !self.lacks_row(path))
            .map(|((call_id, path), &at)| (call_id.clone(), path.clone(), age_at(at, now)))
            .collect();

        let delays = &mut self.cascades.delays;
        delays.retain(|call_id, _| still_lit.contains(call_id));
        delays.extend(landed);
        for (call_id, path, delay) in came {
            delays.entry(call_id).or_default().insert(path, delay);
        }
        self.cascades.awaited = awaited;
    }

    /// Each row that a touch waits for at `now`: its file's, and those of the new folders above.
    fn awaited_rows(
        &self,
        touches: &ShownTouches<'_>,
        now: SystemTime,
    ) -> HashMap<(String, PathBuf), u64> {
        file_touches(touches, self.root())
            .filter(|(path, touch)| self.awaits_row(path, touch, now))
            .flat_map(|(path, touch)| {
                path.ancestors()
                    .take_while(|path| self.lacks_row(path))
                    .map(|path| ((touch.call_id.clone(), path.to_path_buf()), touch.at))
            })
            .collect()
    }

    /// How long each row on screen that `call_id` touches waits for its light, the top one not at
    /// all.
    fn delays_down(&self, call_id: &str, touches: &ShownTouches<'_>) -> HashMap<PathBuf, Duration> {
        let lit: Vec<PathBuf> = self
            .rows_on_screen()
            .map(|row| (self.tree.node(row.id), self.tree.path(row.id)))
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
    use crate::app::hands::tests::{creation_of, fs_with, rescan};
    use crate::app::preview::tests::{answer, diff_of};
    use crate::app::shimmer::tests::{hear, touch};
    use crate::app::tests::{app, app_with_tree, feed};
    use crate::test_fs::{self, Folders, MemFs, NOW_MS, ROOT};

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

    /// An app whose agent creates `file` in a call that starts at the fixture's now and ends
    /// `end` ms later, before the watcher has said so.
    fn created(file: &str, end: u64) -> App {
        let mut app = app();
        app.set_viewport(20);
        touch(&mut app, creation_of(&[file], Phase::Started, NOW_MS));
        app.advance(at(0), &test_fs::fixture_fs());
        hear(
            &mut app,
            creation_of(&[file], Phase::Succeeded, NOW_MS + end),
        );
        app.advance(at(end), &test_fs::fixture_fs());
        app
    }

    #[test]
    fn a_created_files_light_crosses_its_row_from_when_the_row_comes() {
        for end in [50, 60_000] {
            let mut app = created("lib/new.rs", end);
            app.advance(at(end + 250), &test_fs::fixture_fs());

            rescan(&mut app, &fs_with(&["lib/new.rs"]), end + 260);

            // 1.11 s to cross 8 cells, and 0.45 s to settle.
            assert!(app.is_animating(at(end + 1_810)), "ended after {end} ms");
            assert!(!app.is_animating(at(end + 1_830)), "ended after {end} ms");
        }
    }

    #[test]
    fn a_new_folder_the_user_keeps_closed_lights_from_when_its_row_comes() {
        let mut app = created("lib/new.rs", 60_000);
        app.give_to_user();
        app.advance(at(60_250), &test_fs::fixture_fs());

        rescan(&mut app, &fs_with(&["lib/new.rs"]), 60_260);

        let call_id = creation_of(&["lib/new.rs"], Phase::Started, 0).call_id;
        let lib = Path::new(ROOT).join("lib");
        let delay = app.cascades().delay(&call_id, &lib);
        assert_eq!(delay, Duration::from_millis(60_260));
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

    #[test]
    fn a_light_off_screen_asks_for_no_frames_until_its_row_scrolls_into_view() {
        let fs = long_fs();
        let tree = Tree::new(Path::new(ROOT), SortOrder::default(), &fs).unwrap();
        let mut app = app_with_tree(tree);
        app.set_viewport(20);
        let read = |index, at| Activity {
            paths: vec![long_file(index)],
            at,
            ..test_fs::activity(&format!("call_{index}"), Kind::Read, Phase::Started)
        };
        touch(&mut app, read(0, NOW_MS - 600_000));
        // Moving the cursor makes it the user's, so the tree does not scroll to the agent's file.
        feed(&mut app, "j", &fs);

        hear(&mut app, read(25, NOW_MS));
        app.advance(at(0), &fs);
        assert!(!app.is_animating(at(0)));

        feed(&mut app, "G", &fs);
        assert!(app.is_animating(at(0)));
    }

    #[test]
    fn a_pane_where_nothing_was_touched_for_a_while_looks_at_no_row_for_a_light() {
        let mut app = app();
        app.set_viewport(20);
        touch(&mut app, commit(vec![Path::new(ROOT).join("README.md")]));
        app.advance(at(0), &test_fs::fixture_fs());
        // Of a node that only a larger tree has, so looking at one of these panics.
        let unknown = *test_fs::synthetic_tree(Folders::Open)
            .visible_rows()
            .last()
            .unwrap();
        app.rows = vec![unknown; 20];

        assert!(!app.is_animating(at(120_000)));
    }

    #[test]
    fn a_light_under_a_page_over_the_tree_asks_for_no_frames() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        app.set_viewport(20);
        touch(&mut app, commit(vec![Path::new(ROOT).join("README.md")]));
        app.advance(at(0), &fs);
        assert!(app.is_animating(at(0)));

        feed(&mut app, "G<CR>", &fs);

        assert!(app.is_page_covering());
        assert!(!app.is_animating(at(0)));
    }
}
