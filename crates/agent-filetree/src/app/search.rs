//! Vim-style name search: a `/` prompt in the footer, and `n` / `N` to reveal the matches.

use std::cmp::Ordering;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use agent_filetree::keymap::Action;
use agent_filetree::search::{Found, Matcher, SearchJob};
use agent_filetree::tree::{CancelToken, Fs, Tree};
use crossterm::event::KeyEvent;

use super::prompt::{self, Edit, Prompt, Query};
use super::{App, Flow};

pub(super) const SEARCH: Action = Action {
    name: "search",
    default_keys: &["/"],
    group: "Search",
    description: "search names",
};
const SEARCH_NEXT: Action = Action {
    name: "search_next",
    default_keys: &["n"],
    group: "Search",
    description: "next match",
};
const SEARCH_PREV: Action = Action {
    name: "search_prev",
    default_keys: &["N"],
    group: "Search",
    description: "previous match",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&SEARCH, &SEARCH_NEXT, &SEARCH_PREV];

/// The prompt's query and the matches its walk has found so far.
#[derive(Debug, Default)]
pub struct Search {
    prompt: Prompt,
    /// Tags the current walk; a Found batch with another generation is stale.
    generation: u64,
    walk: Walk,
}

/// What the current query's walk has found; replaced whole on every restart.
#[derive(Debug, Default)]
struct Walk {
    cancel: CancelToken,
    /// Absolute, in arrival order.
    matches: Vec<PathBuf>,
    done: bool,
    /// Set by <CR> before any match arrived: the first batch with a match reveals it.
    reveal_on_first: bool,
    /// The walk queued for the loop to submit; taken by [`App::take_search_job`].
    job: Option<SearchJob>,
}

impl Search {
    /// Whether the footer shows the search: the prompt is open, or a query is kept.
    pub fn is_active(&self) -> bool {
        self.prompt.is_open() || !self.prompt.text().is_empty()
    }

    pub fn prompt(&self) -> &Prompt {
        &self.prompt
    }

    pub fn matcher(&self) -> Option<&Matcher> {
        if let Query::Valid(matcher) = self.prompt.query() {
            Some(matcher)
        } else {
            None
        }
    }

    pub fn match_count(&self) -> usize {
        self.walk.matches.len()
    }

    /// Whether the walk has sent its last batch.
    pub fn is_done(&self) -> bool {
        self.walk.done
    }

    /// Drops the matches `tree` hides.
    pub(super) fn drop_hidden(&mut self, tree: &Tree) {
        self.walk.matches.retain(|path| !tree.hides(path));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Direction {
    Next,
    Prev,
}

/// Performs `action` when it is one of this module's.
pub(super) fn perform(
    app: &mut App,
    action: &Action,
    count: Option<NonZeroUsize>,
    fs: &impl Fs,
) -> Option<Flow> {
    let count = count.map_or(1, NonZeroUsize::get);
    match action {
        a if a == &SEARCH => {
            app.clear_search();
            app.search.prompt.open();
            Some(Flow::Redraw)
        }
        a if a == &SEARCH_NEXT => Some(app.reveal_match(Direction::Next, count, fs)),
        a if a == &SEARCH_PREV => Some(app.reveal_match(Direction::Prev, count, fs)),
        _ => None,
    }
}

/// Edits the open prompt: characters type, `<BS>` deletes (closing an empty prompt), `<CR>`
/// keeps the search and moves to the next match (or to the first to arrive, before any has),
/// `<Esc>` and `<C-c>` clear it; the regex and folder keys toggle.
///
/// The editing keys are fixed, as in vim's cmdline; only the two toggles go through the keymap.
pub(super) fn type_key(app: &mut App, key: &KeyEvent, fs: &impl Fs) -> Flow {
    match prompt::edit(&mut app.search.prompt, key, &app.sections.keymap) {
        Edit::Changed => app.restart_search(),
        Edit::FolderToggled => {
            let folder = app.folder_under_cursor();
            app.search.prompt.toggle_folder(folder);
            app.restart_search();
        }
        Edit::Cleared => app.clear_search(),
        Edit::Submitted => {
            app.search.prompt.close();
            let walk = &mut app.search.walk;
            if let Query::Valid(_) = app.search.prompt.query()
                && walk.matches.is_empty()
                && !walk.done
            {
                walk.reveal_on_first = true;
            } else {
                app.reveal_match(Direction::Next, 1, fs);
            }
        }
        Edit::Ignored => return Flow::Continue,
    }

    Flow::Redraw
}

/// Records a batch from the current walk, less the paths the tree hides, moving to the first match
/// when `<CR>` asked for it before any arrived; a batch from an older walk is dropped.
pub(super) fn found(app: &mut App, found: Found, fs: &impl Fs) -> Flow {
    if found.generation != app.search.generation {
        return Flow::Continue;
    }

    let shown = found.paths.into_iter().filter(|path| !app.tree.hides(path));
    app.search.walk.matches.extend(shown);
    app.search.walk.done = found.done;

    if app.search.walk.reveal_on_first && !app.search.walk.matches.is_empty() {
        app.reveal_match(Direction::Next, 1, fs);
        // Stays armed when every match in the batch failed to reveal and was dropped.
        app.search.walk.reveal_on_first = app.search.walk.matches.is_empty();
    }

    Flow::Redraw
}

/// The least match after `from` in `order`, wrapping to the least overall; `Prev` mirrors it.
fn step<'a>(
    matches: &'a [PathBuf],
    from: &Path,
    direction: Direction,
    order: impl Fn(&Path, &Path) -> Ordering,
) -> Option<&'a Path> {
    let order = |a: &Path, b: &Path| match direction {
        Direction::Next => order(a, b),
        Direction::Prev => order(b, a),
    };
    let matches = || matches.iter().map(PathBuf::as_path);

