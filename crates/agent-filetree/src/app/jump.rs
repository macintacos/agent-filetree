//! The `zi` palette, the jump picker: recent folders, which typing filters and whose pick
//! re-roots the tree.

use std::path::PathBuf;

use agent_filetree::keymap::Action;
use agent_filetree::recent::{Ranking, RecentFolder, RecentJob};
use agent_filetree::tree::Fs;
use crossterm::event::KeyEvent;

use super::palette::List;
use super::prompt::{self, Edit, Prompt, Query};
use super::view::View;
use super::{App, Flow};

const JUMP: Action = Action {
    name: "jump",
    default_keys: &["zi"],
    group: "Tree",
    description: "jump to a recent folder",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&JUMP];

/// The open `zi` palette: its folders (`None` while ranking), its filter line, which always has
/// focus, and the view over the folders that match it.
#[derive(Debug)]
pub struct Jump {
    folders: Option<Vec<RecentFolder>>,
    filter: Prompt,
    view: View,
}

impl Jump {
    fn new() -> Self {
        Self {
            folders: None,
            filter: empty_filter(),
            view: View::new(),
        }
    }

    /// Every folder, before the filter, or `None` while they are being ranked.
    pub fn folders(&self) -> Option<&[RecentFolder]> {
        self.folders.as_deref()
    }

    pub fn filter(&self) -> &Prompt {
        &self.filter
    }

    /// The cursor's index into the matching folders.
    pub fn cursor(&self) -> usize {
        self.view.cursor()
    }

    pub fn offset(&self) -> usize {
        self.view.offset()
    }

    /// The folders whose label the filter finds, in the order the cursor indexes them; none
    /// while they are being ranked.
    pub fn matching(&self) -> impl Iterator<Item = &RecentFolder> {
        self.folders
            .iter()
            .flatten()
            .filter(|folder| match self.filter.query() {
                Query::Empty => true,
                Query::Invalid => false,
                Query::Valid(matcher) => matcher.is_match(&folder.label),
            })
    }

    /// The matching folders, as the shared keys move over them.
    fn list(&mut self) -> List<'_> {
        List {
            len: self.matching().count(),
            view: &mut self.view,
        }
    }
}

/// A focused filter with no text.
fn empty_filter() -> Prompt {
    let mut filter = Prompt::default();
    filter.open();
    filter
}

impl App {
    /// The open `zi` palette.
    pub fn jump(&self) -> Option<&Jump> {
        self.jump.as_ref()
    }

    /// Records how many folders the palette shows, scrolling so its cursor stays on screen.
    pub fn set_jump_viewport(&mut self, rows: usize) {
        if let Some(jump) = &mut self.jump {
            let list = jump.list();
            list.view.set_height(rows, list.len);
        }
    }

    /// The recent-folder work asked for since the last call.
    pub fn take_recent_jobs(&mut self) -> Vec<RecentJob> {
        std::mem::take(&mut self.recent_jobs)
    }
}

/// Opens the palette and asks for its folders when `action` is the jump action.
pub(super) fn perform(app: &mut App, action: &Action) -> Option<Flow> {
    if action != &JUMP {
        return None;
    }

    app.jump = Some(Jump::new());
    app.recent_jobs.push(RecentJob::Rank {
        root: app.root().to_path_buf(),
    });

    Some(Flow::Redraw)
}

/// Takes `key` while the palette is open: edits the filter, picks the folder under the cursor,
/// or moves the cursor on a key the filter has no use for. Clearing an empty filter closes the
/// palette.
pub(super) fn type_key(app: &mut App, key: &KeyEvent, fs: &impl Fs) -> Flow {
    let Some(jump) = &mut app.jump else {
        return Flow::Continue;
    };

    match prompt::type_text(&mut jump.filter, key) {
        Edit::Changed => {}
        Edit::Cleared if jump.filter.text().is_empty() => {
            app.jump = None;
            return Flow::Redraw;
        }
        Edit::Cleared => jump.filter = empty_filter(),
        Edit::Submitted => {
            let Some(folder) = jump.matching().nth(jump.cursor()) else {
                return Flow::Continue;
            };
            let dir = folder.path.clone();
            app.jump = None;
            pick(app, dir, fs);
            return Flow::Redraw;
        }
        Edit::FolderToggled | Edit::Ignored => {
            let moved = jump.list().step(&app.sections.keymap, key);
            return if moved { Flow::Redraw } else { Flow::Continue };
        }
    }
    let list = jump.list();
    list.view.move_to(0, list.len);

    Flow::Redraw
}

