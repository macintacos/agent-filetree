//! Vim-style name search: a `/` prompt in the footer, and `n` / `N` to reveal the matches.

use std::collections::HashSet;
use std::mem;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use agent_filetree::keymap::Action;
use agent_filetree::search::{Found, Matcher, SearchJob};
use agent_filetree::tree::{CancelToken, Fs, Row, Tree};
use crossterm::event::KeyEvent;

use super::preview::PageAside;
use super::prompt::{self, Edit, Prompt, Query};
use super::step::Direction;
use super::{App, Flow};

pub(super) const SEARCH: Action = Action {
    name: "search",
    default_keys: &["/"],
    description: "search names",
};
const SEARCH_NEXT: Action = Action {
    name: "search_next",
    default_keys: &["n"],
    description: "next match",
};
const SEARCH_PREV: Action = Action {
    name: "search_prev",
    default_keys: &["N"],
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
    /// Some while the prompt is open.
    start: Option<Start>,
}

/// What the tree showed when the prompt opened, which each new query searches from and `<Esc>`
/// returns to.
#[derive(Debug)]
struct Start {
    cursor: PathBuf,
    /// The first row shown.
    top: usize,
    /// The folders opened since to show a match.
    opened: Vec<PathBuf>,
    /// The page that had the keys.
    page: Option<PageAside>,
}

/// What the current query's walk has found; replaced whole on every restart.
#[derive(Debug, Default)]
struct Walk {
    cancel: CancelToken,
    /// Absolute.
    matches: HashSet<PathBuf>,
    /// The matching names on the tree's rows that the finished walk left out, such as one git
    /// ignores; absolute.
    left_out: Vec<PathBuf>,
    done: bool,
    /// Set by <CR> before any match arrived: the first batch with a match reveals it.
    reveal_on_first: bool,
    /// The walk queued for the loop to submit; taken by [`App::take_search_job`].
    job: Option<SearchJob>,
}

impl Walk {
    /// Every match so far, in no order.
    fn all(&self) -> Vec<PathBuf> {
        self.matches.iter().chain(&self.left_out).cloned().collect()
    }
}

impl Search {
    /// Whether the prompt is open or a query is kept.
    pub fn is_active(&self) -> bool {
        self.prompt.is_open() || !self.prompt.text().is_empty()
    }

    pub fn prompt(&self) -> &Prompt {
        &self.prompt
    }

    /// Where the cursor was when the open prompt opened.
    pub(super) fn start_path(&self) -> Option<&Path> {
        self.start.as_ref().map(|start| start.cursor.as_path())
    }

    pub fn matcher(&self) -> Option<&Matcher> {
        if let Query::Valid(matcher) = self.prompt.query() {
            Some(matcher)
        } else {
            None
        }
    }

    pub fn match_count(&self) -> usize {
        self.walk.matches.len() + self.walk.left_out.len()
    }

    /// The one folder searched, when the search is limited to one.
    pub fn folder(&self) -> Option<&Path> {
        self.prompt.folder()
    }

    /// Whether the walk has sent its last batch.
    pub fn is_done(&self) -> bool {
        self.walk.done
    }

    /// Drops the matches `tree` hides.
    pub(super) fn drop_hidden(&mut self, tree: &Tree) {
        self.walk.matches.retain(|path| !tree.hides(path));
    }

    /// Looks for the matching names on `rows` that the walk left out, once it is done.
    pub(super) fn note_rows(&mut self, tree: &Tree, rows: &[Row]) {
        let Some(matcher) = self.matcher().filter(|_| self.walk.done) else {
            return;
        };

        let left_out = rows
            .iter()
            .filter(|row| matcher.is_match(&tree.node(row.id).name().to_string_lossy()))
            .map(|row| tree.path(row.id))
            .filter(|path| is_searched(self.folder(), path))
            .filter(|path| !self.walk.matches.contains(path))
            .collect();
        self.walk.left_out = left_out;
    }
}

