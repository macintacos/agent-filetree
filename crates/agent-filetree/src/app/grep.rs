//! Content search: the `g/` palette, whose query runs through `rg`, `git grep` or `grep` on
//! `<CR>`, and whose hits then take the keys until `/` returns to the query or it closes.

use std::mem;
use std::path::Path;

use agent_filetree::grep::{GrepJob, Grepped, Hit, Hits, Progress};
use agent_filetree::keymap::{Action, Pending};
use agent_filetree::search::Matcher;
use agent_filetree::tree::{CancelToken, Fs};
use agent_filetree_core::Badge;
use crossterm::event::{KeyCode, KeyEvent};

use super::launch::EDIT;
use super::palette::{Lines, List, Pressed};
use super::prompt::{self, Edit, Prompt, Query};
use super::view::View;
use super::{App, Flow};

const GREP: Action = Action {
    name: "grep",
    default_keys: &["g/"],
    description: "search contents",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&GREP];

/// The `g/` palette: its query, the search it ran and the list of its hits.
#[derive(Debug, Default)]
pub struct Grep {
    /// Has the keys while it is open.
    prompt: Prompt,
    /// Tags the current search; a [`Grepped`] with another generation is stale.
    generation: u64,
    cancel: CancelToken,
    /// The search queued for the loop to submit; taken by [`App::take_grep_job`].
    job: Option<GrepJob>,
    /// Some once a query has run; it has the keys while the prompt is closed.
    list: Option<HitList>,
}

/// The hits of one search under a heading for each file, and the view over those lines.
#[derive(Debug)]
pub struct HitList {
    progress: Progress,
    /// The query that found them.
    matcher: Matcher,
    lines: Vec<Slot>,
    /// The indices in `lines` of the hits.
    stops: Vec<usize>,
    view: View,
}

/// What a line of the list shows, by the index of a hit.
#[derive(Debug, Clone, Copy)]
enum Slot {
    /// The heading over the hits of this one's file.
    File(usize),
    Hit(usize),
}

/// A line of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitLine<'a> {
    File(&'a Path),
    Hit(&'a Hit),
}

impl Grep {
    pub fn prompt(&self) -> &Prompt {
        &self.prompt
    }

    pub fn list(&self) -> Option<&HitList> {
        self.list.as_ref()
    }

    /// The hit under the cursor, while the hits have the keys.
    pub(super) fn hit(&self) -> Option<&Hit> {
        let list = self.list.as_ref().filter(|_| !self.prompt.is_open())?;
        list.hit_at(list.cursor())
    }

    /// Whether a query has run; the prompt can still hold the keys.
    pub fn is_list_open(&self) -> bool {
        self.list.is_some()
    }

    /// The hits, once a query has run.
    pub(super) fn palette_list(&mut self) -> Option<List<'_>> {
        self.list.as_mut().map(HitList::palette_list)
    }

    /// Whether the palette is open.
    pub fn is_active(&self) -> bool {
        self.prompt.is_open() || self.is_list_open()
    }
}

impl HitList {
    fn new(matcher: Matcher) -> Self {
        Self {
            progress: Progress::Searching(Vec::new()),
            matcher,
            lines: Vec::new(),
            stops: Vec::new(),
            view: View::new(),
        }
    }

    /// Lists what `progress` holds, leaving the cursor on its hit and what shows where it is, as far
    /// as the lines allow.
    fn show(&mut self, progress: Progress) {
        let progress_before = mem::replace(&mut self.progress, progress);
        let lines_before = mem::take(&mut self.lines);
        self.lay_out();

        let line_now = |before: usize| {
            let wanted = line_of(hits_of(&progress_before), *lines_before.get(before)?);
            self.lines().position(|line| line == wanted)
        };
        let (cursor, offset) = (self.cursor(), self.offset());
        let is_cursor_shown = (offset..offset + self.view.height().get()).contains(&cursor);
        let held = if is_cursor_shown { cursor } else { offset };

        let len = self.lines.len();
        if let (Some(cursor), Some(row)) = (line_now(cursor), line_now(held)) {
            self.view.keep(cursor, len);
            self.view.hold(row, held - offset, len);
        } else {
            self.palette_list().settle();
        }
    }

