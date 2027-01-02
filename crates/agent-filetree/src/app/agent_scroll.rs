//! When the view goes to the files the agent works on, and how long it stays with them.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use agent_filetree::theme::shimmer::AFTERGLOW;
use agent_filetree::tree::{NodeId, RowKey};
use agent_filetree_core::Touch;

use super::hands::CONTEXT;
use super::shimmer::{due_in, is_followed, late_touches, widest_name};
use super::{App, ShownTouches, epoch_millis};

/// How long the view stays once the last light in it stops moving, so that it doesn't chase an agent
/// that goes from file to file.
const QUIET: Duration = Duration::from_secs(1);

/// What the view remembers of the agent's work between frames.
#[derive(Debug, Default)]
pub(super) struct AgentScroll {
    /// When a file in view was last being worked on, or the view last came to one.
    last_live: Option<SystemTime>,
    /// When `f` last went to a file. The view doesn't leave it for work that had ended by then.
    asked_at: Option<SystemTime>,
    /// The rows in view that the agent worked on at the last frame, the one to keep first.
    rows_at_work: Vec<RowKey>,
}

impl AgentScroll {
    /// Notes that `f` went to a file at `now`.
    pub(super) fn note_asked(&mut self, now: SystemTime) {
        self.last_live = Some(now);
        self.asked_at = Some(now);
    }

    /// Forgets the rows at work, whose keys name nodes of a tree that is gone.
    pub(super) fn forget_rows(&mut self) {
        self.rows_at_work.clear();
    }
}

impl App {
    /// How long until the view goes to work that is out of it, zero when it goes now; `None` while
    /// there is none, or while only input can let it.
    pub(super) fn next_scroll(&self, now: SystemTime) -> Option<Duration> {
        let until_turn = self
            .agent_turn_in(now)
            .filter(|_| !self.has_users_view() && !self.is_tree_covered())?;
        let quiet_left = self
            .agent_scroll
            .last_live
            .and_then(|last| (last + QUIET).duration_since(now).ok());
        let wait = until_turn.max(quiet_left.unwrap_or_default());

        // Finding the rows costs too much for every frame of a wait.
        let has_work = if wait.is_zero() {
            !self.work_out_of_view(now).is_empty()
        } else {
            self.may_have_work_out_of_view(now)
        };
        has_work.then_some(wait)
    }

    /// Scrolls to the agent's newest work when none of it is in view, nothing in view has been
    /// worked on for `QUIET`, and the tree is the agent's. The cursor stays on its row.
    pub(super) fn scroll_to_work(&mut self, now: SystemTime) {
        self.agent_scroll.rows_at_work = self.rows_at_work(now);
        if !self.agent_scroll.rows_at_work.is_empty() {
            self.agent_scroll.last_live = Some(now);
        }
        if self.next_scroll(now) != Some(Duration::ZERO) {
            return;
        }

        let rested_at = self.offset();
        self.center_on(&self.work_out_of_view(now));
        self.glide_from(rested_at, now);
        self.agent_scroll.last_live = Some(now);
        self.agent_scroll.rows_at_work = self.rows_at_work(now);
    }

    /// The rows that keep their line before the cursor's as rows come and go, the first of them
    /// that stays: those the agent works on, while the tree is the agent's.
    pub(super) fn rows_to_keep(&self) -> impl Iterator<Item = usize> {
        self.agent_scroll
            .rows_at_work
            .iter()
            .filter(|_| !self.is_tree_users())
            .filter_map(|&key| self.row_with(key))
    }

    /// The rows in view of the files the agent works on at `now`, or whose light has yet to stop
    /// moving, the one whose call ends last first, so those still at work come before the others.
    /// What git ignores doesn't count, or a long build would keep the view.
    fn rows_at_work(&self, now: SystemTime) -> Vec<RowKey> {
        let Some(touches) = self.shown_touches() else {
            return Vec::new();
        };
        if late_touches(&touches, self.root(), now).next().is_none() {
            return Vec::new();
        }

        let mut rows: Vec<_> = self
            .rows_on_screen()
            .filter_map(|row| {
                let path = self.tree.path(row.id);
                if touches.leaves_out(&path) {
                    return None;
                }
                let width = widest_name(&self.tree.row_name(row));
                let is_live = |touch: &Touch| {
                    if !self.is_shimmer_on() {
                        return is_followed(touch, now);
                    }
                    let light = self.cascades.shimmer(touch, &path, now);
                    light.is_none_or(|light| light.is_moving(width))
                };

                let ends = touches
                    .on_row(row, &path)
                    .filter(|(_, touch)| is_live(touch) && touches.is_lighting(touch))
                    .map(|(_, touch)| touch.ended_at());
                Some((ends.max()?, row.key()))
            })
            .collect();
        rows.sort_by_key(|&(ended_at, _)| ended_at);

        // Of those that end together, as all running calls do, the lowest row comes first.
        rows.into_iter().rev().map(|(_, key)| key).collect()
    }