/// Whether a search looks at the name of `path`: it lies in `folder`, or the search has no limit.
pub fn is_searched(folder: Option<&Path>, path: &Path) -> bool {
    folder.is_none_or(|folder| path != folder && path.starts_with(folder))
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
            let page = app.set_page_aside();
            app.clear_search();
            app.search.prompt.open();
            app.search.start = app.row_path(app.cursor()).map(|cursor| Start {
                cursor,
                top: app.tree_lines().row_from(app.offset()),
                opened: Vec::new(),
                page,
            });
            Some(Flow::Redraw)
        }
        a if a == &SEARCH_NEXT => Some(app.reveal_match(Direction::Next, count, fs)),
        a if a == &SEARCH_PREV => Some(app.reveal_match(Direction::Prev, count, fs)),
        _ => None,
    }
}

/// Edits the open prompt: characters type, `<BS>` deletes (closing an empty prompt), `<CR>`
/// keeps the search and the cursor's match (or moves to the first to arrive, before any has),
/// `<Esc>` and `<C-c>` clear it and put the cursor and the page back; the regex and folder keys toggle.
///
/// The editing keys are fixed, as in vim's cmdline; only the two toggles go through the keymap.
pub(super) fn type_key(app: &mut App, key: &KeyEvent) -> Flow {
    let edit = prompt::edit(&mut app.search.prompt, key, &app.sections.keymap);
    apply(app, &edit)
}

/// Turns the option of the open prompt that `action` names on or off.
pub(super) fn toggle(app: &mut App, action: &Action) -> Flow {
    let edit = prompt::toggle(&mut app.search.prompt, action);
    apply(app, &edit)
}

fn apply(app: &mut App, edit: &Edit) -> Flow {
    match edit {
        Edit::Changed => app.restart_search(),
        Edit::FolderToggled => {
            let folder = app.folder_to_search();
            app.search.prompt.toggle_folder(folder);
            app.restart_search();
        }
        Edit::Cleared => {
            app.return_to_start();
            let page = app.search.start.take().and_then(|start| start.page);
            app.clear_search();
            if let Some(page) = page {
                app.return_to_page(page);
            }
        }
        Edit::Submitted => {
            app.keep_search();
            let walk = &mut app.search.walk;
            if walk.matches.is_empty() && !walk.done {
                walk.reveal_on_first = true;
            }
        }
        Edit::Ignored => return Flow::Continue,
    }

    // Without a walk, no batch will move the cursor off the last query's match.
    if app.search.walk.job.is_none() {
        app.return_to_start();
    }

    Flow::Redraw
}

