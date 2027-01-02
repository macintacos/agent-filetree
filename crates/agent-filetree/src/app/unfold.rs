//! The rows of a folder that opens coming out of it, and those below making way.

use std::collections::{HashMap, HashSet};
use std::iter;
use std::mem;
use std::ops::Range;
use std::time::{Duration, SystemTime};

use agent_filetree::theme::{self, UNFOLDS};
use agent_filetree::tree::{Row, RowKey};

use super::App;
use super::frame_clock::FrameClock;
use super::row_lines::{FOLDS, Folded, LineAt, RowLines};

/// How far into its way the first frame is, so that the first row shows as soon as the folder opens.
const HEAD_START: Duration = Duration::from_millis(16);

/// The rows on their way, and what the last frame drew, against which the next one's new rows are
/// told.
#[derive(Debug, Default)]
pub struct Unfold {
    /// Empty before the first frame, on a new root, and once rows change with the shimmer off. No row
    /// counts as new against none.
    rows: Vec<RowKey>,
    /// Which of them named each entry. Several folders can share one.
    named: HashMap<RowKey, usize>,
    /// The first line of the view at rest.
    offset: usize,
    /// From the top, none overlapping.
    runs: Vec<Run>,
}

/// New rows on their way, each right under the one before.
#[derive(Debug)]
struct Run {
    rows: Range<usize>,
    way: Way,
    /// The row of their folder, when they are all of its rows, so it has just opened.
    opened: Option<usize>,
    clock: FrameClock,
    /// How far into its way the frame being drawn is.
    age: Duration,
    /// How far down them it is; see [`theme::unfolded`].
    edge: u64,
    /// How many of them the edge crosses: no more than a screen holds.
    crosses: usize,
}

/// Which rows make way for new ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    /// Those below.
    Down,
    /// Those above, because the view holds one below the new ones in its place.
    Up,
    /// None, so the new ones only come up where they stand.
    Still,
}

/// How far a new row is on its way out of its folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Coming {
    /// In thousandths.
    pub way: u64,
    /// The depth of the folder it comes out of.
    pub from_depth: usize,
}

impl Way {
    /// The way for new `rows` in a view of `height` lines that holds the row `held` in its place.
    fn of(rows: &Range<usize>, held: Option<usize>, height: usize) -> Self {
        match held {
            Some(held) if held < rows.end => Self::Down,
            Some(_) if rows.len() <= height => Self::Up,
            _ => Self::Still,
        }
    }
}

impl Run {
    fn starting(rows: Range<usize>, way: Way, opened: Option<usize>, now: SystemTime) -> Self {
        Self {
            rows,
            way,
            opened,
            clock: FrameClock::started_at(now - HEAD_START),
            age: Duration::ZERO,
            edge: 0,
            crosses: 0,
        }
    }

    /// The new rows that the frame being drawn leaves out.
    fn folded(&self) -> Folded {
        let shown = usize::try_from(self.edge.div_ceil(1000)).unwrap_or(usize::MAX);
        if self.way == Way::Still || shown >= self.crosses {
            return Folded::default();
        }

        Folded {
            row: self.rows.start + shown,
            count: self.rows.len() - shown,
        }
    }
}

impl Unfold {
    /// Whether new rows are on their way at `now`.
    pub(super) fn is_running(&self, now: SystemTime) -> bool {
        self.runs
            .iter()
            .any(|run| run.clock.age(now, UNFOLDS).is_some())
    }

    /// Whether no row is on its way in the frame being drawn.
    pub fn is_at_rest(&self) -> bool {
        self.runs.is_empty()
    }

    fn folded(&self) -> [Folded; FOLDS] {
        let mut folded = [Folded::default(); FOLDS];
        for (fold, run) in folded.iter_mut().zip(&self.runs) {
            *fold = run.folded();
        }

        folded
    }

    /// How far row `index` of `rows` is on its way; `None` unless it is a new one.
    pub fn coming(&self, rows: &[Row], index: usize) -> Option<Coming> {
        let run = self.runs.iter().find(|run| run.rows.contains(&index))?;

        Some(Coming {
            way: theme::row_unfolded(run.edge, index - run.rows.start),
            from_depth: rows[run.rows.start].depth.saturating_sub(1),
        })
    }