    /// Lines the hits up, each file's under its heading.
    fn lay_out(&mut self) {
        self.lines.clear();
        self.stops.clear();
        let mut file: Option<&Path> = None;
        for (index, hit) in hits_of(&self.progress).iter().enumerate() {
            if file != Some(&hit.path) {
                file = Some(&hit.path);
                self.lines.push(Slot::File(index));
            }
            self.stops.push(self.lines.len());
            self.lines.push(Slot::Hit(index));
        }
    }

    pub fn progress(&self) -> &Progress {
        &self.progress
    }

    pub fn hits(&self) -> &[Hit] {
        hits_of(&self.progress)
    }

    pub fn matcher(&self) -> &Matcher {
        &self.matcher
    }

    pub fn lines(&self) -> impl Iterator<Item = HitLine<'_>> {
        let hits = self.hits();
        self.lines.iter().map(|&slot| line_of(hits, slot))
    }

    /// The hit on the line at `index`, unless that is a file's heading.
    pub fn hit_at(&self, index: usize) -> Option<&Hit> {
        match self.lines.get(index)? {
            Slot::Hit(hit) => self.hits().get(*hit),
            Slot::File(_) => None,
        }
    }

    /// How many files the hits are in.
    pub fn file_count(&self) -> usize {
        self.lines.len() - self.stops.len()
    }

    /// The lines, as the shared keys move over them.
    fn palette_list(&mut self) -> List<'_> {
        List::new(&mut self.view, Lines::At(&self.stops, self.lines.len()))
    }

    pub fn cursor(&self) -> usize {
        self.view.cursor()
    }

    pub fn offset(&self) -> usize {
        self.view.offset()
    }
}

fn hits_of(progress: &Progress) -> &[Hit] {
    match progress {
        Progress::Searching(hits) | Progress::Done(Ok(Hits { hits, .. })) => hits,
        Progress::Done(Err(_)) => &[],
    }
}

/// What the line `slot` over `hits` shows.
fn line_of(hits: &[Hit], slot: Slot) -> HitLine<'_> {
    match slot {
        Slot::File(index) => HitLine::File(&hits[index].path),
        Slot::Hit(index) => HitLine::Hit(&hits[index]),
    }
}

/// Performs `action` when it is this module's: drops any search and opens an empty prompt.
pub(super) fn perform(app: &mut App, action: &Action) -> Option<Flow> {
    if action != &GREP {
        return None;
    }
    app.clear_grep();
    app.grep.prompt.open();

    Some(Flow::Redraw)
}

/// Takes `key` while the palette is open.
pub(super) fn type_key(app: &mut App, key: &KeyEvent, fs: &impl Fs) -> Flow {
    if app.grep.prompt.is_open() {
        type_in_query(app, key)
    } else {
        type_over_hits(app, key, fs)
    }
}

/// Edits the query as `/` does. `<CR>` runs a valid one and hands the keys to its hits; deleting
/// all of a query drops its hits, clearing a typed one drops its options too, and clearing an empty
/// one closes the palette.
fn type_in_query(app: &mut App, key: &KeyEvent) -> Flow {
    let edit = prompt::edit(&mut app.grep.prompt, key, &app.sections.keymap);
    apply(app, &edit)
}

/// Turns the option of the open query that `action` names on or off.
pub(super) fn toggle(app: &mut App, action: &Action) -> Flow {
    let edit = prompt::toggle(&mut app.grep.prompt, action);
    apply(app, &edit)
}

fn apply(app: &mut App, edit: &Edit) -> Flow {
    match edit {
        Edit::Changed if app.grep.prompt.text().is_empty() => app.drop_hits(),
        Edit::Changed => {}
        Edit::FolderToggled => {
            let folder = app.folder_to_search();
            app.grep.prompt.toggle_folder(folder);
        }
        Edit::Cleared if app.grep.prompt.text().is_empty() => app.clear_grep(),
        Edit::Cleared => {
            app.clear_grep();
            app.grep.prompt.open();
        }
        Edit::Submitted => match app.grep.prompt.query() {
            Query::Empty => app.clear_grep(),
            Query::Invalid => {}
            Query::Valid(matcher) => {
                let matcher = matcher.clone();
                app.run_grep(matcher);
            }
        },
        Edit::Ignored => return Flow::Continue,
    }

    Flow::Redraw
}