    /// The agent's work at `now`, the newest first: what it works on, or what still glows from it,
    /// less what had ended when `f` last went to a file.
    fn work<'a>(
        &self,
        touches: &'a ShownTouches<'a>,
        now: SystemTime,
    ) -> Vec<(&'a PathBuf, &'a Touch)> {
        let asked_at = self.agent_scroll.asked_at.map_or(0, epoch_millis);
        let mut work: Vec<_> = late_touches(touches, touches.root, now)
            .filter(|(_, touch)| touch.ended_at() > asked_at)
            .filter(|(_, touch)| !due_in(touch.ended_at(), AFTERGLOW, now).is_zero())
            .collect();
        // A call that runs has yet to end, so it comes before every one that has.
        work.sort_by_key(|(_, touch)| Reverse(touch.ended_at()));

        work
    }

    /// Whether the view goes to the file at `path` for `touch`, once the file has a row.
    fn draws_view(&self, touches: &ShownTouches<'_>, path: &Path, touch: &Touch) -> bool {
        touches.shows(touch)
            && touches.is_lighting(touch)
            && !touches.leaves_out(path)
            && !self.lacks_row(path)
    }

    /// Whether the agent has work and no row in view shows any of the newest. It looks at the rows
    /// in view alone, so the work may still turn out to have no row out of it.
    fn may_have_work_out_of_view(&self, now: SystemTime) -> bool {
        let Some(touches) = self.shown_touches() else {
            return false;
        };
        let work = self.work(&touches, now);
        let newest = work
            .iter()
            .find(|(path, touch)| self.draws_view(&touches, path, touch));
        let Some(newest) = newest.map(|(_, touch)| touch.ended_at()) else {
            return false;
        };

        !self.rows_on_screen().any(|row| {
            let path = self.tree.path(row.id);
            touches
                .on_row(row, &path)
                .filter(|(_, touch)| touch.ended_at() == newest)
                .any(|(path, touch)| self.draws_view(&touches, path, touch))
        })
    }

    /// The rows out of view of the files that the agent works on at `now`, or that still glow from
    /// it, the newest work first; empty while any of the newest is in view.
    fn work_out_of_view(&self, now: SystemTime) -> Vec<usize> {
        let Some(touches) = self.shown_touches() else {
            return Vec::new();
        };
        if !self.may_have_work_out_of_view(now) {
            return Vec::new();
        }

        let rows_by_node: HashMap<NodeId, usize> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| !row.is_rest())
            .flat_map(|(index, row)| self.tree.nodes_on(row).map(move |id| (id, index)))
            .collect();
        let row_of = |path: &Path| match self.tree.find(path) {
            Some(id) => rows_by_node.get(&id).copied(),
            None => self.row_of(path),
        };
        let mut work: Vec<_> = self
            .work(&touches, now)
            .into_iter()
            .filter(|(path, touch)| self.draws_view(&touches, path, touch))
            .filter_map(|(path, touch)| {
                Some((touch.ended_at(), self.row_standing_by(path, row_of)?))
            })
            .collect();
        work.sort_by_key(|&(ended_at, row)| (Reverse(ended_at), row));

        let newest = work.first().map(|&(ended_at, _)| ended_at);
        let is_newest_in_view = work
            .iter()
            .take_while(|&&(ended_at, _)| Some(ended_at) == newest)
            .any(|&(_, row)| self.way_off_screen(row).is_none());
        if is_newest_in_view {
            return Vec::new();
        }

        work.into_iter()
            .map(|(_, row)| row)
            .filter(|&row| self.way_off_screen(row).is_some())
            .collect()
    }

    /// Scrolls so that the first of `rows` is in view, with its folder and as many of the others as
    /// fit with `CONTEXT` around them, and the room left over is the same above and below them.
    fn center_on(&mut self, rows: &[usize]) {
        let Some((&first, others)) = rows.split_first() else {
            return;
        };
        let (lines, height) = (self.tree_lines(), self.view.height().get());

        let (top, bottom) = self
            .folder_row(first)
            .into_iter()
            .chain(others.iter().copied())
            .fold((first, first), |(top, bottom), row| {
                let (up, down) = (top.min(row), bottom.max(row));
                let fits = lines.end_of(down) - lines.line_of(up) + 2 * CONTEXT <= height;
                if fits { (up, down) } else { (top, bottom) }
            });

        let room = height.saturating_sub(lines.end_of(bottom) - lines.line_of(top));
        self.scroll_row_to(top, room / 2);
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use agent_filetree::follow::Followed;
    use agent_filetree::theme::{AGENT_SCROLLS, GLIDES, GlyphSet};
    use agent_filetree::tree::{DirEntry, SortOrder, Tree};
    use agent_filetree_core::{Activity, Kind, Phase};
    use crossterm::event::{KeyModifiers, MouseEvent, MouseEventKind};
    use ratatui::layout::Rect;

    use super::*;
    use crate::app::hands::tests::{blur, mouse, rescan};
    use crate::app::preview::tests::done;
    use crate::app::{AppEvent, flow_for_event, flow_for_mouse};
    use crate::test_fs::{self, MemFs, NOW_MS};

    const HEIGHT: usize = 10;
    /// How many milliseconds apart a test draws the frames of a long wait.
    const FRAME_STEP: usize = 50;

    /// `/w`, which holds a folder of nine files, `docs`, above sixty files.
    fn fs() -> MemFs {
        let mut fs = test_fs::flat_fs(60);
        let root = fs.dirs.get_mut(Path::new("/w")).unwrap();
        root.push(test_fs::dir("docs", 0));
        let docs = ('a'..='i').map(|name| test_fs::file(&format!("{name}.md"), 1, 1));
        fs.dirs.insert("/w/docs".into(), docs.collect());
        fs
    }

    /// An app on `/w` that shows ten rows and follows a session there, with the cursor on the first.
    fn app_with(config: &str) -> App {
        let tree = Tree::new(Path::new("/w"), SortOrder::default(), &fs()).unwrap();
        let mut app = App::new(tree, GlyphSet::Nerd, test_fs::sections(config));
        app.set_viewport(HEIGHT);
        app.set_areas(Rect::new(0, 0, 40, 10), None);
        let session = AppEvent::Followed(test_fs::shows("ses_a", "/w"));
        flow_for_event(&mut app, session, &fs());
        draw(&mut app, 0);
        app
    }

    fn app() -> App {
        app_with("")
    }

    /// Brings `app` up to the frame `millis` after the fixture's now.
    fn draw(app: &mut App, millis: u64) {
        app.advance(test_fs::now() + Duration::from_millis(millis), &fs());
    }

    /// Hears that the read `id` of `files` reached `phase`, `millis` after the fixture's now.
    fn hear(app: &mut App, id: &str, files: &[&str], phase: Phase, millis: u64) {
        let activity = Activity {
            paths: files
                .iter()
                .map(|file| Path::new("/w").join(file))
                .collect(),
            location: "/w".into(),
            at: NOW_MS + millis,
            ..test_fs::activity(id, Kind::Read, phase)
        };
        let heard = AppEvent::Followed(Followed::Activity(vec![activity]));
        flow_for_event(app, heard, &fs());
    }

    /// Hears a quick read of `file`.
    fn read(app: &mut App, file: &str, millis: u64) {
        hear(app, file, &[file], Phase::Succeeded, millis);
    }

    fn press(app: &mut App, keys: &str) {
        crate::app::tests::feed(app, keys, &fs());
    }

    /// Brings `app` up to each frame from `from` until `to`.
    fn play(app: &mut App, from: u64, to: u64) {
        for millis in (from..to).step_by(FRAME_STEP) {
            draw(app, millis);
        }
    }

    fn is_in_view(app: &App, file: &str) -> bool {
        line(app, file).is_some_and(|line| line < app.view.height().get())
    }

    /// How many lines below the first on screen `file` is; `None` when it is above it.
    fn line(app: &App, file: &str) -> Option<usize> {
        let row = app.row_of(&Path::new("/w").join(file)).unwrap();
        app.tree_lines().line_of(row).checked_sub(app.offset())
    }

    /// The listings of `/w` once `added` is in it too.
    fn fs_with(added: DirEntry) -> MemFs {
        let mut fs = fs();
        fs.dirs.get_mut(Path::new("/w")).unwrap().push(added);
        fs
    }

    /// Draws every frame from `from` until `file` is in view, and returns when that is, in
    /// milliseconds after the fixture's now; `None` when it isn't by `to`.
    fn comes_into_view(app: &mut App, file: &str, from: u64, to: u64) -> Option<u64> {
        (from..=to).step_by(FRAME_STEP).find(|&millis| {
            draw(app, millis);
            is_in_view(app, file)
        })
    }

    #[test]
    fn a_file_out_of_view_comes_into_it_as_the_agent_starts_on_it() {
        for file in ["f030", "f059", "docs/b.md"] {
            let mut app = app();
            press(&mut app, if file == "docs/b.md" { "G" } else { "gg" });
            blur(&mut app);
            draw(&mut app, 1_000);
            let cursor = app.cursor_node();

            hear(&mut app, "1", &[file], Phase::Started, 5_000);
            draw(&mut app, 5_000);

            assert!(is_in_view(&app, file), "{file}");
            assert_eq!(app.cursor_node(), cursor, "{file}");
        }
    }

    #[test]
    fn the_view_centres_all_files_of_a_call_that_fit_in_it() {
        let mut app = app();

        hear(&mut app, "1", &["f030", "f035", "f037"], Phase::Started, 0);
        draw(&mut app, 0);

        // `docs` is above `f000`, so the six rows from `f030` on start at 31, and four are left.
        // With `f037` only two would be, too few to see what is around the files.
        assert_eq!(app.offset(), 29);
    }

    #[test]
    fn a_pane_of_any_height_gets_to_the_agents_file_at_once() {
        for height in 1..=HEIGHT {
            for file in ["f030", "f059", "docs/b.md"] {
                let mut app = app();
                press(&mut app, if file == "docs/b.md" { "G" } else { "gg" });
                blur(&mut app);
                app.set_viewport(height);
                draw(&mut app, 1_000);

                read(&mut app, file, 5_000);
                draw(&mut app, 5_000);

                let now = test_fs::now() + Duration::from_millis(5_000);
                assert_eq!(app.next_scroll(now), None, "{file} in {height}");
            }
        }
    }

    #[test]
    fn files_the_view_has_shown_have_no_part_in_where_it_goes() {
        let mut app = app();
        read(&mut app, "f020", 0);
        draw(&mut app, 0);
        read(&mut app, "f015", 3_000);

        assert!(comes_into_view(&mut app, "f015", 3_000, 5_000).is_some());

        // The row, 16, has four rows above it and five below. With `f020`, which fits too, the view
        // would start at 14.
        assert_eq!(app.offset(), 12);
    }

    #[test]
    fn the_view_stays_a_second_on_files_that_only_glow_when_it_comes_to_them() {
        let mut app = app();
        press(&mut app, "j");
        read(&mut app, "f040", 0);
        draw(&mut app, 0);
        blur(&mut app);
        draw(&mut app, 5_000);
        assert!(is_in_view(&app, "f040"));

        hear(&mut app, "1", &["f010"], Phase::Started, 5_100);

        let moved = comes_into_view(&mut app, "f010", 5_100, 10_000);
        assert_eq!(moved, Some(6_000));
    }

    #[test]
    fn f_stays_on_its_file_and_not_on_one_whose_later_work_had_ended() {
        for (newer, kind) in [
            ("a read that took longer", Kind::Read),
            ("a search", Kind::Search),
        ] {
            let mut app = app();
            press(&mut app, "j");
            let elsewhere = |phase, millis| Activity {
                paths: vec!["/w/f050".into()],
                location: "/w".into(),
                at: NOW_MS + millis,
                ..test_fs::activity("elsewhere", kind, phase)
            };
            let calls = [
                elsewhere(Phase::Started, 0),
                elsewhere(Phase::Succeeded, 3_000),
            ];
            let [started, ended] = calls.map(|call| Followed::Activity(vec![call]));
            flow_for_event(&mut app, AppEvent::Followed(started), &fs());
            hear(&mut app, "1", &["f020"], Phase::Started, 1_000);
            hear(&mut app, "1", &["f020"], Phase::Succeeded, 1_100);
            flow_for_event(&mut app, AppEvent::Followed(ended), &fs());
            play(&mut app, 0, 7_000);

            press(&mut app, "f");

            for millis in (7_000..12_000).step_by(FRAME_STEP) {
                draw(&mut app, millis);
                assert!(is_in_view(&app, "f020"), "{newer}, {millis}");
            }
            assert_eq!(app.row_of(Path::new("/w/f020")), Some(app.cursor()));
        }
    }

    #[test]
    fn the_view_stays_a_second_on_the_file_f_went_to_before_it_goes_to_new_work() {
        let mut app = app();
        read(&mut app, "f020", 0);
        press(&mut app, "j");
        play(&mut app, 0, 4_000);
        press(&mut app, "f");
        draw(&mut app, 4_000);
        assert!(is_in_view(&app, "f020"));

        hear(&mut app, "1", &["f050"], Phase::Started, 4_300);

        let moved = comes_into_view(&mut app, "f050", 4_300, 10_000);
        assert_eq!(moved, Some(5_000));
    }

    #[test]
    fn a_files_folder_comes_into_view_with_it() {
        let mut app = app();
        press(&mut app, "lG");
        blur(&mut app);
        draw(&mut app, 1_000);

        read(&mut app, "docs/e.md", 5_000);
        draw(&mut app, 5_000);

        assert!(is_in_view(&app, "docs") && is_in_view(&app, "docs/e.md"));
    }

    #[test]
    fn the_view_stays_a_second_past_the_last_light_in_it() {
        let mut app = app();
        read(&mut app, "f020", 0);
        draw(&mut app, 0);
        read(&mut app, "f050", 100);

        let moved = comes_into_view(&mut app, "f050", 100, 5_000);

        // The light over six cells takes 1 s to cross them and 0.45 s to settle.
        assert!(
            moved.is_some_and(|at| (2_400..=2_550).contains(&at)),
            "{moved:?}"
        );
    }

    #[test]
    fn the_view_stays_while_a_call_runs_on_a_file_in_it() {
        let mut app = app();
        hear(&mut app, "1", &["f020"], Phase::Started, 0);
        draw(&mut app, 0);
        hear(&mut app, "2", &["f050"], Phase::Started, 100);

        assert_eq!(comes_into_view(&mut app, "f050", 100, 20_000), None);

        hear(&mut app, "1", &["f020"], Phase::Succeeded, 20_000);
        let moved = comes_into_view(&mut app, "f050", 20_000, 30_000);
        assert!(moved.is_some_and(|at| at >= 21_000), "{moved:?}");
    }

    #[test]
    fn the_view_goes_to_the_newest_work_and_not_to_what_it_missed() {
        let mut app = app();
        read(&mut app, "f020", 0);
        draw(&mut app, 0);
        read(&mut app, "f059", 300);
        read(&mut app, "f040", 600);

        assert!(comes_into_view(&mut app, "f040", 600, 5_000).is_some());
        assert_eq!(comes_into_view(&mut app, "f059", 5_000, 20_000), None);
    }

    #[test]
    fn the_view_stays_on_the_newest_work_while_older_work_still_glows_elsewhere() {
        let mut app = app();
        read(&mut app, "f050", 0);
        read(&mut app, "f020", 300);
        draw(&mut app, 300);
        assert!(is_in_view(&app, "f020"));
        let offset = app.offset();

        assert_eq!(comes_into_view(&mut app, "f050", 300, 20_000), None);
        assert_eq!(app.offset(), offset);
    }

    #[test]
    fn the_view_goes_to_what_still_glows_once_the_user_leaves() {
        for (left_at, goes) in [(7_900, true), (8_100, false)] {
            let mut app = app();
            press(&mut app, "j");
            read(&mut app, "f040", 0);
            draw(&mut app, 0);

            blur(&mut app);
            draw(&mut app, left_at);

            assert_eq!(is_in_view(&app, "f040"), goes, "{left_at}");
        }
    }

    #[test]
    fn the_view_waits_for_the_row_of_a_file_that_the_agent_makes() {
        let mut app = app();
        hear(&mut app, "1", &["docs/z.md"], Phase::Started, 0);
        hear(&mut app, "2", &["f0300"], Phase::Started, 0);
        draw(&mut app, 0);
        assert_eq!(app.offset(), 0);

        let mut made = fs();
        let root = made.dirs.get_mut(Path::new("/w")).unwrap();
        root.push(test_fs::file("f0300", 1, 1));
        rescan(&mut app, &made, 100);

        assert!(is_in_view(&app, "f0300"));
    }

    #[test]
    fn a_call_that_lights_no_file_leaves_the_view_where_it_is() {
        for (config, phase) in [
            ("", Phase::Denied),
            ("[activity]\nkinds = [\"write\"]\n", Phase::Started),
        ] {
            let mut app = app_with(config);

            hear(&mut app, "1", &["f040"], phase, 0);

            assert_eq!(comes_into_view(&mut app, "f040", 0, 5_000), None);
        }
    }

    #[test]
    fn the_view_stays_where_the_user_took_it_until_they_leave() {
        type Act = fn(&mut App);
        let wheel: Act = |app| {
            let turn = MouseEvent {
                kind: MouseEventKind::ScrollDown,
                column: 20,
                row: 5,
                modifiers: KeyModifiers::NONE,
            };
            flow_for_mouse(app, turn, &fs(), test_fs::now());
        };
        let acts: [(&str, Act); 2] = [("a key", |app| press(app, "j")), ("the wheel", wheel)];
        for (name, act) in acts {
            let mut app = app();
            act(&mut app);

            hear(&mut app, "1", &["f040"], Phase::Started, 10_000);
            let moved = comes_into_view(&mut app, "f040", 10_000, 20_000);
            assert_eq!(moved, None, "{name}");

            blur(&mut app);
            draw(&mut app, 20_050);
            assert!(is_in_view(&app, "f040"), "{name}");
        }
    }

    #[test]
    fn the_view_stays_while_something_the_user_opened_shows() {
        for keys in ["jl", "<C-w>j", "v", "/f01<CR>", "vf", "/f01<CR>f"] {
            let mut app = app();
            read(&mut app, "f003", 0);
            draw(&mut app, 0);
            press(&mut app, keys);
            blur(&mut app);
            draw(&mut app, 5_000);

            hear(&mut app, "1", &["f040"], Phase::Started, 10_000);

            let moved = comes_into_view(&mut app, "f040", 10_000, 15_000);
            assert_eq!(moved, None, "{keys}");
        }
    }

    #[test]
    fn a_key_takes_the_view_back_to_a_cursor_it_left() {
        let mut app = app();
        read(&mut app, "f040", 0);
        draw(&mut app, 0);
        assert!(!is_in_view(&app, "f000"));

        press(&mut app, "j");

        assert_eq!((app.cursor(), app.offset()), (1, 1));
    }

    #[test]
    fn work_on_what_git_ignores_neither_moves_the_view_nor_keeps_it() {
        let mut ignoring = fs();
        for (file, holds) in [(".git/HEAD", ""), (".gitignore", "f05*\nf02*\n")] {
            let file = Path::new("/w").join(file);
            ignoring.files.insert(file, holds.into());
        }
        let draw = |app: &mut App, millis| {
            app.advance(test_fs::now() + Duration::from_millis(millis), &ignoring);
        };
        let mut app = app();

        hear(&mut app, "1", &["f050"], Phase::Started, 0);
        draw(&mut app, 0);
        assert!(!is_in_view(&app, "f050"));

        read(&mut app, "f019", 100);
        draw(&mut app, 100);
        hear(&mut app, "2", &["f020"], Phase::Started, 200);
        hear(&mut app, "3", &["f040"], Phase::Started, 300);
        for millis in (300..5_000).step_by(FRAME_STEP) {
            draw(&mut app, millis);
        }
        assert!(is_in_view(&app, "f040"));
    }

    #[test]
    fn the_loop_wakes_when_the_view_is_due_to_go() {
        // Without the shimmer, no other wake comes sooner.
        let mut app = app_with("[shimmer]\nenabled = false\n");
        read(&mut app, "f020", 0);
        draw(&mut app, 0);
        read(&mut app, "f050", 1_000);
        play(&mut app, 0, 3_500);

        let wake = app.next_wake(test_fs::now() + Duration::from_millis(3_500));

        // A file counts as worked on for 3 s after its call, so the last frame that did was at 2.95 s.
        assert_eq!(wake, Some(Duration::from_millis(450)));
        assert_eq!(comes_into_view(&mut app, "f050", 3_950, 3_950), Some(3_950));
        let after = test_fs::now() + Duration::from_millis(3_950);
        assert_eq!(app.next_scroll(after), None);
    }

    #[test]
    fn the_view_waits_two_seconds_after_the_pointer_moves_over_the_tree() {
        let mut app = app();
        mouse(&mut app, MouseEventKind::Moved, (20, 5), 500);

        hear(&mut app, "1", &["f050"], Phase::Started, 1_000);

        let moved = comes_into_view(&mut app, "f050", 1_000, 10_000);
        assert_eq!(moved, Some(2_500));
    }

    #[test]
    fn the_view_stays_where_it_is_behind_an_open_review() {
        let mut app = app();
        hear(&mut app, "1", &["f020"], Phase::Started, 0);
        draw(&mut app, 0);
        press(&mut app, "r");
        assert!(app.is_reviewing());
        blur(&mut app);

        hear(&mut app, "2", &["f050"], Phase::Started, 100);

        assert_eq!(comes_into_view(&mut app, "f050", 100, 3_000), None);
        hear(&mut app, "1", &["f020"], Phase::Succeeded, 3_000);
        assert_eq!(comes_into_view(&mut app, "f050", 3_000, 8_000), None);
        assert!(is_in_view(&app, "f020"));
    }

    #[test]
    fn a_new_root_shows_from_its_first_row_as_rows_come_right_after() {
        let mut app = app();
        hear(&mut app, "1", &["f008"], Phase::Started, 0);
        draw(&mut app, 0);

        app.re_root(Path::new("/w"), None, &fs());
        rescan(&mut app, &fs_with(test_fs::file("f0000", 1, 1)), 16);

        assert_eq!(app.offset(), 0);
    }

    #[test]
    fn the_agents_file_comes_into_view_past_a_kept_peek() {
        for height in 1..=HEIGHT {
            for file in ["f008", "f012", "f015", "f016", "f017", "f018", "f022"] {
                let mut app = app();
                press(&mut app, "P20j");
                app.set_viewport(height);
                let job = app.take_preview_request().unwrap();
                app.apply_preview(done(job.path, 100));
                app.set_viewport(height);
                for _ in 0..30 {
                    mouse(&mut app, MouseEventKind::ScrollDown, (20, 0), 0);
                }
                blur(&mut app);
                play(&mut app, 0, 3_000);

                hear(&mut app, "1", &[file], Phase::Started, 3_000);
                draw(&mut app, 3_000);
                assert!(is_in_view(&app, file), "{file} in {height}");

                // Rows refreshed for the agent leave it there.
                rescan(&mut app, &fs_with(test_fs::file("f0000", 1, 1)), 3_100);
                assert!(is_in_view(&app, file), "{file} in {height}, refreshed");
            }
        }
    }

    /// The first line that each frame draws, from `from` on.
    fn drawn_offsets(app: &mut App, from: u64) -> Vec<usize> {
        (0..30)
            .map(|frame| {
                draw(app, from + 16 * frame);
                app.drawn_offset()
            })
            .collect()
    }

    #[test]
    fn the_view_glides_to_the_agents_work_from_its_first_frame() {
        let mut app = app();

        hear(&mut app, "1", &["f040"], Phase::Started, 1_000);
        let offsets = drawn_offsets(&mut app, 1_000);

        let rest = app.offset();
        assert!(offsets.is_sorted(), "{offsets:?}");
        assert!((rest - HEIGHT..rest).contains(&offsets[0]), "{offsets:?}");
        assert_eq!(offsets[29], rest, "{offsets:?}");
        assert!(!app.is_gliding());
    }

    #[test]
    fn the_view_takes_longer_to_the_agents_work_than_a_jump_does() {
        let mut app = app();
        // So tall that the end of the slowing still moves by whole rows.
        app.set_viewport(30);
        let start = test_fs::now() + Duration::from_secs(1);
        hear(&mut app, "1", &["f059"], Phase::Started, 1_000);
        app.advance(start, &fs());

        // The first frame is already 16 ms on its way, so a jump would be over by then.
        app.advance(start + GLIDES - Duration::from_millis(10), &fs());
        assert!(app.is_gliding());

        app.advance(start + AGENT_SCROLLS, &fs());
        assert!(!app.is_gliding());
    }

    #[test]
    fn the_view_carries_on_from_a_jump_still_on_its_way() {
        let mut app = app();
        press(&mut app, "G");
        draw(&mut app, 1_000);
        assert!(app.is_gliding());
        let before = app.drawn_offset();
        blur(&mut app);

        // Seven rows above where the jump goes.
        hear(&mut app, "1", &["f046"], Phase::Started, 1_016);
        draw(&mut app, 1_016);

        let drawn = app.drawn_offset();
        assert!(drawn.abs_diff(before) <= 2, "{before}, {drawn}");
        assert!(is_in_view(&app, "f046"));
    }

    #[test]
    fn the_light_on_a_file_starts_as_the_view_comes_to_it() {
        let mut app = app();
        press(&mut app, "j");
        hear(&mut app, "1", &["f040"], Phase::Started, 0);
        draw(&mut app, 0);
        blur(&mut app);

        draw(&mut app, 5_000);

        let (now, file) = (
            test_fs::now() + Duration::from_secs(5),
            Path::new("/w/f040"),
        );
        let touches = app.shown_touches().unwrap();
        let (_, touch) = touches.within(file).next().unwrap();
        let light = app.cascades.shimmer(touch, file, now).unwrap();
        assert!(is_in_view(&app, "f040"));
        assert_eq!(light.age, Duration::ZERO);
    }

    #[test]
    fn the_cursor_stays_on_its_row_as_the_view_glides_away_and_back() {
        let mut app = app();

        hear(&mut app, "1", &["f012"], Phase::Started, 1_000);
        for millis in (1_000..1_500).step_by(16) {
            draw(&mut app, millis);
            assert_eq!(app.drawn_cursor(), 0, "{millis}");
        }

        hear(&mut app, "1", &["f012"], Phase::Succeeded, 1_500);
        hear(&mut app, "2", &["f000"], Phase::Started, 1_600);
        for millis in (1_600..8_000).step_by(16) {
            draw(&mut app, millis);
            assert_eq!(app.drawn_cursor(), 0, "{millis}");
        }
        assert!(is_in_view(&app, "f000"));
    }

    #[test]
    fn a_folder_that_opens_above_the_view_leaves_the_rows_in_it_where_they_are() {
        let mut app = app();
        hear(&mut app, "1", &["f040"], Phase::Started, 0);
        for millis in (0..2_000).step_by(FRAME_STEP) {
            draw(&mut app, millis);
        }
        let line = |app: &App| app.row_of(Path::new("/w/f040")).unwrap() - app.drawn_offset();
        let before = line(&app);

        hear(&mut app, "2", &["docs/b.md"], Phase::Started, 2_000);

        for millis in (2_000..3_000).step_by(16) {
            draw(&mut app, millis);
            assert_eq!(line(&app), before, "{millis}");
        }
    }

    #[test]
    fn the_file_a_call_runs_on_keeps_its_line_as_a_folder_opens_under_the_cursor() {
        let mut app = app();
        hear(&mut app, "1", &["f008"], Phase::Started, 0);
        draw(&mut app, 0);
        assert_eq!(line(&app, "f008"), Some(9));

        hear(&mut app, "2", &["docs/b.md"], Phase::Started, 1_000);

        for millis in (1_000..3_000).step_by(FRAME_STEP) {
            draw(&mut app, millis);
            assert_eq!(line(&app, "f008"), Some(9), "{millis}");
        }
        assert_eq!(app.cursor(), 0);
    }

    #[test]
    fn the_cursor_keeps_its_line_before_the_agents_file_while_the_tree_is_the_users() {
        let mut app = app();
        press(&mut app, "gg");
        hear(&mut app, "1", &["f008"], Phase::Started, 0);
        draw(&mut app, 0);

        hear(&mut app, "2", &["docs/b.md"], Phase::Started, 1_000);
        draw(&mut app, 1_000);

        assert_eq!(line(&app, "docs"), Some(0));
        assert!(!is_in_view(&app, "f008"));
    }

    #[test]
    fn the_file_a_call_runs_on_keeps_its_line_before_one_whose_light_is_going_out() {
        let mut app = app();
        hear(&mut app, "1", &["f008"], Phase::Started, 0);
        read(&mut app, "f002", 0);
        draw(&mut app, 0);

        rescan(&mut app, &fs_with(test_fs::file("f0040", 1, 1)), 100);

        assert_eq!(line(&app, "f008"), Some(9));
    }

    #[test]
    fn the_agents_file_keeps_its_line_as_a_row_comes_right_after_the_view_went_there() {
        let mut app = app();
        press(&mut app, "8j");
        blur(&mut app);
        hear(&mut app, "1", &["f010"], Phase::Started, 1_000);
        draw(&mut app, 1_000);
        assert!(is_in_view(&app, "f007"), "the cursor's row");
        let before = line(&app, "f010");

        rescan(&mut app, &fs_with(test_fs::file("f0080", 1, 1)), 1_016);

        assert_eq!(line(&app, "f010"), before);
    }

    /// The listings of `/w` once `file` is gone from it and seven folders are new at its top.
    fn fs_without(file: &str) -> MemFs {
        let mut fs = fs();
        let root = fs.dirs.get_mut(Path::new("/w")).unwrap();
        root.retain(|entry| entry.name != *file);
        root.extend(('a'..='g').map(|name| test_fs::dir(&format!("aa{name}"), 0)));
        fs
    }

    #[test]
    fn another_file_a_call_runs_on_keeps_its_line_as_the_newest_goes() {
        let mut app = app();
        hear(&mut app, "1", &["f030"], Phase::Started, 0);
        hear(&mut app, "2", &["f032"], Phase::Started, 1);
        play(&mut app, 10, 1_000);
        assert!(is_in_view(&app, "f030") && is_in_view(&app, "f032"));
        let before = line(&app, "f030");

        rescan(&mut app, &fs_without("f032"), 1_000);

        assert_eq!(line(&app, "f030"), before);
    }

    #[test]
    fn the_cursor_keeps_its_line_as_the_only_file_the_agent_works_on_goes() {
        let mut app = app();
        press(&mut app, "20j");
        blur(&mut app);
        hear(&mut app, "1", &["f022"], Phase::Started, 5_000);
        play(&mut app, 5_000, 6_000);
        assert!(is_in_view(&app, "f019") && is_in_view(&app, "f022"));
        let before = line(&app, "f019");

        rescan(&mut app, &fs_without("f022"), 6_000);

        assert_eq!(line(&app, "f019"), before);
    }

    #[test]
    fn a_new_first_row_shows_in_a_view_at_the_top() {
        let mut app = app();
        press(&mut app, "G");
        for _ in 0..80 {
            mouse(&mut app, MouseEventKind::ScrollUp, (20, 5), 0);
        }
        play(&mut app, 0, 3_000);
        mouse(&mut app, MouseEventKind::Moved, (20, 30), 0);
        assert_eq!(app.offset(), 0);

        rescan(&mut app, &fs_with(test_fs::dir("aaa", 0)), 3_000);

        assert_eq!(line(&app, "aaa"), Some(0));
    }

    #[test]
    fn a_folder_that_opens_above_a_glide_leaves_it_to_finish() {
        let mut app = app();
        hear(&mut app, "1", &["f040"], Phase::Started, 0);
        draw(&mut app, 0);
        let line = |app: &App| app.row_of(Path::new("/w/f040")).unwrap() - app.offset();
        let (rest, drawn) = (line(&app), app.drawn_offset());

        hear(&mut app, "2", &["docs/b.md"], Phase::Started, 16);
        let offsets = drawn_offsets(&mut app, 16);

        assert_eq!(line(&app), rest);
        // Two rows came above the view: the file's, and the one that counts the rest.
        assert!(offsets[0] >= drawn + 2, "{drawn}, {offsets:?}");
        assert!(offsets.is_sorted(), "{offsets:?}");
        assert_eq!(offsets[29], app.offset(), "{offsets:?}");
    }

    #[test]
    fn the_view_goes_to_the_agents_work_at_once_with_motion_off() {
        let mut app = app_with("[shimmer]\nenabled = false\n");
        hear(&mut app, "1", &["f020"], Phase::Started, 0);
        draw(&mut app, 0);
        assert!(is_in_view(&app, "f020"));
        assert_eq!(app.drawn_offset(), app.offset());

        hear(&mut app, "2", &["f050"], Phase::Started, 100);
        assert_eq!(comes_into_view(&mut app, "f050", 100, 10_000), None);

        hear(&mut app, "1", &["f020"], Phase::Succeeded, 10_000);
        assert!(comes_into_view(&mut app, "f050", 10_000, 15_000).is_some());
    }
}