    /// How strongly the folder on row `index` is lit for having just opened, from 0 to 1; `None`
    /// when it has not.
    pub fn opening(&self, index: usize) -> Option<f32> {
        let run = self.runs.iter().find(|run| run.opened == Some(index))?;

        Some(theme::folder_opening(run.age))
    }
}

impl App {
    /// Works out how far the frame at `now` has the rows that came since an earlier one. Call it once
    /// the view's glide is known, because rows that come as it glides make nothing move.
    pub(super) fn unfold(&mut self, now: SystemTime) {
        let offset = self.offset();
        let mut is_held = offset == self.unfold.offset && !self.is_gliding();
        let keys = self.rows.iter().map(Row::key);
        if !keys.eq(self.unfold.rows.iter().copied()) {
            is_held = self.note_rows(now) && !self.is_gliding();
            (self.unfold.rows, self.unfold.named) = if self.is_shimmer_on() {
                (self.rows.iter().map(Row::key).collect(), self.named())
            } else {
                Default::default()
            };
        }
        self.unfold.offset = offset;

        let (cursor, height) = (self.view.cursor(), self.view.height().get());
        let can_fade = self.can_fade();
        self.unfold.runs.retain_mut(|run| {
            let Some(age) = run.clock.age(now, UNFOLDS) else {
                return false;
            };
            run.age = age;
            run.crosses = run.rows.len().min(height);
            run.edge = theme::unfolded(age, run.crosses);
            let Folded { row, count } = run.folded();
            // The user has gone on, so nothing may stand between them and where they went.
            let is_in_the_way = (row..row + count).contains(&cursor);
            if !is_held || is_in_the_way {
                run.way = Way::Still;
            }

            can_fade || run.folded().count > 0
        });
    }

    /// Takes the runs to where the rows now stand, and starts one for each stretch of new ones.
    /// Returns whether the view still holds a row where the last frame had it.
    fn note_rows(&mut self, now: SystemTime) -> bool {
        let runs = mem::take(&mut self.unfold.runs);
        if self.unfold.rows.is_empty() || !self.is_shimmer_on() || !self.is_shown() {
            return false;
        }

        let was = self.last_indexes();
        let held = self.held_row(&was);
        let height = self.view.height().get();

        let mut runs: Vec<Run> = runs
            .into_iter()
            .filter_map(|run| {
                let rows = moved(&run.rows, &was)?;
                Some(Run { rows, ..run })
            })
            .collect();
        let on_screen = self.screen_at_rest();
        let started: Vec<Run> = self
            .new_rows(&was, &runs, now)
            .into_iter()
            .filter(|rows| rows.start < on_screen.end && on_screen.start < rows.end)
            .map(|rows| {
                let way = Way::of(&rows, held, height);
                let opened = self.folder_of_all(&rows);
                Run::starting(rows, way, opened, now)
            })
            .collect();
        runs.extend(started);
        runs.sort_by_key(|run| run.rows.start);

        // So many come from a filter let go, say, and not from folders the agent opens.
        if runs.len() > FOLDS {
            for run in &mut runs {
                run.way = Way::Still;
            }
        }
        self.unfold.runs = runs;

        held.is_some()
    }

    /// The rows on screen once everything rests.
    fn screen_at_rest(&self) -> Range<usize> {
        let offset = self.offset();

        offset..(offset + self.view.height().get()).min(self.rows.len())
    }

    /// The first row on screen that stands where the last frame had it. `was` is where each row was.
    fn held_row(&self, was: &[Option<usize>]) -> Option<usize> {
        let offset = self.offset();
        let is_held =
            |&row: &usize| was[row].is_some_and(|last| last + offset == row + self.unfold.offset);

        self.screen_at_rest().find(is_held)
    }