/// Records a batch from the current walk, less the paths the tree hides, moving to the first match
/// while the prompt is open, or when `<CR>` asked for it before any arrived; a batch from an older
/// walk is dropped.
pub(super) fn found(app: &mut App, found: Found, fs: &impl Fs) -> Flow {
    if found.generation != app.search.generation {
        return Flow::Continue;
    }

    let mut paths = found.paths;
    paths.retain(|path| !app.tree.hides(path));
    app.search.walk.matches.extend(paths.iter().cloned());
    app.search.walk.done = found.done;
    app.search.note_rows(&app.tree, &app.rows);

    if app.search.prompt.is_open() {
        app.show_first_match(paths, fs);
    } else if app.search.walk.reveal_on_first && app.search.match_count() > 0 {
        app.reveal_match(Direction::Next, 1, fs);
        // Stays armed when every match in the batch failed to reveal and was dropped.
        app.search.walk.reveal_on_first = app.search.match_count() == 0;
    }

    Flow::Redraw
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

    /// Closes the prompt and keeps its query and its matches, with the cursor where it is.
    pub(super) fn keep_search(&mut self) {
        self.search.prompt.close();
        self.search.start = None;
    }

    /// Puts the cursor on the first match from where it was when the prompt opened, or back there
    /// when nothing matches, after a batch of `found`.
    fn show_first_match(&mut self, found: Vec<PathBuf>, fs: &impl Fs) {
        let candidates = self.first_match_candidates(found);
        self.return_to_start();

        let Some(start) = &self.search.start else {
            return;
        };
        let walk = &self.search.walk;
        if !walk.matches.contains(&start.cursor) && !walk.left_out.contains(&start.cursor) {
            self.reveal_among(candidates, Direction::Next, 1, fs);
        }
    }

    /// The matches that can be the first after a batch of `found`: those, and the one shown, which
    /// every earlier match comes after. After the last batch it is any of them, because a listing
    /// may have changed during the walk.
    fn first_match_candidates(&self, mut found: Vec<PathBuf>) -> Vec<PathBuf> {
        let walk = &self.search.walk;
        if walk.done {
            return walk.all();
        }

        let shown = self.row_path(self.cursor());
        found.extend(shown.filter(|path| walk.matches.contains(path)));

        found
    }

    /// While the prompt is open, puts back the cursor and the scroll from when it opened, and
    /// closes the folders opened since to show a match.
    fn return_to_start(&mut self) {
        let Some(start) = &mut self.search.start else {
            return;
        };
        let opened = mem::take(&mut start.opened);
        let (cursor, top) = (start.cursor.clone(), start.top);

        if !opened.is_empty() {
            for folder in opened {
                if let Some(id) = self.tree.find(&folder) {
                    self.tree.collapse(id);
                }
            }
            self.refresh_rows(self.cursor_node());
        }
        if let Some(row) = self.row_of(&cursor) {
            let lines = self.tree_lines();
            self.view.move_to(row, lines);
            self.view.hold(top, 0, lines);
        }
    }

    /// Records which of the folders above `path` are closed, for `<Esc>` to close again once a
    /// match has opened them.
    pub(super) fn note_opening(&mut self, path: &Path) {
        let Some(start) = &mut self.search.start else {
            return;
        };

        let closed = path.ancestors().skip(1).filter(|folder| {
            self.tree
                .find(folder)
                .is_some_and(|id| !self.tree.node(id).is_expanded())
        });
        start.opened.extend(closed.map(Path::to_path_buf));
    }

    /// Closes the prompt and drops the query, its options and its matches.
    pub(super) fn clear_search(&mut self) {
        self.search.walk.cancel.cancel();
        self.search = Search {
            generation: self.search.generation + 1,
            ..Search::default()
        };
    }

    /// Goes to the match `count` steps from the cursor in `direction`, dropping each match the
    /// tree cannot show.
    fn reveal_match(&mut self, direction: Direction, count: usize, fs: &impl Fs) -> Flow {
        self.reveal_among(self.search.walk.all(), direction, count, fs)
    }

    /// [`Self::reveal_match`] among `paths` alone.
    fn reveal_among(
        &mut self,
        paths: Vec<PathBuf>,
        direction: Direction,
        count: usize,
        fs: &impl Fs,
    ) -> Flow {
        let (flow, dropped) = self.step_through(paths, direction, count, fs);
        for path in &dropped {
            self.search.walk.matches.remove(path);
        }

        flow
    }
}

#[cfg(test)]
mod tests {
    use std::assert_matches;
    use std::collections::HashMap;
    use std::time::{Duration, Instant};

    use agent_filetree::search::Syntax;
    use agent_filetree::tree::SortOrder;
    use crossterm::event::{Event, KeyCode, KeyModifiers};
    use ratatui::layout::Rect;

    use super::*;
    use crate::app::tests::{app, app_with_config, app_with_tree, feed};
    use crate::app::{AppEvent, Region, flow_for_event, flow_for_input};
    use crate::test_fs::{self, MemFs, SyntheticFs};

    const ROOT: &str = "/work/agent-filetree";

    /// An app over `SyntheticFs` with every folder open.
    fn app_with_synthetic_rows() -> App {
        let mut tree =
            Tree::new(Path::new("/synthetic"), SortOrder::default(), &SyntheticFs).unwrap();
        for row in tree.visible_rows() {
            tree.expand(row.id, &SyntheticFs).unwrap();
        }

        app_with_tree(tree)
    }

    fn paths(relative: &[&str]) -> Vec<PathBuf> {
        relative.iter().map(|p| Path::new(ROOT).join(p)).collect()
    }

    /// Delivers a batch of `job`'s walk. A test that types a query no row's name matches leaves
    /// the matches to this batch alone.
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

    /// Types `keys` and delivers the walk they start, which finds `relative`.
    fn search_for(app: &mut App, keys: &str, relative: &[&str]) {
        feed(app, keys, &test_fs::fixture_fs());
        let job = app.take_search_job().unwrap();
        inject(app, &job, relative, true);
    }

    fn is_open(app: &App, folder: &str) -> bool {
        let id = app.tree().find(Path::new(folder)).unwrap();
        app.tree().node(id).is_expanded()
    }

