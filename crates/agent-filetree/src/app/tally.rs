//! Line counts that run up on the row of a file the agent changed, and the light that presses as
//! hard as the change was big.

use std::collections::{HashMap, HashSet};
use std::mem;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use agent_filetree::git_status::LineCounts;
use agent_filetree::theme;
use agent_filetree::theme::shimmer::{COUNT, counted, weight};
use agent_filetree_core::{Badge, Touch};
use ratatui::style::Color;

use super::hands::file_touches;
use super::shimmer::is_followed;
use super::{App, ColumnChoice, RepoView, ShownTouches};

/// From how heavy a press on a count runs up in bold.
const HEAVY: f32 = 0.8;

/// The counts that changed, and those that run up.
#[derive(Debug, Default)]
pub(super) struct Tallies {
    /// What each absolute path counted before git's newest read, until a frame shows its row.
    recounted: HashMap<PathBuf, LineCounts>,
    /// By absolute path.
    running: HashMap<PathBuf, Tally>,
}

/// A row's counts on their way from what they were.
#[derive(Debug)]
struct Tally {
    from: LineCounts,
    noted: SystemTime,
    /// How long from `noted` they wait for the row's name to come whole.
    waits: Duration,
    colour: Color,
    is_heavy: bool,
}

/// A row whose counts a call has just changed.
#[derive(Debug)]
struct Change {
    path: PathBuf,
    from: LineCounts,
    touch: Touch,
    is_count_shown: bool,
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
        let Some(root) = &before.counted_root else {
            return;
        };
        if after.counted_root.as_ref() != Some(root) {
            return;
        }
        let (before, after) = (&before.line_counts, &after.line_counts);
        let counted_in =
            |counts: &HashMap<_, LineCounts>, path| counts.get(path).copied().unwrap_or_default();

        for path in before.keys().chain(after.keys()) {
            let from = counted_in(before, path);
            if from != counted_in(after, path) {
                let recounted = &mut self.cascades.tallies.recounted;
                recounted.entry(root.join(path)).or_insert(from);
            }
        }
    }

    /// Runs up the counts that changed since the last frame on each row whose file a call has just
    /// changed, and presses its light as hard as the change was big.
    pub(super) fn note_tallies(&mut self, now: SystemTime) {
        // What the counts run up to comes with git's first read of a new root.
        if let Some(repo) = &self.repo
            && repo.counted_root.is_none()
        {
            return;
        }

        let recounted = mem::take(&mut self.cascades.tallies.recounted);
        let running = &mut self.cascades.tallies.running;
        running.retain(|_, tally| tally.age(now).is_some());
        if !self.can_fade() || recounted.is_empty() {
            return;
        }

        let (awaited, recounted) = recounted
            .into_iter()
            .partition(|(path, _)| self.cascades.is_awaited(path));
        self.cascades.tallies.recounted = awaited;
        for change in self.changes_among(recounted, now) {
            self.start_tally(change, now);
        }
    }

    /// Those of `recounted` that a call has just changed and that have a row.
    fn changes_among(
        &self,
        recounted: HashMap<PathBuf, LineCounts>,
        now: SystemTime,
    ) -> Vec<Change> {
        let Some(touches) = self.shown_touches() else {
            return Vec::new();
        };
        let newest = newest_changes(&touches, self.root(), now);
        let on_screen: HashSet<usize> = self.row_indexes_on_screen().collect();
        let shows_counts = self.columns().contains(&ColumnChoice::Git);

        recounted
            .into_iter()
            .filter_map(|(path, from)| {
                let &touch = newest.get(path.as_path())?;
                let row = self.row_of(&path)?;
                // An open folder leaves its counts to its rows.
                if self.tree.node(self.rows[row].id).is_expanded() {
                    return None;
                }

                Some(Change {
                    touch: touch.clone(),
                    path,
                    from,
                    is_count_shown: shows_counts && on_screen.contains(&row),
                })
            })
            .collect()
    }

    /// Presses the light on the row of `change`, and runs its counts up where they show.
    fn start_tally(&mut self, change: Change, now: SystemTime) {
        let Change {
            path, from, touch, ..
        } = change;
        let counts = self.repo().and_then(|repo| {
            let relative = path.strip_prefix(self.root()).ok()?;
            repo.line_counts.get(relative)
        });
        let to = counts.copied().unwrap_or_default();
        let changed_lines = to.added.abs_diff(from.added) + to.deleted.abs_diff(from.deleted);
        let weight = weight(changed_lines);
        self.cascades.press(&touch, &path, weight, now);
        if !change.is_count_shown {
            return;
        }

        let name_comes = self.cascades.name_comes(&touch, &path);
        let tally = Tally {
            from,
            noted: now,
            waits: name_comes
                .and_then(|comes| comes.duration_since(now).ok())
                .unwrap_or_default(),
            colour: theme::call_color(touch.badge),
            is_heavy: weight >= HEAVY,
        };
        self.cascades.tallies.running.insert(path, tally);
    }
}

