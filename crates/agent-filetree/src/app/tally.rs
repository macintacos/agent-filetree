//! Line counts that run up on the row of a file the agent changed, and the light that presses as
//! hard as the change was big.

use std::collections::HashMap;
use std::mem;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use agent_filetree::git_status::LineCounts;
use agent_filetree::theme;
use agent_filetree::theme::shimmer::{COUNT, counted, weight};
use agent_filetree_core::Badge;
use ratatui::style::Color;

use super::App;
use super::git::RepoView;
use super::shimmer::is_followed;

/// From how heavy a press on a count runs up in bold.
const HEAVY: f32 = 0.8;

/// The counts that changed, and those that run up.
#[derive(Debug, Default)]
pub(super) struct Tallies {
    /// What each root-relative path counted before git's newest read, until a frame shows its row.
    recounted: HashMap<PathBuf, LineCounts>,
    /// By absolute path.
    running: HashMap<PathBuf, Tally>,
}

/// A row's counts on their way from what they were.
#[derive(Debug)]
struct Tally {
    from: LineCounts,
    noted: SystemTime,
    /// How long from `noted` they wait for the row's name to be written.
    waits: Duration,
    colour: Color,
    is_heavy: bool,
}

/// What a row counts while its counts run up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tallied {
    pub counts: LineCounts,
    /// The colour of the call that changed the file.
    pub colour: Color,
    pub is_heavy: bool,
}

impl Tally {
    /// How long its counts have run at `now`; `None` once they are at rest, or the clock was set
    /// back.
    fn age(&self, now: SystemTime) -> Option<Duration> {
        let age = now.duration_since(self.noted).ok()?;

        Some(age.saturating_sub(self.waits)).filter(|&age| age < COUNT)
    }
}

impl Tallies {
    /// What the row at `path`, which now counts `to`, shows at `now`; `None` once its counts are at
    /// rest.
    pub(super) fn at(&self, path: &Path, to: LineCounts, now: SystemTime) -> Option<Tallied> {
        let tally = self.running.get(path)?;
        let age = tally.age(now)?;

        Some(Tallied {
            counts: LineCounts {
                added: counted(tally.from.added, to.added, age),
                deleted: counted(tally.from.deleted, to.deleted, age),
            },
            colour: tally.colour,
            is_heavy: tally.is_heavy,
        })
    }

    pub(super) fn is_counting(&self, now: SystemTime) -> bool {
        self.running.values().any(|tally| tally.age(now).is_some())
    }
}

impl App {
    /// Notes what each path counted before `repo`, git's newest read, where that changed.
    pub(super) fn note_recounted(&mut self, repo: Option<&RepoView>) {
        let (Some(before), Some(after)) = (&self.repo, repo) else {
            return;
        };
        let (before, after) = (&before.line_counts, &after.line_counts);
        let count =
            |counts: &HashMap<_, LineCounts>, path| counts.get(path).copied().unwrap_or_default();

        for path in before.keys().chain(after.keys()) {
            let from = count(before, path);
            if from != count(after, path) {
                let recounted = &mut self.cascades.tallies.recounted;
                recounted.entry(path.clone()).or_insert(from);
            }
        }
    }

    /// Runs up the counts that changed since the last frame on each row whose file a call has just
    /// changed, and presses its light as hard as the change was big.
    pub(super) fn note_tallies(&mut self, now: SystemTime) {
        let recounted = mem::take(&mut self.cascades.tallies.recounted);
        let running = &mut self.cascades.tallies.running;
        running.retain(|_, tally| tally.age(now).is_some());
        if !self.can_fade() {
            return;
        }

        for (path, from) in recounted {
            let file = self.root().join(&path);
            if self.row_of(&file).is_some() {
                self.start_tally(&path, file, from, now);
            } else if self.cascades.is_awaited(&file) {
                self.cascades.tallies.recounted.insert(path, from);
            }
        }
    }