    #[test]
    fn a_batch_is_compared_with_the_match_shown_and_the_last_with_every_one() {
        let mut app = app_with_synthetic_rows();
        feed(&mut app, "/f", &SyntheticFs);
        let job = app.take_search_job().unwrap();
        let matches: Vec<PathBuf> = (0..100)
            .flat_map(|dir| (0..199).map(move |file| (dir, file)))
            .map(|(dir, file)| PathBuf::from(format!("/synthetic/d{dir:03}/f{file:03}")))
            .rev()
            .collect();

        for batch in matches.chunks(512) {
            let found = Found {
                generation: job.generation,
                paths: batch.to_vec(),
                done: false,
            };
            flow_for_event(&mut app, AppEvent::Found(found), &SyntheticFs);

            let first = app.row_path(app.cursor()).unwrap();
            assert_eq!(&first, batch.last().unwrap());
            assert_eq!(app.first_match_candidates(Vec::new()), [first]);
        }

        app.search.walk.done = true;
        assert_eq!(app.first_match_candidates(Vec::new()).len(), matches.len());
    }

    #[test]
    fn typing_moves_to_the_first_match_from_where_the_cursor_was() {
        let mut app = app();
        let start = cursor_path(&app);
        assert!(!is_open(&app, "docs"));

        search_for(&mut app, "/z", &["README.md", "docs/config.md"]);
        assert_eq!(cursor_path(&app), Path::new("docs/config.md"));

        search_for(&mut app, "a", &["README.md"]);
        assert_eq!(cursor_path(&app), Path::new("README.md"));
        assert!(!is_open(&app, "docs"), "opened only for the last query");

        search_for(&mut app, "t", &[]);
        assert_eq!(cursor_path(&app), start);

        search_for(&mut app, "<BS>", &["README.md"]);
        feed(&mut app, "<BS><BS>", &test_fs::fixture_fs());
        assert_eq!(cursor_path(&app), start);
    }

    #[test]
    fn a_row_that_matches_keeps_the_cursor() {
        let mut app = app();
        let start = cursor_path(&app);

        search_for(&mut app, "/c", &["docs/config.md", start.to_str().unwrap()]);
        assert_eq!(cursor_path(&app), start);

        feed(&mut app, "<CR>", &test_fs::fixture_fs());
        assert_eq!(cursor_path(&app), start);
    }

    #[test]
    fn a_nearer_match_that_arrives_later_takes_the_cursor() {
        let mut app = app();
        feed(&mut app, "/z", &test_fs::fixture_fs());
        let job = app.take_search_job().unwrap();

        inject(&mut app, &job, &["README.md"], false);
        assert_eq!(cursor_path(&app), Path::new("README.md"));
        inject(&mut app, &job, &["crates/core/lib.rs"], true);

        assert_eq!(cursor_path(&app), Path::new("crates/core/lib.rs"));
    }

    #[test]
    fn escape_puts_the_cursor_the_scroll_and_the_folders_back() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        app.set_viewport(4);
        feed(&mut app, "G", &fs);
        let before = (cursor_path(&app), app.offset(), app.rows().len());

        search_for(&mut app, "/c", &["docs/config.md"]);
        assert_ne!(app.offset(), before.1);
        feed(&mut app, "<Esc>", &fs);