    matches()
        .filter(|m| order(m, from).is_gt())
        .min_by(|a, b| order(a, b))
        .or_else(|| matches().min_by(|a, b| order(a, b)))
}

impl App {
    pub fn search(&self) -> &Search {
        &self.search
    }

    /// The walk the last query change asked for, if it has not been taken yet.
    pub fn take_search_job(&mut self) -> Option<SearchJob> {
        self.search.walk.job.take()
    }

    /// Cancels the current walk and starts over for the current query, queueing a walk when
    /// the query compiles.
    fn restart_search(&mut self) {
        let search = &mut self.search;
        search.walk.cancel.cancel();
        search.generation += 1;

        let cancel = CancelToken::new();
        let job = search.matcher().cloned().map(|matcher| SearchJob {
            generation: search.generation,
            root: search
                .prompt
                .folder()
                .map_or_else(|| self.tree.root().to_path_buf(), Path::to_path_buf),
            matcher,
            cancel: cancel.clone(),
        });
        search.walk = Walk {
            cancel,
            job,
            ..Walk::default()
        };
    }

    /// Searches again for the same query, still moving to the first match when `<CR>` asked for it
    /// and the walk this replaces was running.
    pub(super) fn repeat_search(&mut self) {
        let walk = &self.search.walk;
        let reveal_on_first = walk.reveal_on_first && !walk.done;

        self.restart_search();
        self.search.walk.reveal_on_first = reveal_on_first;
    }

    /// Closes the prompt and drops the query, its options and its matches.
    pub(super) fn clear_search(&mut self) {
        self.search.walk.cancel.cancel();
        self.search = Search {
            generation: self.search.generation + 1,
            ..Search::default()
        };
    }

    /// Reveals the match `count` steps from the cursor in `direction` and moves to it,
    /// dropping each match the tree cannot reveal.
    fn reveal_match(&mut self, direction: Direction, count: usize, fs: &impl Fs) -> Flow {
        let from = self
            .cursor_node()
            .map_or_else(|| self.tree.root().to_path_buf(), |id| self.tree.path(id));

        let mut dropped = false;
        while let Some(target) = self.nth_match(&from, direction, count)
            && target != from
        {
            match self.tree.load_ancestors(&target, fs) {
                // A newly listed folder can change which match is `count` steps away.
                Ok(true) => continue,
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(path = %target.display(), %error, "listing a folder failed");
                    self.drop_match(&target);
                    dropped = true;
                    continue;
                }
            }

            match self.tree.reveal(&target, fs) {
                Ok(Some(_)) => {
                    self.refresh_rows(self.tree.find(&target).or(self.cursor_node()));
                    return Flow::Redraw;
                }
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(path = %target.display(), %error, "listing a folder failed");
                }
            }
            self.drop_match(&target);
            dropped = true;
        }

        if dropped {
            self.refresh_rows(self.cursor_node());
            Flow::Redraw
        } else {
            Flow::Continue
        }
    }

    /// The match `count` steps from `from` in row order.
    fn nth_match(&self, from: &Path, direction: Direction, count: usize) -> Option<PathBuf> {
        // ponytail: scans every match with row_order per step; sort once per batch if slow.
        let mut target = from;
        for _ in 0..count {
            target = step(&self.search.walk.matches, target, direction, |a, b| {
                self.tree.row_order(a, b)
            })?;
        }
        Some(target.to_path_buf())
    }

    fn drop_match(&mut self, path: &Path) {
        self.search.walk.matches.retain(|m| m != path);
    }
}