/// The newest call that has just changed each file under `root`, and each folder above one.
fn newest_changes<'a>(
    touches: &'a ShownTouches<'_>,
    root: &'a Path,
    now: SystemTime,
) -> HashMap<&'a Path, &'a Touch> {
    let mut newest: HashMap<&Path, &Touch> = HashMap::new();
    let changes = file_touches(touches, root)
        .filter(|(_, touch)| matches!(touch.badge, Some(Badge::Edited | Badge::Created)))
        .filter(|(_, touch)| is_followed(touch, now));

    for (file, touch) in changes {
        for path in file.ancestors().take_while(|path| *path != root) {
            let last = newest.entry(path).or_insert(touch);
            if touch.at >= last.at {
                *last = touch;
            }
        }
    }

    newest
}

#[cfg(test)]
mod tests {
    use agent_filetree_core::{Activity, Kind, Phase};
    use ratatui::buffer::{Buffer, Cell};
    use ratatui::style::Modifier;

    use super::*;
    use crate::app::Cause;
    use crate::app::git::tests::hear_git;
    use crate::app::hands::tests::{blur, creation_of, fs_with, rescan};
    use crate::app::shimmer::tests::{ended_edit_of, hear, read_of, touch};
    use crate::app::tests::{app, app_with_config, feed};
    use crate::test_fs::{self, NOW_MS, ROOT};
    use crate::ui::tests::{render_after, van_helsing_shades};

    const WIDTH: u16 = 34;

    fn lines(added: u64, deleted: u64) -> LineCounts {
        LineCounts { added, deleted }
    }

    fn at(ms: u64) -> SystemTime {
        test_fs::now() + Duration::from_millis(ms)
    }

    /// Reads git `ms` after the fixture's now, which counts `counts`, and draws a frame.
    fn read_git(app: &mut App, counts: &[(&str, LineCounts)], ms: u64) {
        hear_git(app, &[], counts);
        app.advance(at(ms), &test_fs::fixture_fs());
    }

    /// Has the agent start a shell call in `crates`, and takes the tree there.
    fn move_to_crates(app: &mut App) {
        let fs = test_fs::fixture_fs();
        blur(app);
        let call = Activity {
            commands: vec!["cargo test".into()],
            location: Path::new(ROOT).join("crates"),
            at: NOW_MS + 200,
            ..test_fs::activity("call_test", Kind::Shell, Phase::Started)
        };
        hear(app, call);

        assert!(app.make_agent_move(at(200), &fs));
    }