/// Re-roots at `dir`; on success drops the old root's searches, returns the keys to the tree
/// and records `dir` in the history.
fn pick(app: &mut App, dir: PathBuf, fs: &impl Fs) {
    if !app.re_root(&dir, None, fs) {
        return;
    }

    app.clear_root_views();
    app.recent_jobs.push(RecentJob::Record(dir));
}

/// Fills the palette still ranking for the shown root; any other ranking is stale and dropped.
pub(super) fn ranked(app: &mut App, ranking: Ranking) -> Flow {
    let root_matches = ranking.root == app.root();
    let Some(jump) = &mut app.jump else {
        return Flow::Continue;
    };
    if !root_matches || jump.folders.is_some() {
        return Flow::Continue;
    }

    jump.folders = Some(ranking.folders);

    Flow::Redraw
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::app::tests::{app, app_with_config, feed};
    use crate::app::{AppEvent, Region, flow_for_event};
    use crate::test_fs::{self, ROOT};

    fn folder(path: &str) -> RecentFolder {
        RecentFolder {
            path: PathBuf::from(path),
            label: path.to_owned(),
        }
    }

    fn rank_for(app: &mut App, root: &Path, paths: &[&str]) {
        let ranking = Ranking {
            root: root.to_path_buf(),
            folders: paths.iter().copied().map(folder).collect(),
        };
        flow_for_event(app, AppEvent::Ranked(ranking), &test_fs::fixture_fs());
    }

    fn rank(app: &mut App, paths: &[&str]) {
        let root = app.root().to_path_buf();
        rank_for(app, &root, paths);
    }

    const CRATES: &str = "/work/agent-filetree/crates";
    const OTHER: &str = "/work/other";
    /// A folder that vanished after ranking: the fixture cannot resolve it.
    const GONE: &str = "/work/agent-filetree/link-broken";

    #[test]
    fn zi_opens_the_picker_and_asks_to_rank_the_shown_root() {
        let mut app = app();

        let flow = feed(&mut app, "zi", &test_fs::fixture_fs());

        assert_eq!(flow, Flow::Redraw);
        assert!(app.jump().unwrap().folders().is_none());
        assert_eq!(
            app.take_recent_jobs(),
            [RecentJob::Rank {
                root: PathBuf::from(ROOT)
            }]
        );
    }

    #[test]
    fn a_ranking_fills_the_open_picker() {
        let mut app = app();
        feed(&mut app, "zi", &test_fs::fixture_fs());

        rank(&mut app, &[CRATES, OTHER]);

        assert_eq!(
            app.jump().unwrap().folders().unwrap(),
            [folder(CRATES), folder(OTHER)]
        );
    }

    #[test]
    fn a_ranking_after_the_picker_closed_is_dropped() {
        let mut app = app();
        feed(&mut app, "zi<Esc>", &test_fs::fixture_fs());

        rank(&mut app, &[CRATES]);

        assert!(app.jump().is_none());
    }

    #[test]
    fn a_ranking_for_another_root_is_dropped() {
        let mut app = app();
        feed(&mut app, "zi", &test_fs::fixture_fs());

        rank_for(&mut app, Path::new(CRATES), &[OTHER]);

        assert!(app.jump().unwrap().folders().is_none());
    }

    #[test]
    fn a_second_ranking_keeps_the_filled_picker_and_its_selection() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "zi", &fs);
        rank(&mut app, &[CRATES, OTHER]);
        feed(&mut app, "<Down>", &fs);

        rank(&mut app, &[OTHER]);

        let jump = app.jump().unwrap();
        assert_eq!(jump.folders().unwrap(), [folder(CRATES), folder(OTHER)]);
        assert_eq!(jump.cursor(), 1);
    }

    /// The paths of the folders the open palette's filter finds, in order.
    fn matched(app: &App) -> Vec<&Path> {
        let jump = app.jump().unwrap();
        jump.matching()
            .map(|folder| folder.path.as_path())
            .collect()
    }

    #[test]
    fn typing_filters_the_folders() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "zi", &fs);
        rank(&mut app, &[CRATES, OTHER, ROOT]);
        feed(&mut app, "<Down><Down>", &fs);

        let flow = feed(&mut app, "agent", &fs);

        assert_eq!(flow, Flow::Redraw);
        assert_eq!(matched(&app), [Path::new(CRATES), Path::new(ROOT)]);
        assert_eq!(app.jump().unwrap().cursor(), 0);

        feed(&mut app, "<Esc>other", &fs);

        assert_eq!(matched(&app), [Path::new(OTHER)]);

        feed(&mut app, "<Esc>Other", &fs);

        assert_eq!(matched(&app), [] as [&Path; 0]);
    }

    #[test]
    fn enter_jumps_to_the_filtered_folder() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "zi", &fs);
        rank(&mut app, &[OTHER, CRATES]);

        feed(&mut app, "crates<CR>", &fs);

        assert!(app.jump().is_none());
        assert_eq!(app.root(), Path::new(CRATES));
    }

    #[test]
    fn a_ranking_that_lands_after_typing_is_filtered() {
        let mut app = app();
        feed(&mut app, "ziother", &test_fs::fixture_fs());
        assert_eq!(matched(&app), [] as [&Path; 0]);

        rank(&mut app, &[CRATES, OTHER]);

        assert_eq!(matched(&app), [Path::new(OTHER)]);
    }

    #[test]
    fn letters_are_text_and_fixed_keys_move() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with_config("[keymap]\ndown = [\"j\", \"<C-t>\"]\n");
        feed(&mut app, "zi", &fs);
        rank(&mut app, &[CRATES, OTHER, ROOT]);

        for (down, up) in [("<Down>", "<Up>"), ("<C-n>", "<C-p>"), ("<C-t>", "<Up>")] {
            feed(&mut app, &down.repeat(3), &fs);
            assert_eq!(app.jump().unwrap().cursor(), 2, "{down}");

            feed(&mut app, &up.repeat(3), &fs);
            assert_eq!(app.jump().unwrap().cursor(), 0, "{up}");
        }

        feed(&mut app, "jkq", &fs);

        assert_eq!(app.jump().unwrap().filter().text(), "jkq");
    }

    #[test]
    fn escape_clears_the_filter_then_closes() {
        let fs = test_fs::fixture_fs();
        for key in ["<Esc>", "<C-c>"] {
            let mut app = app();
            feed(&mut app, "zi", &fs);
            rank(&mut app, &[CRATES, OTHER]);
            feed(&mut app, "other", &fs);

            assert_eq!(feed(&mut app, key, &fs), Flow::Redraw, "{key}");
            let filter = app.jump().unwrap().filter();
            assert_eq!((filter.text(), filter.is_open()), ("", true), "{key}");
            assert_eq!(matched(&app).len(), 2, "{key}");

            assert_eq!(feed(&mut app, key, &fs), Flow::Redraw, "{key}");
            assert!(app.jump().is_none(), "{key}");
            assert_eq!(app.root(), Path::new(ROOT), "{key}");
        }

        let mut app = app();
        feed(&mut app, "zi<BS>", &fs);
        assert!(app.jump().is_none());
    }

    #[test]
    fn enter_with_no_match_does_nothing() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "zi", &fs);
        rank(&mut app, &[CRATES]);
        feed(&mut app, "zzz", &fs);

        let flow = feed(&mut app, "<CR>", &fs);

        assert_eq!(flow, Flow::Continue);
        assert!(app.jump().is_some());
        assert_eq!(app.root(), Path::new(ROOT));
    }

    #[test]
    fn enter_re_roots_at_the_selected_folder_and_records_it() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "/a<CR>P<Tab>", &fs);
        assert!(app.search().is_active());
        assert_eq!(app.active_region(), Region::Preview);
        feed(&mut app, "zi", &fs);
        app.take_recent_jobs();
        rank(&mut app, &[OTHER, CRATES]);

        let flow = feed(&mut app, "<Down><CR>", &fs);

        assert_eq!(flow, Flow::Redraw);
        assert!(app.jump().is_none());
        assert_eq!(app.root(), Path::new(CRATES));
        assert_eq!(app.cursor(), 0);
        assert!(!app.search().is_active());
        assert_eq!(app.active_region(), Region::Tree);
        assert_eq!(
            app.take_recent_jobs(),
            [RecentJob::Record(PathBuf::from(CRATES))]
        );
    }

    #[test]
    fn enter_on_a_folder_that_cannot_be_listed_keeps_the_tree() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "zi", &fs);
        app.take_recent_jobs();
        rank(&mut app, &[GONE]);

        feed(&mut app, "<CR>", &fs);

        assert!(app.jump().is_none());
        assert_eq!(app.root(), Path::new(ROOT));
        assert_eq!(app.take_recent_jobs(), []);
    }

    #[test]
    fn enter_while_ranking_does_nothing() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "zi", &fs);

        let flow = feed(&mut app, "<CR>", &fs);

        assert_eq!(flow, Flow::Continue);
        assert!(app.jump().is_some());
    }

    #[test]
    fn a_re_root_after_a_jump_replaces_the_jumped_root() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "zi", &fs);
        rank(&mut app, &[CRATES]);
        feed(&mut app, "<CR>", &fs);
        assert_eq!(app.root(), Path::new(CRATES));

        assert!(app.re_root(Path::new(ROOT), None, &fs));

        assert_eq!(app.root(), Path::new(ROOT));
        assert!(app.jump().is_none());
    }
}