#[cfg(test)]
mod tests {
    use std::assert_matches;
    use std::collections::HashMap;
    use std::time::{Duration, Instant};

    use agent_filetree::search::Syntax;
    use agent_filetree::tree::{DirEntry, SortOrder};
    use crossterm::event::{Event, KeyCode, KeyModifiers};

    use super::*;
    use crate::app::tests::{app, app_with_config, app_with_tree, feed};
    use crate::app::{AppEvent, Region, flow_for_event, flow_for_input};
    use crate::test_fs::{self, MemFs, SyntheticFs};

    const ROOT: &str = "/work/agent-filetree";

    fn paths(relative: &[&str]) -> Vec<PathBuf> {
        relative.iter().map(|p| Path::new(ROOT).join(p)).collect()
    }

    fn inject(app: &mut App, job: &SearchJob, relative: &[&str], done: bool) -> Flow {
        let found = Found {
            generation: job.generation,
            paths: paths(relative),
            done,
        };
        flow_for_event(app, AppEvent::Found(found), &test_fs::fixture_fs())
    }

    fn cursor_path(app: &App) -> PathBuf {
        let id = app.rows()[app.cursor()].id;
        let path = app.tree().path(id);
        path.strip_prefix(ROOT).unwrap().to_path_buf()
    }

    #[test]
    fn typing_queues_a_walk_and_cancels_the_last() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        feed(&mut app, "/d", &fs);
        let first = app.take_search_job().unwrap();
        feed(&mut app, "o", &fs);
        let second = app.take_search_job().unwrap();