    /// An app whose agent edited `crates/Cargo.toml`, where git had counted 500 added lines.
    fn edited_in_crates() -> App {
        let mut app = app();
        app.set_viewport(24);
        app.set_shades(&van_helsing_shades());
        read_git(&mut app, &[("crates/Cargo.toml", lines(500, 0))], 0);
        touch(&mut app, ended_edit_of("crates/Cargo.toml", NOW_MS));
        app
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
        let last = |app: &mut App, ms| {
            let cells = row(app, "modified.rs", ms);
            let is_digit = |cell: &Cell| {
                cell.symbol()
                    .starts_with(|sign: char| sign.is_ascii_digit())
            };
            cells.into_iter().rfind(is_digit).unwrap()
        };

        assert_eq!(last(&mut app, 340).fg, Color::Rgb(0xff, 0xff, 0x80));
        assert!(last(&mut app, 340).modifier.contains(Modifier::BOLD));
        let resting = last(&mut app, 5_000);
        assert!(!resting.modifier.contains(Modifier::BOLD));
        assert_eq!(resting.fg, last(&mut app, 5_016).fg);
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
            // The light has crossed the name by then, and presses it.
            let cell = row(&mut app, "modified.rs", 1_500)[4].clone();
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
    fn a_closed_folders_counts_run_up_with_those_inside_it() {
        let mut app = app();
        app.set_viewport(24);
        app.set_shades(&van_helsing_shades());
        read_git(&mut app, &[], 0);
        touch(&mut app, ended_edit_of("crates/Cargo.toml", NOW_MS));
        app.advance(at(0), &test_fs::fixture_fs());
        let folder = Path::new(ROOT).join("crates");
        let id = app.tree.find(&folder).unwrap();
        app.tree.collapse(id);
        app.refresh_rows(Cause::User(None));

        read_git(&mut app, &[("crates", lines(180, 42))], 300);

        assert!(numbers(&row(&mut app, "crates", 316))[0] < 180);
        assert_eq!(numbers(&row(&mut app, "crates", 700)), [180, 42]);
    }

    #[test]
    fn the_first_counts_after_a_move_of_the_root_are_right_at_once() {
        let mut app = edited_in_crates();
        move_to_crates(&mut app);
        app.advance(at(200), &test_fs::fixture_fs());

        read_git(&mut app, &[("Cargo.toml", lines(501, 0))], 300);

        assert_eq!(numbers(&row(&mut app, "Cargo.toml", 300)), [501]);
    }

    #[test]
    fn counts_read_just_before_a_move_of_the_root_run_up_after_it() {
        let mut app = edited_in_crates();
        hear_git(&mut app, &[], &[("crates/Cargo.toml", lines(700, 0))]);
        move_to_crates(&mut app);
        app.advance(at(200), &test_fs::fixture_fs());

        read_git(&mut app, &[("Cargo.toml", lines(700, 0))], 300);

        let first = numbers(&row(&mut app, "Cargo.toml", 316))[0];
        assert!((500..700).contains(&first), "{first}");
        assert_eq!(numbers(&row(&mut app, "Cargo.toml", 700)), [700]);
    }

    #[test]
    fn the_frames_go_on_until_the_counts_are_at_rest() {
        let app = edited(app(), lines(0, 0), lines(180, 42));

        assert!(app.is_animating(at(570)));
    }

    #[test]
    fn counts_take_the_faster_frames_only_while_they_show() {
        let shown = edited(app(), lines(0, 0), lines(180, 42));
        // Past the light's own stroke, so only the counts can ask.
        assert!(shown.is_stroking(at(500)));

        let mut covered = shown;
        let id = covered.tree.find(&Path::new(ROOT).join("modified.rs"));
        covered.refresh_rows(Cause::User(id));
        feed(&mut covered, "<CR>", &test_fs::fixture_fs());
        assert!(covered.is_page_covering());
        assert!(!covered.is_stroking(at(500)), "under a page");
        assert!(!covered.is_animating(at(500)), "under a page");

        let hidden = app_with_config("[tree]\ncolumns = []\n");
        let hidden = edited(hidden, lines(0, 0), lines(180, 42));
        assert!(!hidden.is_stroking(at(500)), "without the Git column");
    }

    #[test]
    fn counts_off_screen_ask_for_no_frames() {
        let mut app = app();
        app.set_viewport(3);
        app.set_shades(&van_helsing_shades());
        read_git(&mut app, &[], 0);
        touch(&mut app, read_of("README.md", NOW_MS - 600_000));
        app.give_to_user();
        hear(&mut app, ended_edit_of("modified.rs", NOW_MS));

        read_git(&mut app, &[("modified.rs", lines(180, 42))], 300);

        assert!(!app.is_stroking(at(300)));
        assert!(!app.is_animating(at(300)));
    }
}