/// Opens the hit under the cursor on `<CR>`, edits its file, moves the cursor, returns to the query,
/// starts over on `grep`'s keys or closes the palette; every other action does nothing.
fn type_over_hits(app: &mut App, key: &KeyEvent, fs: &impl Fs) -> Flow {
    if key.code == KeyCode::Enter {
        app.pending = Pending::default();
        let index = app.grep.list.as_ref().map_or(0, HitList::cursor);
        return app.open_hit_at(index, fs);
    }

    let Some(list) = &mut app.grep.list else {
        return Flow::Continue;
    };
    match list
        .palette_list()
        .press(&app.sections.keymap, &mut app.pending, key)
    {
        Pressed::Moved => {}
        Pressed::Filter => app.grep.prompt.open(),
        Pressed::Close => app.clear_grep(),
        Pressed::Fired(fired) if fired.action == &EDIT => app.edit(),
        Pressed::Fired(fired) => return perform(app, fired.action).unwrap_or(Flow::Continue),
        Pressed::Ignored => return Flow::Continue,
    }

    Flow::Redraw
}

/// Shows what the current search has found so far in the open list; a stale search's message is
/// dropped.
pub(super) fn grepped(app: &mut App, mut grepped: Grepped) -> Flow {
    if grepped.generation != app.grep.generation {
        return Flow::Continue;
    }

    if let Progress::Searching(hits) | Progress::Done(Ok(Hits { hits, .. })) = &mut grepped.progress
    {
        app.sort_hits(hits);
    }
    if let Some(list) = &mut app.grep.list {
        list.show(grepped.progress);
    }

    Flow::Redraw
}

impl App {
    pub fn grep(&self) -> &Grep {
        &self.grep
    }

    /// Records how many rows the list shows, scrolling so its cursor stays on screen.
    pub fn set_grep_viewport(&mut self, rows: usize) {
        if let Some(list) = &mut self.grep.list {
            list.palette_list().set_height(rows);
        }
    }

    /// The search `<CR>` asked for, if it has not been taken yet.
    pub fn take_grep_job(&mut self) -> Option<GrepJob> {
        self.grep.job.take()
    }

    /// Closes the palette and drops the query, the hits and any search.
    pub(super) fn clear_grep(&mut self) {
        self.grep.cancel.cancel();
        self.grep = Grep {
            generation: self.grep.generation + 1,
            ..Grep::default()
        };
    }

    /// Drops the hits and any search, leaving the prompt as it is.
    fn drop_hits(&mut self) {
        let prompt = mem::take(&mut self.grep.prompt);
        self.clear_grep();
        self.grep.prompt = prompt;
    }

    /// Closes the prompt, queues a search of its folder or the tree root, and opens the list.
    fn run_grep(&mut self, matcher: Matcher) {
        self.leave_feed();
        let grep = &mut self.grep;
        grep.prompt.close();
        grep.cancel.cancel();
        grep.generation += 1;
        grep.cancel = CancelToken::new();
        grep.job = Some(GrepJob {
            generation: grep.generation,
            root: grep
                .prompt
                .folder()
                .map_or_else(|| self.tree.root().to_path_buf(), Path::to_path_buf),
            query: grep.prompt.text().to_owned(),
            syntax: grep.prompt.syntax(),
            cancel: grep.cancel.clone(),
        });
        grep.list = Some(HitList::new(matcher));
    }

    /// Orders `hits` by file, those the agent changed first and each part as the tree orders its
    /// rows, then by line.
    fn sort_hits(&self, hits: &mut [Hit]) {
        let badges = self.shown_badges().unwrap_or_default();
        let is_unchanged = |path: &Path| {
            let file = badges.get(path);
            file.is_none_or(|file| file.badge == Badge::Read)
        };
        hits.sort_by(|a, b| {
            is_unchanged(&a.path)
                .cmp(&is_unchanged(&b.path))
                .then_with(|| self.tree.row_order(&a.path, &b.path))
                .then_with(|| a.line.cmp(&b.line))
        });
    }