    /// Each stretch of new rows that none of `runs` has. `was` is where each row was.
    fn new_rows(&self, was: &[Option<usize>], runs: &[Run], now: SystemTime) -> Vec<Range<usize>> {
        // A ghost stands where its file was, and a moved file flies to its row from there.
        let flight = self
            .cascades
            .flight()
            .filter(|flight| flight.at(now).is_some());
        let flying = flight.and_then(|flight| self.tree.find(&flight.to));
        let is_new = |index: usize| {
            let row = &self.rows[index];
            was[index].is_none()
                && !row.is_ghost()
                && flying.is_none_or(|id| !self.tree.is_on_row(row, id))
                && !runs.iter().any(|run| run.rows.contains(&index))
        };

        let new: Vec<usize> = (0..was.len()).filter(|&row| is_new(row)).collect();
        new.chunk_by(|above, below| above + 1 == *below)
            .map(|rows| rows[0]..rows[rows.len() - 1] + 1)
            .collect()
    }

    /// The keys of all that `row` names: its own first, then those of the folders that share it.
    fn keys_on(&self, row: &Row) -> impl Iterator<Item = RowKey> {
        let shared = (!row.is_rest()).then(|| self.tree.nodes_on(row).skip(1));

        iter::once(row.key()).chain(shared.into_iter().flatten().map(RowKey::of))
    }

    /// Which row has each key.
    fn named(&self) -> HashMap<RowKey, usize> {
        let rows = self.rows.iter().enumerate();

        rows.flat_map(|(index, row)| self.keys_on(row).map(move |key| (key, index)))
            .collect()
    }

    /// Which row of the last frame each row is; `None` for a new one. Where folders that shared a row
    /// part, it goes on as the first of them.
    fn last_indexes(&self) -> Vec<Option<usize>> {
        let mut taken = HashSet::new();
        self.rows
            .iter()
            .map(|row| {
                let last = |key| self.unfold.named.get(&key).copied();
                self.keys_on(row)
                    .find_map(last)
                    .filter(|&last| taken.insert(last))
            })
            .collect()
    }

    /// The row of the folder that holds `rows` and nothing else.
    fn folder_of_all(&self, rows: &Range<usize>) -> Option<usize> {
        let folder = rows.start.checked_sub(1)?;
        let is_below = |row: &Row| row.depth > self.rows[folder].depth;
        let ends = self.rows.get(rows.end).is_none_or(|next| !is_below(next));

        (is_below(&self.rows[rows.start]) && ends).then_some(folder)
    }

    /// [`App::tree_lines`] as the frame being drawn has them, less the rows yet to unfold. Anything
    /// that maps to the screen takes these, with [`App::drawn_offset`].
    pub fn drawn_lines(&self) -> RowLines {
        self.tree_lines().without(self.unfold.folded())
    }

    /// How many of the lines yet to unfold lie above what the view holds in its place.
    pub(super) fn lines_to_unfold_above(&self) -> usize {
        let runs = self.unfold.runs.iter().filter(|run| run.way == Way::Up);

        runs.map(|run| run.folded().count).sum()
    }

    /// The rows on their way, for the frame being drawn.
    pub fn unfolding(&self) -> &Unfold {
        &self.unfold
    }

    /// How strong the text on `line` of `lines`, which are [`App::drawn_lines`], is, in percent;
    /// `None` unless its row is a new one on its way.
    pub fn row_unfolded(&self, lines: RowLines, line: usize) -> Option<u16> {
        let LineAt::Row(row) = lines.at(line)? else {
            return None;
        };

        (self.unfold.coming(&self.rows, row)).map(|coming| theme::risen_to(coming.way))
    }
}