    /// Runs the counts of the row at `file`, `path` from the root, up from `from`.
    fn start_tally(&mut self, path: &Path, file: PathBuf, from: LineCounts, now: SystemTime) {
        let (Some(touches), Some(id)) = (self.shown_touches(), self.tree.find(&file)) else {
            return;
        };
        let newest = touches
            .on_row(self.tree.node(id), &file)
            .filter(|touch| matches!(touch.badge, Some(Badge::Edited | Badge::Created)))
            .filter(|touch| is_followed(touch, now))
            .max_by_key(|touch| touch.at);
        let Some(touch) = newest.cloned() else {
            return;
        };

        let counts = self.repo().and_then(|repo| repo.line_counts.get(path));
        let to = counts.copied().unwrap_or_default();
        let lines = to.added.abs_diff(from.added) + to.deleted.abs_diff(from.deleted);
        let weight = weight(lines);
        self.cascades.press(&touch, &file, weight, now);

        let begins = self.cascades.begins(&touch, &file);
        let tally = Tally {
            from,
            noted: now,
            waits: begins.duration_since(now).unwrap_or_default(),
            colour: theme::call_color(touch.badge),
            is_heavy: weight >= HEAVY,
        };
        self.cascades.tallies.running.insert(file, tally);
    }
}

#[cfg(test)]
mod tests {
    use agent_filetree::git_status::{Branch, GitRead, Head, Repo};
    use agent_filetree_core::Phase;
    use ratatui::buffer::{Buffer, Cell};
    use ratatui::style::Modifier;

    use super::*;
    use crate::app::hands::tests::{creation_of, fs_with, rescan};
    use crate::app::shimmer::tests::{ended_edit_of, touch};
    use crate::app::tests::{app, app_with_config};
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs::{self, NOW_MS, ROOT};
    use crate::ui::tests::{render_after, van_helsing_shades};

    const WIDTH: u16 = 34;

    fn lines(added: u64, deleted: u64) -> LineCounts {
        LineCounts { added, deleted }
    }

    /// Reads git `ms` after the fixture's now, which counts `counts`.
    fn read_git(app: &mut App, counts: &[(&str, LineCounts)], ms: u64) {
        let read = GitRead {
            root: PathBuf::from(ROOT),
            repo: Some(Repo {
                branch: Branch {
                    head: Head::Branch("main".into()),
                    upstream: None,
                    ahead_behind: None,
                    dirty: counts.len(),
                },
                statuses: HashMap::new(),
                line_counts: counts
                    .iter()
                    .map(|&(path, counts)| (path.into(), counts))
                    .collect(),
            }),
        };
        let fs = test_fs::fixture_fs();
        flow_for_event(app, AppEvent::GitRead(read), &fs);
        app.advance(test_fs::now() + Duration::from_millis(ms), &fs);
    }

    /// `app` 300 ms after its agent edited `modified.rs`, as git counts `to` where it counted `from`.
    fn edited(mut app: App, from: LineCounts, to: LineCounts) -> App {
        app.set_viewport(24);
        app.set_shades(&van_helsing_shades());
        read_git(&mut app, &[("modified.rs", from)], 0);
        touch(&mut app, ended_edit_of("modified.rs", NOW_MS));
        read_git(&mut app, &[("modified.rs", to)], 300);
        app
    }

    /// The cells of the row that names `file`, `ms` after the fixture's now.
    fn row(app: &mut App, file: &str, ms: u64) -> Vec<Cell> {
        let drawn = render_after(app, (WIDTH, 24), Duration::from_millis(ms));
        let buffer: &Buffer = drawn.backend().buffer();
        let cells = |y| (0..WIDTH).map(move |x| buffer[(x, y)].clone());
        let text = |y| {
            cells(y)
                .map(|cell| cell.symbol().to_owned())
                .collect::<String>()
        };
        let y = (0..24).find(|&y| text(y).contains(&format!(" {file} ")));

        cells(y.unwrap_or_else(|| panic!("no row {file}"))).collect()
    }

    /// The counts at the right end of `row`, blanks before them included.
    fn end(row: &[Cell]) -> String {
        row[20..].iter().map(Cell::symbol).collect()
    }

    fn numbers(row: &[Cell]) -> Vec<u64> {
        let digits = |word: &str| word.trim_start_matches(['+', '−']).parse().ok();
        end(row).split_whitespace().filter_map(digits).collect()
    }

    #[test]
    fn an_edits_counts_run_up_from_what_they_were() {
        let mut app = edited(app(), lines(10, 2), lines(180, 42));

        let frames: Vec<_> = (300..700)
            .step_by(16)
            .map(|ms| numbers(&row(&mut app, "modified.rs", ms)))
            .collect();

        assert!(frames[0][0] < 40, "{frames:?}");
        for side in [0, 1] {
            let counts = frames.iter().map(|frame| frame[side]);
            assert!(counts.clone().is_sorted(), "{frames:?}");
            assert!(counts.collect::<std::collections::HashSet<_>>().len() > 5);
        }
        assert_eq!(frames.last().unwrap(), &[180, 42]);
    }