        assert_eq!((cursor_path(&app), app.offset(), app.rows().len()), before);
    }

    #[test]
    fn the_folder_limit_is_the_folder_the_cursor_started_in() {
        let mut app = app();

        search_for(&mut app, "j/c", &["docs/config.md"]);
        feed(&mut app, "<C-f>", &test_fs::fixture_fs());

        assert_eq!(
            app.take_search_job().unwrap().root,
            Path::new("/work/agent-filetree/crates")
        );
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
        feed(&mut app, "/z", &fs);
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
        feed(&mut app, "/z", &fs);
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
        feed(&mut app, "H/ead", &fs);
        let job = app.take_search_job().unwrap();

        inject(&mut app, &job, &[".git/HEAD", "README.md"], true);

        assert_eq!(app.search().match_count(), 1);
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
    }

    /// A root whose `out` folder git ignores, so no walk looks in it.
    fn with_an_ignored_folder() -> MemFs {
        MemFs {
            dirs: HashMap::from([
                (
                    "/w".into(),
                    vec![
                        test_fs::dir("out", 0),
                        test_fs::dir("src", 0),
                        test_fs::file("a.log", 1, 0),
                        test_fs::file("b.log", 1, 0),
                    ],
                ),
                ("/w/out".into(), vec![test_fs::file("c.log", 1, 0)]),
                ("/w/src".into(), vec![test_fs::file("d.log", 1, 0)]),
            ]),
            ..MemFs::default()
        }
    }

    fn app_on(fs: &MemFs) -> App {
        app_with_tree(Tree::new(Path::new("/w"), SortOrder::default(), fs).unwrap())
    }

    fn finish(app: &mut App, found: &[&str], fs: &MemFs) {
        let found = Found {
            generation: app.take_search_job().unwrap().generation,
            paths: found.iter().map(PathBuf::from).collect(),
            done: true,
        };
        flow_for_event(app, AppEvent::Found(found), fs);
    }

    fn row_name(app: &App) -> String {
        let node = app.tree().node(app.rows()[app.cursor()].id);
        node.name().to_string_lossy().into_owned()
    }

    #[test]
    fn a_row_the_walk_leaves_out_is_counted_and_visited() {
        let fs = with_an_ignored_folder();
        let mut app = app_on(&fs);

        feed(&mut app, "/log<CR>", &fs);
        finish(&mut app, &["/w/b.log"], &fs);

        assert_eq!(app.search().match_count(), 2);
        let mut visits = vec![row_name(&app)];
        for _ in 0..2 {
            feed(&mut app, "n", &fs);
            visits.push(row_name(&app));
        }
        assert_eq!(visits, ["a.log", "b.log", "a.log"]);
    }

    #[test]
    fn typing_the_name_of_an_ignored_file_moves_to_it() {
        let fs = with_an_ignored_folder();
        let mut app = app_on(&fs);

        feed(&mut app, "/a.l", &fs);
        finish(&mut app, &[], &fs);

        assert_eq!(row_name(&app), "a.log");
    }

    #[test]
    fn an_ignored_row_that_matches_keeps_the_cursor() {
        let fs = with_an_ignored_folder();
        let mut app = app_on(&fs);

        feed(&mut app, "G/log", &fs);
        finish(&mut app, &[], &fs);

        assert_eq!(row_name(&app), "b.log");
    }

    #[test]
    fn an_ignored_folder_is_searched_only_while_it_is_open() {
        let fs = with_an_ignored_folder();
        let mut app = app_on(&fs);
        feed(&mut app, "/c.log<CR>", &fs);
        finish(&mut app, &[], &fs);

        let mut counts = vec![app.search().match_count()];
        for keys in ["ggl", "h"] {
            feed(&mut app, keys, &fs);
            counts.push(app.search().match_count());
        }

        assert_eq!(counts, [0, 1, 0]);
    }

    #[test]
    fn a_search_of_one_folder_leaves_out_the_rows_outside_it() {
        let fs = with_an_ignored_folder();
        let mut app = app_on(&fs);

        feed(&mut app, "jl/<C-f>log", &fs);
        finish(&mut app, &["/w/src/d.log"], &fs);

        assert_eq!(app.search().match_count(), 1);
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
        let mut app = app_with_synthetic_rows();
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
    fn a_match_moves_the_tree_cursor_and_a_page_beside_the_tree_follows() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        // A pane with room for a page beside the tree.
        app.look_areas(Rect::new(0, 0, 120, 40));
        feed(&mut app, "7j<CR>", &fs);
        assert_eq!(app.active_region(), Region::Page);
        app.take_preview_request();
        feed(&mut app, "/config", &fs);
        let job = app.take_search_job().unwrap();
        inject(&mut app, &job, &["docs/config.md"], true);

        feed(&mut app, "<CR>", &fs);

        assert_eq!(cursor_path(&app), Path::new("docs/config.md"));
        assert_eq!(app.active_region(), Region::Page);
        let preview_job = app
            .take_preview_request()
            .expect("the page follows the match");
        assert_eq!(preview_job.path, Path::new(ROOT).join("docs/config.md"));
    }
}