        assert!(first.cancel.is_cancelled());
        assert!(!second.cancel.is_cancelled());
        assert!(second.generation > first.generation);
        assert!(app.take_search_job().is_none());
    }

    #[test]
    fn results_from_a_stale_walk_are_dropped() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "/d", &fs);
        let first = app.take_search_job().unwrap();
        feed(&mut app, "o", &fs);

        let flow = inject(&mut app, &first, &["docs"], false);

        assert_eq!(flow, Flow::Continue);
        assert_eq!(app.search().match_count(), 0);
    }

    #[test]
    fn enter_reveals_a_match_in_a_never_opened_folder() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "/config", &fs);
        let job = app.take_search_job().unwrap();
        inject(&mut app, &job, &["docs/config.md"], true);

        feed(&mut app, "<CR>", &fs);

        assert_eq!(cursor_path(&app), Path::new("docs/config.md"));
        assert_eq!(app.rows().len(), 18);
        let docs = app.tree().find(Path::new("docs")).unwrap();
        assert!(app.tree().node(docs).is_expanded());
    }

    #[test]
    fn enter_before_any_result_reveals_the_first() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "/config<CR>", &fs);
        let job = app.take_search_job().unwrap();

        inject(&mut app, &job, &["docs/config.md"], false);

        assert_eq!(cursor_path(&app), Path::new("docs/config.md"));
    }

    #[test]
    fn n_and_shift_n_wrap_around_in_row_order() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "/e", &fs);
        let job = app.take_search_job().unwrap();
        inject(
            &mut app,
            &job,
            &["README.md", "crates/core/lib.rs", "docs/config.md"],
            true,
        );

        let mut visits = Vec::new();
        for keys in ["<CR>", "n", "n", "n", "N"] {
            feed(&mut app, keys, &fs);
            visits.push(cursor_path(&app));
        }
        feed(&mut app, "2n", &fs);
        visits.push(cursor_path(&app));

        assert_eq!(
            visits,
            [
                "crates/core/lib.rs",
                "docs/config.md",
                "README.md",
                "crates/core/lib.rs",
                "README.md",
                "docs/config.md",
            ]
            .map(PathBuf::from)
        );
    }

    #[test]
    fn a_match_the_tree_cannot_reveal_is_dropped() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "/e", &fs);
        let job = app.take_search_job().unwrap();
        inject(&mut app, &job, &["docs/ghost.md", "README.md"], true);

        feed(&mut app, "<CR>n", &fs);

        assert_eq!(cursor_path(&app), Path::new("README.md"));
        assert_eq!(app.search().match_count(), 1);
    }

    #[test]
    fn hidden_names_never_match() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "H/e", &fs);
        let job = app.take_search_job().unwrap();

        inject(&mut app, &job, &[".git/HEAD", "README.md"], true);

        assert_eq!(app.search().match_count(), 1);
    }

    /// Panics when a folder is listed.
    struct UnlistableFs;

    impl Fs for UnlistableFs {
        fn read_dir(&self, dir: &Path) -> std::io::Result<Vec<DirEntry>> {
            panic!("listed {}", dir.display());
        }

        fn canonicalize(&self, path: &Path) -> std::io::Result<PathBuf> {
            Ok(path.to_path_buf())
        }

        fn read_to_string(&self, _path: &Path) -> std::io::Result<String> {
            Err(std::io::ErrorKind::NotFound.into())
        }
    }

    #[test]
    fn a_kept_search_drops_the_matches_a_new_root_hides() {
        let fs = MemFs {
            dirs: HashMap::from([
                (
                    "/w".into(),
                    vec![test_fs::dir(".config", 0), test_fs::file("b.txt", 1, 0)],
                ),
                ("/w/.config".into(), vec![test_fs::dir("x", 0)]),
                ("/w/.config/x".into(), vec![test_fs::file("a.txt", 1, 0)]),
            ]),
            ..MemFs::default()
        };
        let tree = Tree::new(Path::new("/w/.config/x"), SortOrder::default(), &fs).unwrap();
        let mut app = app_with_tree(tree);
        feed(&mut app, "H/a<CR>", &fs);
        let found = Found {
            generation: app.take_search_job().unwrap().generation,
            paths: vec!["/w/.config/x/a.txt".into()],
            done: true,
        };
        flow_for_event(&mut app, AppEvent::Found(found), &fs);

        feed(&mut app, "-", &fs);
        assert_eq!(app.search().match_count(), 1);
        feed(&mut app, "-", &fs);

        assert_eq!(app.root(), Path::new("/w"));
        assert_eq!(app.search().match_count(), 0);
        feed(&mut app, "n", &UnlistableFs);
    }

    #[test]
    fn n_visits_matches_below_an_unlisted_folder_in_row_order() {
        let root = Path::new(ROOT);
        let fs = MemFs {
            dirs: HashMap::from([
                (
                    root.to_path_buf(),
                    vec![test_fs::dir("docs", 0), test_fs::file("README.md", 1, 0)],
                ),
                (
                    root.join("docs"),
                    vec![test_fs::dir("zz", 0), test_fs::file("config.md", 1, 0)],
                ),
                (
                    root.join("docs/zz"),
                    vec![test_fs::file("config-old.md", 1, 0)],
                ),
            ]),
            ..MemFs::default()
        };
        let tree = Tree::new(root, SortOrder::default(), &fs).unwrap();
        let mut app = app_with_tree(tree);
        feed(&mut app, "/config", &fs);
        let job = app.take_search_job().unwrap();
        let found = Found {
            generation: job.generation,
            paths: paths(&["docs/config.md", "docs/zz/config-old.md", "README.md"]),
            done: true,
        };
        flow_for_event(&mut app, AppEvent::Found(found), &fs);

        let mut visits = Vec::new();
        for keys in ["<CR>", "n", "n"] {
            feed(&mut app, keys, &fs);
            visits.push(cursor_path(&app));
        }

        assert_eq!(
            visits,
            ["docs/zz/config-old.md", "docs/config.md", "README.md"].map(PathBuf::from)
        );
    }

    #[test]
    fn escape_clears_the_search() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "/ab", &fs);
        let job = app.take_search_job().unwrap();
        inject(&mut app, &job, &["README.md"], false);

        feed(&mut app, "<Esc>", &fs);

        let search = app.search();
        assert!(!search.prompt().is_open());
        assert_eq!(search.prompt().text(), "");
        assert_eq!(search.match_count(), 0);
        assert!(job.cancel.is_cancelled());
        assert!(!search.is_active());
    }

    #[test]
    fn backspace_on_an_empty_prompt_closes_it() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        feed(&mut app, "/a<BS>", &fs);
        assert!(app.search().prompt().is_open());
        feed(&mut app, "<BS>", &fs);

        assert!(!app.search().prompt().is_open());
    }

    #[test]
    fn prompt_keys_are_typed_not_performed() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        assert_eq!(feed(&mut app, "/q", &fs), Flow::Redraw);
        assert_eq!(app.search().prompt().text(), "q");

        let mut app = self::app();
        feed(&mut app, "/j", &fs);
        assert_eq!(app.cursor(), 0);
        assert_eq!(app.search().prompt().text(), "j");
    }

    #[test]
    fn an_invalid_regex_queues_no_walk() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        feed(&mut app, "/<C-r>(", &fs);

        assert!(app.take_search_job().is_none());
        assert_matches!(app.search().prompt().query(), Query::Invalid);
    }

    #[test]
    fn the_folder_key_limits_the_walk() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        feed(&mut app, "j/<C-f>x", &fs);
        assert_eq!(
            app.take_search_job().unwrap().root,
            Path::new("/work/agent-filetree/crates")
        );
        feed(&mut app, "<C-f>", &fs);
        assert_eq!(app.take_search_job().unwrap().root, Path::new(ROOT));

        let mut app = self::app();
        feed(&mut app, "G/<C-f>", &fs);
        assert_eq!(app.search().prompt().folder(), None);
    }

    #[test]
    fn a_remapped_regex_key_toggles_in_the_prompt() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with_config("[keymap]\nsearch_regex = [\"<C-t>\"]\n");

        feed(&mut app, "/<C-t>", &fs);
        assert_eq!(app.search().prompt().syntax(), Syntax::Regex);
        feed(&mut app, "<C-r>", &fs);

        assert_eq!(app.search().prompt().syntax(), Syntax::Regex);
        assert_eq!(app.search().prompt().text(), "");
    }

    #[test]
    fn typing_on_20000_rows_stays_under_a_frame() {
        let mut tree =
            Tree::new(Path::new("/synthetic"), SortOrder::default(), &SyntheticFs).unwrap();
        for row in tree.visible_rows() {
            tree.expand(row.id, &SyntheticFs).unwrap();
        }
        let mut app = app_with_tree(tree);
        assert_eq!(app.rows().len(), 20_000);
        feed(&mut app, "/", &SyntheticFs);

        for c in ['f', '1', '2'] {
            let key = Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
            let start = Instant::now();
            flow_for_input(&mut app, &key, &SyntheticFs);
            let elapsed = start.elapsed();

            assert!(elapsed < Duration::from_millis(16), "{c}: {elapsed:?}");
            assert!(app.take_search_job().is_some(), "{c}");
        }
    }

    #[test]
    fn step_wraps_in_both_directions() {
        let matches = [PathBuf::from("a"), PathBuf::from("b"), PathBuf::from("c")];
        let step = |from: &str, direction| {
            step(&matches, Path::new(from), direction, Path::cmp).map(Path::to_path_buf)
        };

        assert_eq!(step("b", Direction::Next), Some(PathBuf::from("c")));
        assert_eq!(step("b", Direction::Prev), Some(PathBuf::from("a")));
        assert_eq!(step("z", Direction::Next), Some(PathBuf::from("a")));
        assert_eq!(step("0", Direction::Prev), Some(PathBuf::from("c")));
    }

    #[test]
    fn a_match_moves_the_tree_cursor_and_the_active_preview_follows() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "7jl", &fs);
        assert_eq!(app.active_region(), Region::Preview);
        app.take_preview_request();
        feed(&mut app, "/config", &fs);
        let job = app.take_search_job().unwrap();
        inject(&mut app, &job, &["docs/config.md"], true);

        feed(&mut app, "<CR>", &fs);

        assert_eq!(cursor_path(&app), Path::new("docs/config.md"));
        assert_eq!(app.active_region(), Region::Preview);
        let preview_job = app
            .take_preview_request()
            .expect("the preview follows the match");
        assert_eq!(preview_job.path, Path::new(ROOT).join("docs/config.md"));
    }
}