    #[test]
    fn each_digit_keeps_its_place_as_the_counts_run() {
        let mut app = edited(app(), lines(0, 0), lines(180, 42));
        let resting = end(&row(&mut app, "modified.rs", 5_000));

        for ms in (300..700).step_by(16) {
            let running = end(&row(&mut app, "modified.rs", ms));

            let last_digits = |text: &str| -> Vec<usize> {
                let ends = |(at, pair): (usize, &[char])| {
                    (pair[0].is_ascii_digit() && !pair[1].is_ascii_digit()).then_some(at)
                };
                let mut text: Vec<char> = text.chars().collect();
                text.push(' ');
                text.windows(2).enumerate().filter_map(ends).collect()
            };
            let resting = last_digits(&resting);
            let running_ends = last_digits(&running);
            assert!(
                running_ends.iter().all(|end| resting.contains(end)),
                "{running:?}"
            );
        }
    }

    #[test]
    fn a_count_shows_no_zero_on_its_way_up() {
        let mut app = edited(app(), lines(0, 0), lines(180, 42));

        for ms in (300..700).step_by(16) {
            let row = row(&mut app, "modified.rs", ms);
            assert!(!numbers(&row).contains(&0), "{:?}", end(&row));
        }
    }

    #[test]
    fn counts_run_in_the_calls_colour_and_rest_quiet() {
        let mut app = edited(app(), lines(0, 0), lines(180, 42));
        let last = |app: &mut App, ms| row(app, "modified.rs", ms).pop().unwrap();

        assert_eq!(last(&mut app, 340).fg, Color::Rgb(0xff, 0xff, 0x80));
        assert!(last(&mut app, 340).modifier.contains(Modifier::BOLD));
        let resting = last(&mut app, 5_000);
        assert!(!resting.modifier.contains(Modifier::BOLD));
        assert_eq!(
            resting.fg,
            row(&mut app, "modified.rs", 5_016).pop().unwrap().fg
        );
        assert_ne!(resting.fg, Color::Rgb(0xff, 0xff, 0x80));
    }

    #[test]
    fn counts_that_go_down_are_right_at_once() {
        let mut app = edited(app(), lines(180, 42), lines(3, 1));

        assert_eq!(numbers(&row(&mut app, "modified.rs", 300)), [3, 1]);
    }

    #[test]
    fn the_name_lights_up_harder_for_a_bigger_edit() {
        let ground = |to| {
            let mut app = edited(app(), lines(0, 0), to);
            let cell = row(&mut app, "modified.rs", 450)[4].clone();
            let Color::Rgb(red, green, _) = cell.bg else {
                panic!("{:?} is no light", cell.bg);
            };
            u16::from(red) + u16::from(green)
        };

        assert!(ground(lines(150, 42)) > ground(lines(1, 0)) + 40);
    }

    #[test]
    fn a_new_files_count_runs_up_once_its_name_is_written() {
        let mut app = app();
        app.set_viewport(24);
        app.set_shades(&van_helsing_shades());
        read_git(&mut app, &[], 0);
        touch(&mut app, creation_of(&["new.rs"], Phase::Succeeded, NOW_MS));
        read_git(&mut app, &[("new.rs", lines(42, 0))], 100);

        rescan(&mut app, &fs_with(&["new.rs"]), 200);

        assert!(numbers(&row(&mut app, "new.rs", 230))[0] < 42);
        assert_eq!(numbers(&row(&mut app, "new.rs", 600)), [42]);
    }

    #[test]
    fn a_count_someone_else_changed_is_right_at_once() {
        let mut app = app();
        app.set_viewport(24);
        app.set_shades(&van_helsing_shades());
        read_git(&mut app, &[], 0);
        read_git(&mut app, &[("modified.rs", lines(180, 0))], 300);

        assert_eq!(numbers(&row(&mut app, "modified.rs", 300)), [180]);
    }

    #[test]
    fn counts_are_right_at_once_with_the_shimmer_off() {
        let still = app_with_config("[shimmer]\nenabled = false\n");
        let mut app = edited(still, lines(0, 0), lines(180, 42));

        assert_eq!(numbers(&row(&mut app, "modified.rs", 300)), [180, 42]);
    }

    #[test]
    fn the_frames_go_on_until_the_counts_are_at_rest() {
        let app = edited(app(), lines(0, 0), lines(180, 42));
        let ms = |ms| test_fs::now() + Duration::from_millis(ms);

        assert!(app.is_animating(ms(570)));
    }
}