    /// Reveals the hit on the list's line at `index` in the tree, opens its page there and closes
    /// the palette. For a hit the tree cannot reveal, the palette, the cursor and what shows stay,
    /// but the folders above the file may open. The footer explains one the tree hides.
    pub(super) fn open_hit_at(&mut self, index: usize, fs: &impl Fs) -> Flow {
        let list = self.grep.list.as_ref();
        let Some(hit) = list.and_then(|list| list.hit_at(index)) else {
            return Flow::Continue;
        };
        let (path, line) = (hit.path.clone(), hit.line);

        match self.open_at(&path, line, fs) {
            Ok(true) => self.clear_grep(),
            Ok(false) if self.tree.hides(&path) => {
                self.note_hidden(&path);
            }
            Ok(false) => {
                tracing::warn!(path = %path.display(), "a hit is not in the tree");
            }
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "listing a folder failed");
            }
        }

        Flow::Redraw
    }
}

#[cfg(test)]
pub(in crate::app) mod tests {
    use std::io;
    use std::num::NonZeroUsize;
    use std::path::PathBuf;
    use std::sync::Arc;

    use agent_filetree::grep::Tool;
    use agent_filetree::preview::{Content, PreviewDone, PreviewKind};
    use agent_filetree::search::Syntax;
    use agent_filetree::tree::{DirEntry, SortOrder, Tree};
    use ratatui::text::Line;

    use super::*;
    use crate::app::preview::tests::launched_edit;
    use crate::app::shimmer::tests::{ended_edit_of, hear, read_of, touch};
    use crate::app::tests::{FailingFs, app, app_with_tree, feed, relative_cursor_path, summary};
    use crate::app::view::Direction;
    use crate::app::{AppEvent, Notice, flow_for_event};
    use crate::test_fs::{self, NOW_MS, ROOT};

    pub(in crate::app) fn hit(relative: &str, line: usize) -> Hit {
        Hit {
            path: Path::new(ROOT).join(relative),
            line: NonZeroUsize::new(line).unwrap(),
            snippet: "text".to_owned(),
        }
    }

    /// Delivers `job`'s last message.
    fn inject(app: &mut App, job: &GrepJob, hits: Vec<Hit>) -> Flow {
        let hits = Hits {
            tool: Tool::Rg,
            hits,
            more: false,
        };
        inject_progress(app, job, Progress::Done(Ok(hits)))
    }

    fn inject_progress(app: &mut App, job: &GrepJob, progress: Progress) -> Flow {
        let grepped = Grepped {
            generation: job.generation,
            progress,
        };
        flow_for_event(app, AppEvent::Grepped(grepped), &UnreadableFs)
    }

    /// Fails every read, which hits must not need: they arrive on the UI loop.
    struct UnreadableFs;

    impl Fs for UnreadableFs {
        fn read_dir(&self, _dir: &Path) -> io::Result<Vec<DirEntry>> {
            Err(io::ErrorKind::PermissionDenied.into())
        }

        fn canonicalize(&self, _path: &Path) -> io::Result<PathBuf> {
            Err(io::ErrorKind::PermissionDenied.into())
        }

        fn read_to_string(&self, _path: &Path) -> io::Result<String> {
            Err(io::ErrorKind::PermissionDenied.into())
        }
    }

    /// An app whose palette lists `hits` after `g/config<CR>`.
    pub(in crate::app) fn app_with_hits(fs: &test_fs::MemFs, hits: Vec<Hit>) -> App {
        let mut app = app();
        feed(&mut app, "g/config<CR>", fs);
        let job = app.take_grep_job().unwrap();
        inject(&mut app, &job, hits);
        app
    }

    /// The hit under the list's cursor.
    fn picked(app: &App) -> &Hit {
        let list = app.grep().list().unwrap();
        list.hit_at(list.cursor()).unwrap()
    }

    /// An app whose palette lists `docs/config.md:50`, then `README.md:1`.
    fn app_with_config_hit(fs: &test_fs::MemFs) -> App {
        app_with_hits(fs, vec![hit("docs/config.md", 50), hit("README.md", 1)])
    }