/// Where the rows that were at `rows` are now, with any new ones among them; `None` when they are
/// gone, or other rows are among them. `was` is where each row was before.
fn moved(rows: &Range<usize>, was: &[Option<usize>]) -> Option<Range<usize>> {
    let is_one = |was: &Option<usize>| was.is_some_and(|was| rows.contains(&was));
    let first = was.iter().position(is_one)?;
    let end = was.iter().rposition(is_one)? + 1;
    let are_together = was[first..end]
        .iter()
        .all(|was| was.is_none() || is_one(was));

    are_together.then_some(first..end)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use agent_filetree::follow::Followed;
    use agent_filetree::tree::{SortOrder, Tree};
    use agent_filetree_core::{Activity, Kind, Phase};
    use ratatui::layout::Rect;

    use super::*;
    use crate::app::tests::{app_with_config, app_with_tree, feed};
    use crate::app::{AppEvent, Cause, flow_for_event};
    use crate::test_fs::{self, MemFs};
    use crate::ui::tests::van_helsing_shades;

    const FRAME: Duration = Duration::from_millis(16);

    /// The folder `docs` with eight files, and thirty files below it.
    fn fs() -> MemFs {
        let mut fs = test_fs::flat_fs(30);
        let root = fs.dirs.get_mut(Path::new("/w")).unwrap();
        root.push(test_fs::dir("docs", 1));
        let files = (0..8).map(|n| test_fs::file(&format!("d{n}"), 1, 1));
        fs.dirs.insert("/w/docs".into(), files.collect());
        fs
    }

    /// Those, `height` lines of them on screen, drawn once with the cursor on `docs`.
    fn app(height: usize) -> App {
        app_on(height, &fs())
    }

    fn app_on(height: usize, fs: &MemFs) -> App {
        let tree = Tree::new(Path::new("/w"), SortOrder::default(), fs);
        let mut app = app_with_tree(tree.unwrap());
        app.set_shades(&van_helsing_shades());
        app.set_viewport(height);
        let area = Rect::new(0, 0, 40, u16::try_from(height).unwrap());
        app.set_areas(area, None);
        app.advance(test_fs::now(), fs);
        app
    }

    /// Four folders, each with eight files.
    fn folders() -> MemFs {
        let mut fs = test_fs::flat_fs(4);
        for folder in ["a", "b", "c", "d"] {
            let root = fs.dirs.get_mut(Path::new("/w")).unwrap();
            root.push(test_fs::dir(folder, 1));
            let files = (0..8).map(|n| test_fs::file(&format!("{folder}{n}"), 1, 1));
            fs.dirs
                .insert(Path::new("/w").join(folder), files.collect());
        }
        fs
    }

    /// The names on the rows that are on their way, each with how far it is, in thousandths.
    fn on_their_way(app: &App) -> Vec<(String, u64)> {
        let name = |row| app.tree.row_name(row).to_string_lossy().into_owned();
        (app.rows.iter().enumerate())
            .filter_map(|(index, row)| Some((name(row), app.unfold.coming(&app.rows, index)?.way)))
            .collect()
    }

    /// The rows on screen in each frame from now until everything rests.
    fn frames(app: &mut App) -> Vec<Vec<usize>> {
        (0..=20)
            .map(|frame| {
                app.advance(test_fs::now() + FRAME * frame, &fs());
                let lines = app.drawn_lines();
                (app.drawn_offset()..)
                    .take(app.view.height().get())
                    .map_while(|line| match lines.at(line)? {
                        LineAt::Row(row) => Some(row),
                        LineAt::Block(_) => None,
                    })
                    .collect()
            })
            .collect()
    }

    /// The line that `row` has in each of `frames`.
    fn lines_of(row: usize, frames: &[Vec<usize>]) -> Vec<Option<usize>> {
        let line = |frame: &Vec<usize>| frame.iter().position(|&drawn| drawn == row);
        frames.iter().map(line).collect()
    }

    fn read_of(file: &str) -> Vec<Followed> {
        let read = Activity {
            paths: vec![Path::new("/w").join(file)],
            at: test_fs::NOW_MS,
            ..test_fs::activity(file, Kind::Read, Phase::Succeeded)
        };
        vec![
            test_fs::shows("ses_a", PathBuf::from("/w")),
            Followed::Activity(vec![read]),
        ]
    }

    #[test]
    fn a_folders_rows_push_those_below_down_from_the_first_frame() {
        let mut app = app(20);

        feed(&mut app, "l", &fs());
        let frames = frames(&mut app);

        let below: Vec<usize> = lines_of(9, &frames).into_iter().flatten().collect();
        assert_eq!(below.len(), frames.len(), "it is on screen throughout");
        assert!((2..6).contains(&below[0]), "{below:?}");
        assert!(below.is_sorted(), "{below:?}");
        assert!(
            below.windows(2).all(|pair| pair[1] - pair[0] <= 3),
            "{below:?}"
        );
        assert_eq!(below.last(), Some(&9));
        assert!(!app.is_animating(test_fs::now() + FRAME * 20));
    }

    #[test]
    fn new_rows_come_up_out_of_the_background_the_top_one_first() {
        let mut app = app(20);

        feed(&mut app, "l", &fs());
        app.advance(test_fs::now(), &fs());
        app.advance(test_fs::now() + 2 * FRAME, &fs());

        let lines = app.drawn_lines();
        let ups: Vec<u16> = (1..)
            .map_while(|line| app.row_unfolded(lines, line))
            .collect();
        assert!(
            ups.len() > 2 && ups.is_sorted_by(|above, below| above >= below),
            "{ups:?}"
        );
        assert!(ups.last() < ups.first(), "{ups:?}");
        assert_eq!(app.row_unfolded(lines, 0), None, "the folder's own");
    }

    #[test]
    fn turning_the_shimmer_on_sets_only_the_rows_after_it_moving() {
        let mut app = app(20);
        app.sections.shimmer.enabled = false;
        feed(&mut app, "l", &fs());
        app.advance(test_fs::now(), &fs());

        app.sections.shimmer.enabled = true;
        app.advance(test_fs::now() + FRAME, &fs());
        assert_eq!(on_their_way(&app), []);

        feed(&mut app, "h", &fs());
        app.advance(test_fs::now() + 2 * FRAME, &fs());
        feed(&mut app, "l", &fs());
        app.advance(test_fs::now() + 3 * FRAME, &fs());
        assert_eq!(on_their_way(&app).len(), 8);
    }

    #[test]
    fn a_row_the_view_holds_stays_put_while_the_agent_opens_a_folder_above_it() {
        let mut app = app(10);
        feed(&mut app, "20j", &fs());
        app.advance(test_fs::now() - 20 * UNFOLDS, &fs());
        app.advance(test_fs::now() - UNFOLDS, &fs());
        // Scrolled to where the folder is the top row but one.
        feed(&mut app, "gg5j", &fs());
        app.advance(test_fs::now() - UNFOLDS, &fs());
        app.advance(test_fs::now(), &fs());

        for followed in read_of("docs/d3") {
            flow_for_event(&mut app, AppEvent::Followed(followed), &fs());
        }
        app.give_to_user();
        let frames = frames(&mut app);

        let cursor = app.view.cursor();
        let lines = lines_of(cursor, &frames);
        assert!(lines.iter().all(|line| *line == lines[0]), "{lines:?}");
    }

    #[test]
    fn a_click_goes_to_the_row_drawn_under_it() {
        let mut app = app(20);

        feed(&mut app, "l", &fs());
        app.advance(test_fs::now(), &fs());

        let lines = app.drawn_lines();
        let first_below = lines.line_of(9);
        assert!(first_below < 9);
        assert_eq!(lines.at(first_below), Some(LineAt::Row(9)));
    }

    #[test]
    fn a_cursor_that_goes_on_finds_every_row_in_its_place() {
        let mut app = app(20);

        feed(&mut app, "l", &fs());
        app.advance(test_fs::now(), &fs());
        feed(&mut app, "8j", &fs());
        app.advance(test_fs::now() + FRAME, &fs());

        assert_eq!(app.drawn_lines(), app.tree_lines());
    }

    #[test]
    fn closing_a_folder_and_opening_one_without_motion_show_at_once() {
        let mut closed = app(20);
        feed(&mut closed, "l", &fs());
        closed.advance(test_fs::now(), &fs());
        feed(&mut closed, "h", &fs());
        let mut still = app_with_config("[shimmer]\nenabled = false\n");
        still.set_viewport(20);
        still.advance(test_fs::now(), &test_fs::fixture_fs());
        let rows = still.rows().len();
        feed(&mut still, "6jl", &test_fs::fixture_fs());
        assert!(still.rows().len() > rows);

        for app in [&mut closed, &mut still] {
            app.advance(test_fs::now() + FRAME, &test_fs::fixture_fs());

            assert_eq!(app.drawn_lines(), app.tree_lines());
            assert!(!app.unfold.is_running(test_fs::now() + FRAME));
        }
    }

    #[test]
    fn folders_the_agent_opens_one_after_another_each_play_to_their_end() {
        let fs = folders();
        let mut app = app_on(30, &fs);
        let frame = |app: &mut App, n| app.advance(test_fs::now() + FRAME * n, &fs);
        let read = |app: &mut App, file: &str| {
            for followed in read_of(file) {
                flow_for_event(app, AppEvent::Followed(followed), &fs);
            }
        };

        read(&mut app, "a/a0");
        frame(&mut app, 0);
        frame(&mut app, 2);
        let alone = on_their_way(&app);
        read(&mut app, "c/c0");
        read(&mut app, "b/b0");
        frame(&mut app, 3);

        let [a0, _, b0, _, c0, _] = &on_their_way(&app)[..] else {
            panic!("{:?}", on_their_way(&app));
        };
        assert_eq!([&a0.0, &b0.0, &c0.0], ["a0", "b0", "c0"]);
        assert!(
            a0.1 > alone[0].1,
            "it goes on from where it was: {a0:?} after {alone:?}"
        );
        assert!(b0.1 < a0.1 && b0.1 == c0.1, "{b0:?} {c0:?}");
        let opening = |name: &str| {
            let row = app
                .rows
                .iter()
                .position(|row| *app.tree.row_name(row) == *name);
            app.unfold.opening(row.unwrap())
        };
        assert!(opening("a") < opening("b") && opening("b") == opening("c"));
        assert_eq!(opening("d"), None);
        assert!(app.drawn_lines().len() < app.tree_lines().len());
    }

    #[test]
    fn a_folder_opens_with_its_motion_in_the_frame_that_closes_another() {
        let fs = folders();
        let mut app = app_on(30, &fs);
        feed(&mut app, "Gk", &fs);
        app.advance(test_fs::now() - UNFOLDS, &fs);
        let [a, c] = ["a", "c"].map(|name| app.tree.find(Path::new(name)).unwrap());
        app.tree.expand(a, &fs).unwrap();
        app.refresh_rows(Cause::Agent);
        app.advance(test_fs::now() - UNFOLDS, &fs);

        app.tree.collapse(a);
        app.tree.expand(c, &fs).unwrap();
        app.refresh_rows(Cause::Agent);
        app.advance(test_fs::now(), &fs);

        assert_eq!(on_their_way(&app).len(), 8);
        assert!(app.drawn_lines().len() < app.tree_lines().len());
    }

    #[test]
    fn a_file_that_joins_those_on_their_way_comes_out_with_them() {
        let fs = folders();
        let mut app = app_on(30, &fs);
        for (n, file) in (0..).zip(["a/a1", "a/a4"]) {
            for followed in read_of(file) {
                flow_for_event(&mut app, AppEvent::Followed(followed), &fs);
            }
            app.advance(test_fs::now() + FRAME * n, &fs);
        }

        let names: Vec<_> = on_their_way(&app)
            .into_iter()
            .map(|(name, _)| name)
            .collect();

        assert_eq!(names[..2], ["a1", "a4"]);
        assert_eq!(app.unfold.runs.len(), 1);
    }

    #[test]
    fn folders_that_part_leave_the_first_in_their_row() {
        let mut fs = test_fs::flat_fs(1);
        fs.dirs
            .get_mut(Path::new("/w"))
            .unwrap()
            .push(test_fs::dir("src", 1));
        let folders = ["auth", "store"].map(|name| test_fs::dir(name, 1));
        fs.dirs.insert("/w/src".into(), folders.into());
        for folder in ["auth", "store"] {
            let file = test_fs::file(&format!("{folder}.rs"), 1, 1);
            fs.dirs.insert(Path::new("/w/src").join(folder), vec![file]);
        }
        let mut app = app_on(30, &fs);
        for (n, file) in (0..).zip(["src/auth/auth.rs", "src/store/store.rs"]) {
            for followed in read_of(file) {
                flow_for_event(&mut app, AppEvent::Followed(followed), &fs);
            }
            app.advance(test_fs::now() + 40 * FRAME * n, &fs);
        }

        let names: Vec<_> = on_their_way(&app)
            .into_iter()
            .map(|(name, _)| name)
            .collect();

        assert_eq!(names, ["auth", "store", "store.rs"]);
    }
}