    #[test]
    fn g_slash_opens_the_prompt_and_typing_queues_nothing() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        feed(&mut app, "g/fn main", &fs);

        assert!(app.grep().prompt().is_open());
        assert_eq!(app.grep().prompt().text(), "fn main");
        assert!(app.take_grep_job().is_none());
        assert!(!app.grep().is_list_open());
    }

    #[test]
    fn enter_queues_a_search_of_the_folder_or_root() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        feed(&mut app, "g/a.b<CR>", &fs);
        let job = app.take_grep_job().unwrap();
        assert_eq!(
            (job.root.as_path(), job.query.as_str(), job.syntax),
            (Path::new(ROOT), "a.b", Syntax::Literal)
        );
        assert!(app.grep().is_list_open());
        assert!(!app.grep().prompt().is_open());

        let mut app = self::app();
        feed(&mut app, "jg/<C-f><C-r>a.b<CR>", &fs);
        let job = app.take_grep_job().unwrap();
        assert_eq!(
            (job.root.as_path(), job.syntax),
            (Path::new(ROOT).join("crates").as_path(), Syntax::Regex)
        );
    }

    #[test]
    fn enter_keeps_an_invalid_regex_open() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        feed(&mut app, "g/<C-r>(<CR>", &fs);

        assert!(app.grep().prompt().is_open());
        assert!(app.take_grep_job().is_none());
        assert!(!app.grep().is_list_open());
    }

    #[test]
    fn a_new_search_stops_the_first_and_drops_its_late_result() {
        let fs = test_fs::fixture_fs();
        for keys in ["g/b<CR>", "/b<CR>"] {
            let mut app = app();
            feed(&mut app, "g/a<CR>", &fs);
            let first_job = app.take_grep_job().unwrap();

            feed(&mut app, keys, &fs);

            assert!(first_job.cancel.is_cancelled(), "{keys}");
            let flow = inject(&mut app, &first_job, vec![hit("README.md", 1)]);
            assert_eq!(flow, Flow::Continue, "{keys}");
            assert_eq!(
                app.grep().list().unwrap().progress(),
                &Progress::Searching(Vec::new()),
                "{keys}"
            );
        }
    }

    #[test]
    fn a_later_batch_keeps_the_cursor() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "g/a<CR>", &fs);
        let job = app.take_grep_job().unwrap();
        let hits = |count| (1..=count).map(|n| hit("README.md", n)).collect();
        let cursor_and_len = |app: &App| {
            let hits = app.grep().list().unwrap().hits();
            (picked(app).line.get(), hits.len())
        };
        inject_progress(&mut app, &job, Progress::Searching(hits(3)));
        feed(&mut app, "jj", &fs);

        inject_progress(&mut app, &job, Progress::Searching(hits(5)));

        assert_eq!(cursor_and_len(&app), (3, 5));

        inject(&mut app, &job, hits(1));

        assert_eq!(cursor_and_len(&app), (1, 1));
    }

    #[test]
    fn the_files_the_agent_changed_come_first_and_the_rest_follow_the_tree() {
        let fs = test_fs::fixture_fs();
        let mut found = [
            "modified.rs",
            "crates/Cargo.toml",
            "README.md",
            "crates/core/lib.rs",
            "docs/config.md",
        ];

        for arrival in ["as found", "the other way round"] {
            let tree = Tree::new(Path::new(ROOT), SortOrder::Name, &fs).unwrap();
            let mut app = app_with_tree(tree);
            touch(&mut app, ended_edit_of("README.md", NOW_MS));
            hear(&mut app, ended_edit_of("docs/config.md", NOW_MS));
            hear(&mut app, read_of("modified.rs", NOW_MS));
            feed(&mut app, "g/a<CR>", &fs);
            let job = app.take_grep_job().unwrap();

            let hits = found.iter().flat_map(|file| [hit(file, 1), hit(file, 2)]);
            inject(&mut app, &job, hits.collect());

            let lines = app.grep().list().unwrap().lines();
            let files: Vec<_> = lines
                .filter_map(|line| match line {
                    HitLine::File(path) => path.strip_prefix(ROOT).unwrap().to_str(),
                    HitLine::Hit(_) => None,
                })
                .collect();
            assert_eq!(
                files,
                [
                    "docs/config.md",
                    "README.md",
                    "crates/core/lib.rs",
                    "crates/Cargo.toml",
                    "modified.rs",
                ],
                "{arrival}"
            );
            found.reverse();
        }
    }

    #[test]
    fn a_file_that_arrives_above_what_shows_moves_nothing_on_screen() {
        let fs = test_fs::fixture_fs();
        let ten_in = |file: &str| -> Vec<Hit> { (1..=10).map(|n| hit(file, n)).collect() };

        for wheel_rows in [0, 5] {
            let mut app = app();
            feed(&mut app, "g/a<CR>", &fs);
            let job = app.take_grep_job().unwrap();
            inject_progress(&mut app, &job, Progress::Searching(ten_in("modified.rs")));
            app.set_grep_viewport(6);
            feed(&mut app, "3j", &fs);
            app.wheel_list(Direction::Down, wheel_rows);
            let shown = |app: &App| -> Vec<Hit> {
                let list = app.grep().list().unwrap();
                (list.offset()..list.offset() + 6)
                    .filter_map(|line| list.hit_at(line).cloned())
                    .collect()
            };
            let before = (shown(&app), picked(&app).clone());

            let both = [ten_in("AGENTS.md"), ten_in("modified.rs")].concat();
            inject_progress(&mut app, &job, Progress::Searching(both));

            assert_eq!((shown(&app), picked(&app).clone()), before, "{wheel_rows}");
        }
    }

    #[test]
    fn move_keys_move_the_list() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with_hits(&fs, (1..=10).map(|n| hit("README.md", n)).collect());
        app.set_grep_viewport(4);

        for (keys, line) in [
            ("j", 2),
            ("3j", 5),
            ("G", 10),
            ("<Up>", 9),
            ("<C-p>", 8),
            ("<Down>", 9),
            ("<C-n>", 10),
        ] {
            feed(&mut app, keys, &fs);
            assert_eq!(picked(&app).line.get(), line, "{keys}");
        }

        assert_eq!(app.cursor(), 0);
    }

    #[test]
    fn each_files_hits_follow_its_heading() {
        let fs = test_fs::fixture_fs();
        let hits = vec![hit("a.md", 1), hit("a.md", 7), hit("b.md", 2)];
        let app = app_with_hits(&fs, hits.clone());

        let list = app.grep().list().unwrap();

        let path = |name: &str| Path::new(ROOT).join(name);
        assert_eq!(
            list.lines().collect::<Vec<_>>(),
            [
                HitLine::File(&path("a.md")),
                HitLine::Hit(&hits[0]),
                HitLine::Hit(&hits[1]),
                HitLine::File(&path("b.md")),
                HitLine::Hit(&hits[2]),
            ]
        );
        assert_eq!(list.file_count(), 2);
        assert_eq!(picked(&app), &hits[0]);
    }

    #[test]
    fn a_typed_q_or_question_mark_goes_into_the_query() {
        let mut app = app();

        feed(&mut app, "g/q?", &test_fs::fixture_fs());

        assert!(app.grep().prompt().is_open());
        assert_eq!(app.grep().prompt().text(), "q?");
    }

    #[test]
    fn escape_clears_the_query_then_closes() {
        let fs = test_fs::fixture_fs();
        for key in ["<Esc>", "<C-c>"] {
            let mut app = app();
            feed(&mut app, "g/<C-r>a<CR>", &fs);
            let job = app.take_grep_job().unwrap();
            feed(&mut app, "/", &fs);

            feed(&mut app, key, &fs);

            let prompt = app.grep().prompt();
            assert!(prompt.is_open(), "{key}");
            assert_eq!(
                (prompt.text(), prompt.syntax()),
                ("", Syntax::Literal),
                "{key}"
            );
            assert!(!app.grep().is_list_open(), "{key}");
            assert!(job.cancel.is_cancelled(), "{key}");

            feed(&mut app, key, &fs);

            assert!(!app.grep().is_active(), "{key}");
        }

        let mut app = app();
        feed(&mut app, "g/<BS>", &fs);
        assert!(!app.grep().is_active());
    }

    #[test]
    fn slash_returns_to_the_query_and_keeps_the_hits() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with_config_hit(&fs);

        feed(&mut app, "/j", &fs);

        assert!(app.grep().prompt().is_open());
        assert_eq!(app.grep().prompt().text(), "configj");
        assert_eq!(app.grep().list().unwrap().hits().len(), 2);

        feed(&mut app, "<CR>", &fs);

        assert_eq!(app.take_grep_job().unwrap().query, "configj");
    }

    #[test]
    fn deleting_the_whole_query_drops_its_hits_and_keeps_its_options() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "g/<C-r>ab<CR>", &fs);
        let job = app.take_grep_job().unwrap();
        inject(&mut app, &job, vec![hit("README.md", 1)]);

        feed(&mut app, "/<BS>", &fs);
        assert!(app.grep().is_list_open());
        feed(&mut app, "<BS>", &fs);

        assert!(!app.grep().is_list_open());
        let prompt = app.grep().prompt();
        assert_eq!((prompt.is_open(), prompt.syntax()), (true, Syntax::Regex));
    }

    #[test]
    fn g_slash_over_the_hits_starts_over() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with_config_hit(&fs);

        feed(&mut app, "g/", &fs);

        assert!(app.grep().prompt().is_open());
        assert_eq!(app.grep().prompt().text(), "");
        assert!(!app.grep().is_list_open());
    }

    #[test]
    fn enter_on_a_hit_closes_the_palette_and_shows_the_file() {
        let fs = test_fs::fixture_fs();
        let hits = vec![hit("crates/Cargo.toml", 1), hit("docs/config.md", 50)];
        let mut app = app_with_hits(&fs, hits);

        feed(&mut app, "j<CR>", &fs);

        assert_eq!(relative_cursor_path(&app), Path::new("docs/config.md"));
        let request = app.take_preview_request().expect("the page loads the hit");
        assert_eq!(request.path, Path::new(ROOT).join("docs/config.md"));
        let content = Arc::new(Content::Text {
            lines: (1..=100).map(|n| Line::from(n.to_string())).collect(),
            truncated: None,
        });
        let done = PreviewDone {
            path: request.path,
            kind: PreviewKind::File,
            content,
        };
        flow_for_event(&mut app, AppEvent::Previewed(done), &fs);
        app.lay_out_page(34, 10);
        assert!(app.is_page_covering());
        assert_eq!(app.page_cursor_rows().start, 49);
        assert!(!app.grep().is_active());
    }

    #[test]
    fn a_hit_the_tree_cannot_reveal_keeps_the_palette_open() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with_hits(&fs, vec![hit("vanished.rs", 1)]);

        let flow = feed(&mut app, "<CR>", &fs);

        assert_eq!(flow, Flow::Redraw);
        assert!(app.grep().is_list_open());
        assert!(!app.is_page_shown());
    }

    #[test]
    fn a_hit_the_tree_cannot_reveal_shows_what_the_folders_above_it_hold() {
        let fs = test_fs::fixture_fs();
        let failing = FailingFs {
            fs: &fs,
            failing: &Path::new(ROOT).join("crates/core"),
            error: io::ErrorKind::PermissionDenied,
        };
        // A file gone from a closed folder, then a folder that cannot be listed.
        for (path, sibling) in [
            ("docs/gone.md", "docs/config.md"),
            ("crates/core/lib.rs", "crates/Cargo.toml"),
        ] {
            let mut app = app();
            feed(&mut app, "zMGg/config<CR>", &fs);
            let cursor = relative_cursor_path(&app);
            let job = app.take_grep_job().unwrap();
            inject(&mut app, &job, vec![hit(path, 1)]);

            let flow = feed(&mut app, "<CR>", &failing);

            assert_eq!(flow, Flow::Redraw, "{path}");
            let sibling = Path::new(ROOT).join(sibling);
            assert!(
                app.rows()
                    .iter()
                    .any(|row| app.tree().path(row.id) == sibling),
                "{path}"
            );
            assert_eq!(relative_cursor_path(&app), cursor, "{path}");
            assert!(!app.is_page_shown(), "{path}");
        }
    }

    #[test]
    fn a_hit_in_a_hidden_file_keeps_the_palette_open_and_says_why() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "Hg/config<CR>", &fs);
        let job = app.take_grep_job().unwrap();
        inject(&mut app, &job, vec![hit(".git/config", 1)]);

        let flow = feed(&mut app, "<CR>", &fs);

        assert_eq!(flow, Flow::Redraw);
        assert_eq!(app.notice(), Some(Notice::HiddenName));
        assert!(app.grep().is_list_open());
        assert!(!app.is_page_shown());
    }

    #[test]
    fn quit_help_and_escape_close_the_hits() {
        let fs = test_fs::fixture_fs();
        for keys in ["q", "?", "<C-c>", "<C-x>d", "<Esc>"] {
            let mut app = app();
            feed(&mut app, "g/a<CR>", &fs);
            let job = app.take_grep_job().unwrap();

            let flow = feed(&mut app, keys, &fs);

            assert_eq!(flow, Flow::Redraw, "{keys}");
            assert!(!app.grep().is_active(), "{keys}");
            assert!(job.cancel.is_cancelled(), "{keys}");
            assert!(!app.quit_by_user(), "{keys}");
        }
    }

    #[test]
    fn other_keys_do_nothing_over_the_hits() {
        let fs = test_fs::fixture_fs();
        for keys in ["l", "h", "P", "y", "v", "<Tab>", "zi"] {
            let mut app = app_with_config_hit(&fs);
            feed(&mut app, "j", &fs);
            let before = summary(&app, &Flow::Continue);

            let flow = feed(&mut app, keys, &fs);

            assert_eq!(summary(&app, &flow), before, "{keys}");
            assert_eq!(picked(&app).path, Path::new(ROOT).join("README.md"));
        }
    }

    #[test]
    fn e_edits_the_file_at_the_hit_and_keeps_the_hits() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with_config_hit(&fs);

        feed(&mut app, "e", &fs);

        let line = NonZeroUsize::new(50);
        let config = Path::new(ROOT).join("docs/config.md");
        assert_eq!(launched_edit(&mut app), (config, line));
        assert!(app.grep().is_list_open());
    }

    #[test]
    fn enter_on_an_empty_query_closes_the_palette_without_a_search() {
        let fs = test_fs::fixture_fs();
        for (mut app, keys) in [
            (app(), "g/<CR>"),
            (app_with_config_hit(&fs), "/<BS><BS><BS><BS><BS><BS><CR>"),
        ] {
            feed(&mut app, keys, &fs);

            assert!(!app.grep().is_active(), "{keys}");
            assert!(app.take_grep_job().is_none(), "{keys}");
        }
    }

    #[test]
    fn enter_on_a_hit_drops_a_typed_count() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with_config_hit(&fs);

        feed(&mut app, "3<CR><Esc>", &fs);
        let opened_row = app.cursor();
        feed(&mut app, "k", &fs);

        assert_eq!(app.cursor(), opened_row - 1);
    }

    #[test]
    fn edit_after_opening_a_hit_opens_its_file_at_its_line() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with_config_hit(&fs);

        feed(&mut app, "<CR>e", &fs);

        assert_eq!(
            launched_edit(&mut app),
            (
                Path::new(ROOT).join("docs/config.md"),
                NonZeroUsize::new(50)
            )
        );
    }

    #[test]
    fn esc_closes_the_list_before_it_clears_the_marks() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "jvg/a<CR>", &fs);

        feed(&mut app, "<Esc>", &fs);

        assert!(!app.grep().is_list_open());
        assert_eq!(app.marks().len(), 1);

        feed(&mut app, "<Esc>", &fs);

        assert!(app.marks().is_empty());
    }

    #[test]
    fn yank_after_opening_a_hit_copies_the_hits_file() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with_config_hit(&fs);

        feed(&mut app, "<CR>y", &fs);

        assert_eq!(app.take_clipboard().unwrap(), b"docs/config.md");
        assert_eq!(app.notice(), Some(Notice::Copied(1)));
    }
}
