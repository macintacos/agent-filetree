//! The jump picker, which typing filters: recent folders under `zi` or files edited outside the
//! project under `go`, whose pick re-roots the tree, or lines the agent's replies named under
//! `gr`, whose pick opens the file's page there.

use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use agent_filetree::keymap::Action;
use agent_filetree::recent::{Place, PlaceKind, Ranking, RecentJob};
use agent_filetree::tree::Fs;
use agent_filetree_core::Reference;
use crossterm::event::KeyEvent;

use super::palette::{Lines, List};
use super::prompt::{self, Edit, Prompt};
use super::view::View;
use super::{App, Flow, Notice};

const JUMP: Action = Action {
    name: "jump",
    default_keys: &["zi"],
    description: "jump to a recent folder",
};
const JUMP_OUTSIDE: Action = Action {
    name: "jump_outside",
    default_keys: &["go"],
    description: "jump to a file edited outside",
};
const REFERENCES: Action = Action {
    name: "references",
    default_keys: &["gr"],
    description: "go to a line the agent named",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&JUMP, &JUMP_OUTSIDE, &REFERENCES];

/// What the open picker offers.
#[derive(Debug, PartialEq, Eq)]
pub enum Offer {
    /// Recent folders, still being ranked.
    Ranking,
    RecentFolders(Vec<Place>),
    OutsideFiles(Vec<Place>),
    /// Lines the agent's replies named.
    References(Vec<Place>),
}

/// The open picker: what it offers, its filter line, which always has focus, and the view over
/// the places that match it.
#[derive(Debug)]
pub struct Jump {
    offer: Offer,
    filter: Prompt,
    view: View,
}

impl Jump {
    fn new(offer: Offer) -> Self {
        Self {
            offer,
            filter: empty_filter(),
            view: View::new(),
        }
    }

    pub fn offer(&self) -> &Offer {
        &self.offer
    }

    pub fn filter(&self) -> &Prompt {
        &self.filter
    }

    /// The cursor's index into the matching places.
    pub fn cursor(&self) -> usize {
        self.view.cursor()
    }

    pub fn offset(&self) -> usize {
        self.view.offset()
    }

    /// The places whose label the filter finds, in the order the cursor indexes them; none
    /// while recent folders are being ranked.
    pub fn matching(&self) -> impl Iterator<Item = &Place> {
        let places: &[Place] = match &self.offer {
            Offer::Ranking => &[],
            Offer::RecentFolders(places)
            | Offer::OutsideFiles(places)
            | Offer::References(places) => places,
        };

        places
            .iter()
            .filter(|place| self.filter.query().admits(&place.label))
    }

    /// The matching places, as the shared keys move over them.
    pub(super) fn palette_list(&mut self) -> List<'_> {
        let len = self.matching().count();
        List::new(&mut self.view, Lines::All(len))
    }
}

/// A focused filter with no text.
fn empty_filter() -> Prompt {
    let mut filter = Prompt::default();
    filter.open();
    filter
}

impl App {
    /// The open jump picker.
    pub fn jump(&self) -> Option<&Jump> {
        self.jump.as_ref()
    }

    /// Records how many places the palette shows, scrolling so its cursor stays on screen.
    pub fn set_jump_viewport(&mut self, rows: usize) {
        if let Some(jump) = &mut self.jump {
            jump.palette_list().set_height(rows);
        }
    }

    /// Closes the picker and goes to the matching place at `index`.
    pub(super) fn pick_place(&mut self, index: usize, fs: &impl Fs) -> Flow {
        let place = self
            .jump
            .as_ref()
            .and_then(|jump| jump.matching().nth(index));
        let Some((path, kind)) = place.map(|place| (place.path.clone(), place.kind)) else {
            return Flow::Continue;
        };

        self.jump = None;
        match kind {
            PlaceKind::Folder => pick_folder(self, path, fs),
            PlaceKind::File => {
                pick_file(self, &path, fs);
            }
            PlaceKind::Line(line) => pick_reference(self, path, line, fs),
        }

        Flow::Redraw
    }

    /// Opens the picker on `places`, or shows `none` when there are none.
    fn offer(&mut self, places: Vec<Place>, offer: fn(Vec<Place>) -> Offer, none: Notice) {
        if places.is_empty() {
            self.notice = Some(none);
        } else {
            self.jump = Some(Jump::new(offer(places)));
        }
    }

    /// The recent-folder work asked for since the last call.
    pub fn take_recent_jobs(&mut self) -> Vec<RecentJob> {
        std::mem::take(&mut self.recent_jobs)
    }

    /// The lines the shown session's replies named, newest reply first.
    fn reference_places(&self) -> Vec<Place> {
        let Some(root) = self.store.shown_root() else {
            return Vec::new();
        };

        self.references
            .listed(root)
            .map(|Reference { path, line }| {
                let relative = self.tree.relative(path);
                let shown = relative.as_deref().unwrap_or(path);
                Place {
                    path: path.clone(),
                    kind: PlaceKind::Line(*line),
                    label: format!("{}:{line}", shown.display()),
                }
            })
            .collect()
    }

    /// The files the shown family's edits wrote outside its project, newest first.
    fn outside_places(&self) -> Vec<Place> {
        let written = self
            .store
            .shown_root()
            .map_or_else(Vec::new, |root| self.outside.written(root));

        written
            .into_iter()
            .map(|path| Place {
                path: path.to_path_buf(),
                kind: PlaceKind::File,
                label: path.display().to_string(),
            })
            .collect()
    }
}

/// Opens the picker when `action` is one of this module's: recent folders still to be ranked, or
/// the files written outside or the lines named in replies so far. The footer says so when there
/// are none.
pub(super) fn perform(app: &mut App, action: &Action) -> Option<Flow> {
    if action == &JUMP {
        app.jump = Some(Jump::new(Offer::Ranking));
        app.recent_jobs.push(RecentJob::Rank {
            root: app.root().to_path_buf(),
        });
    } else if action == &JUMP_OUTSIDE {
        app.offer(
            app.outside_places(),
            Offer::OutsideFiles,
            Notice::NoOutsideEdits,
        );
    } else if action == &REFERENCES {
        app.offer(
            app.reference_places(),
            Offer::References,
            Notice::NoNamedLines,
        );
    } else {
        return None;
    }

    Some(Flow::Redraw)
}

/// Takes `key` while the palette is open: edits the filter, picks the place under the cursor,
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
            let index = jump.cursor();
            return app.pick_place(index, fs);
        }
        Edit::FolderToggled | Edit::Ignored => {
            let moved = jump.palette_list().step(&app.sections.keymap, key);
            return if moved { Flow::Redraw } else { Flow::Continue };
        }
    }
    jump.palette_list().move_to_first();

    Flow::Redraw
}

/// Re-roots at `dir`; on success stops following the agent, drops the old root's searches,
/// returns the keys to the tree and records `dir` in the history.
fn pick_folder(app: &mut App, dir: PathBuf, fs: &impl Fs) {
    if !app.re_root(&dir, None, fs) {
        return;
    }

    app.claim_root();
    app.clear_root_views();
    app.recent_jobs.push(RecentJob::Record(dir));
}

/// Re-roots at `file`'s folder with the cursor on `file`; says whether it did. On success stops
/// following the agent, drops the old root's searches and returns the keys to the tree. The
/// footer explains a `file` the tree hides.
fn pick_file(app: &mut App, file: &Path, fs: &impl Fs) -> bool {
    let Some(parent) = file.parent() else {
        return false;
    };
    if !app.re_root(parent, Some(file), fs) {
        return false;
    }

    app.claim_root();
    app.clear_root_views();
    // Last, so it replaces the notice `claim_root` sets.
    app.note_hidden(file);

    true
}

/// Opens the page of `file` at `line` with the tree's cursor on it, re-rooting at its folder when it
/// is outside the root. For a file under the root that is gone, the cursor and what shows stay, but
/// the folders above it may open. The footer explains a `file` the tree hides, which never opens.
fn pick_reference(app: &mut App, file: PathBuf, line: NonZeroUsize, fs: &impl Fs) {
    match app.open_at(&file, line, fs) {
        Ok(true) => {
            app.leave_feed();
        }
        Ok(false) if app.tree.relative(&file).is_none() => {
            // The page follows the cursor, which can't be on a hidden file.
            if pick_file(app, &file, fs) && !app.tree.hides(&file) {
                app.show_on_page(file, Some(line));
            }
        }
        Ok(false) if app.tree.hides(&file) => {
            app.note_hidden(&file);
        }
        Ok(false) => {
            tracing::warn!(path = %file.display(), "a referenced file is not in the tree");
        }
        Err(error) => {
            tracing::warn!(path = %file.display(), %error, "listing a folder failed");
        }
    }
}

/// Fills the palette still ranking for the shown root, or closes it when there is no folder; any
/// other ranking is stale and dropped.
pub(super) fn ranked(app: &mut App, ranking: Ranking) -> Flow {
    let root_matches = ranking.root == app.root();
    let Some(jump) = &mut app.jump else {
        return Flow::Continue;
    };
    if !root_matches || jump.offer != Offer::Ranking {
        return Flow::Continue;
    }

    if ranking.folders.is_empty() {
        app.jump = None;
        app.notice = Some(Notice::NoRecentFolders);
    } else {
        jump.offer = Offer::RecentFolders(ranking.folders);
    }

    Flow::Redraw
}

#[cfg(test)]
mod tests {
    use agent_filetree::follow::Followed;
    use agent_filetree_core::{Activity, Phase, Replied};

    use super::*;
    use crate::app::outside::tests::{app_in, edit, fold};
    use crate::app::preview::tests::{cursor_path, done};
    use crate::app::references::tests::reference;
    use crate::app::tests::{app, app_with_config, feed};
    use crate::app::{AppEvent, Region, flow_for_event};
    use crate::test_fs::{self, MemFs, ROOT};

    fn place(path: &str, kind: PlaceKind) -> Place {
        Place {
            path: PathBuf::from(path),
            kind,
            label: path.to_owned(),
        }
    }

    fn folder(path: &str) -> Place {
        place(path, PlaceKind::Folder)
    }

    fn outside_file(path: &str) -> Place {
        place(path, PlaceKind::File)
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
        assert_eq!(app.jump().unwrap().offer(), &Offer::Ranking);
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
            app.jump().unwrap().offer(),
            &Offer::RecentFolders(vec![folder(CRATES), folder(OTHER)])
        );
    }

    #[test]
    fn a_key_with_nothing_to_list_says_so_and_leaves_the_keys_with_the_tree() {
        let fs = test_fs::fixture_fs();
        for (keys, notice) in [
            ("zi", Notice::NoRecentFolders),
            ("go", Notice::NoOutsideEdits),
            ("gr", Notice::NoNamedLines),
        ] {
            let mut app = app();

            feed(&mut app, keys, &fs);
            rank(&mut app, &[]);

            assert!(app.jump().is_none(), "{keys}");
            assert_eq!(app.notice(), Some(notice), "{keys}");
            feed(&mut app, "j", &fs);
            assert_eq!(app.cursor(), 1, "{keys}");
        }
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

        assert_eq!(app.jump().unwrap().offer(), &Offer::Ranking);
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
        assert_eq!(
            jump.offer(),
            &Offer::RecentFolders(vec![folder(CRATES), folder(OTHER)])
        );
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
        feed(&mut app, "/a<CR>d", &fs);
        assert!(app.search().is_active());
        assert_eq!(app.active_region(), Region::Page);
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

    const NOTES: &str = "/elsewhere/notes.md";
    const DRAFT: &str = "/elsewhere/draft.md";

    /// The fixture's listings, with [`NOTES`] and [`DRAFT`] in a folder of their own.
    fn elsewhere_fs() -> MemFs {
        let mut fs = test_fs::fixture_fs();
        let files = vec![
            test_fs::file("draft.md", 1, 1),
            test_fs::file("notes.md", 1, 1),
        ];
        fs.dirs.insert("/elsewhere".into(), files);
        fs
    }

    /// An app whose agent wrote `paths` outside its project, oldest first.
    fn app_that_wrote(paths: &[&str], fs: &MemFs) -> App {
        let mut app = app_in(ROOT, fs);
        for (path, at) in paths.iter().zip(1..) {
            let write = Activity {
                at,
                ..edit(path, *path, Phase::Succeeded)
            };
            fold(&mut app, write, fs);
        }
        app
    }

    #[test]
    fn go_lists_the_written_files_newest_first() {
        let fs = elsewhere_fs();
        let mut app = app_that_wrote(&[NOTES, DRAFT], &fs);
        fold(
            &mut app,
            edit("3", "/elsewhere/refused", Phase::Denied),
            &fs,
        );

        let flow = feed(&mut app, "go", &fs);

        assert_eq!(flow, Flow::Redraw);
        assert_eq!(
            app.jump().unwrap().offer(),
            &Offer::OutsideFiles(vec![outside_file(DRAFT), outside_file(NOTES)])
        );
        assert_eq!(app.take_recent_jobs(), []);
    }

    #[test]
    fn an_outside_file_spelled_with_dots_lists_once_and_roots_at_its_real_folder() {
        let real = "/work/outside.txt";
        let climbing = format!("{ROOT}/../outside.txt");
        let mut fs = test_fs::fixture_fs();
        fs.links.insert(climbing.clone().into(), Some(real.into()));
        let mut app = app_that_wrote(&[&climbing, real], &fs);

        feed(&mut app, "go", &fs);
        assert_eq!(
            app.jump().unwrap().offer(),
            &Offer::OutsideFiles(vec![outside_file(real)])
        );

        feed(&mut app, "<CR>", &fs);
        assert_eq!(app.root(), Path::new("/work"));

        feed(&mut app, "-", &fs);
        assert_eq!(app.root(), Path::new("/"));
    }

    #[test]
    fn typing_filters_the_outside_files() {
        let fs = elsewhere_fs();
        let mut app = app_that_wrote(&[NOTES, DRAFT], &fs);

        feed(&mut app, "gonotes", &fs);

        assert_eq!(matched(&app), [Path::new(NOTES)]);
    }

    #[test]
    fn the_open_list_keeps_its_files_when_a_write_or_a_ranking_lands() {
        let fs = elsewhere_fs();
        let mut app = app_that_wrote(&[NOTES], &fs);
        // The ranking `zi` asked for is still on its way when `go` opens.
        feed(&mut app, "zi<Esc>go", &fs);

        fold(&mut app, edit("2", DRAFT, Phase::Succeeded), &fs);
        rank(&mut app, &[OTHER]);

        assert_eq!(matched(&app), [Path::new(NOTES)]);
    }

    #[test]
    fn enter_on_an_outside_file_re_roots_at_its_folder_with_the_cursor_on_it() {
        let fs = elsewhere_fs();
        let mut app = app_that_wrote(&[NOTES], &fs);
        feed(&mut app, "/a<CR><C-w>j", &fs);
        assert!(app.search().is_active());
        assert!(app.is_feed_active());

        let flow = feed(&mut app, "go<CR>", &fs);

        assert_eq!(flow, Flow::Redraw);
        assert!(app.jump().is_none());
        assert_eq!(app.root(), Path::new("/elsewhere"));
        assert_eq!(app.cursor(), 1);
        assert!(!app.search().is_active());
        assert!(!app.is_feed_active());
        assert_eq!(app.take_recent_jobs(), []);
        assert_eq!(app.outside_writes(), 1);
    }

    #[test]
    fn enter_on_a_hidden_outside_file_says_why_the_cursor_is_not_on_it() {
        let mut fs = elsewhere_fs();
        let files = fs.dirs.get_mut(Path::new("/elsewhere")).unwrap();
        files.push(test_fs::file(".env", 1, 1));
        let mut app = app_that_wrote(&["/elsewhere/.env"], &fs);

        feed(&mut app, "Hjgo<CR>", &fs);

        assert_eq!(app.root(), Path::new("/elsewhere"));
        assert_eq!(app.cursor(), 0);
        assert_eq!(app.notice(), Some(Notice::HiddenName));
    }

    #[test]
    fn enter_on_a_deleted_outside_file_puts_the_cursor_on_the_first_row() {
        let fs = elsewhere_fs();
        let mut app = app_that_wrote(&["/elsewhere/deleted.md"], &fs);

        feed(&mut app, "jgo<CR>", &fs);

        assert_eq!(app.root(), Path::new("/elsewhere"));
        assert_eq!(app.cursor(), 0);
    }

    #[test]
    fn enter_on_an_outside_file_whose_folder_is_gone_keeps_the_tree() {
        let mut fs = elsewhere_fs();
        fs.links.insert("/gone".into(), None);
        let mut app = app_that_wrote(&["/gone/a.md"], &fs);

        feed(&mut app, "/a<CR>go<CR>", &fs);

        assert!(app.jump().is_none());
        assert_eq!(app.root(), Path::new(ROOT));
        assert!(app.search().is_active());
    }

    /// An app showing `ses_a`, whose agent named `lines` in one reply.
    fn app_with_named_lines(lines: &[(&str, usize)], fs: &MemFs) -> App {
        let mut app = app_in(ROOT, fs);
        let replied = Replied {
            at: 1,
            references: lines
                .iter()
                .map(|&(path, line)| reference(path, line))
                .collect(),
        };
        let followed = Followed::Replies {
            root: "ses_a".to_owned(),
            replies: vec![replied],
        };
        flow_for_event(&mut app, AppEvent::Followed(followed), fs);
        app
    }

    const LIB: &str = "/work/agent-filetree/crates/core/lib.rs";

    /// The file the page shows and the line it was opened at.
    fn previewed(app: &App) -> Option<(&Path, usize)> {
        let path = app.preview_path()?;
        Some((path, app.preview_line(path)?.get()))
    }

    #[test]
    fn gr_lists_the_named_lines_by_their_path_under_the_root() {
        let fs = elsewhere_fs();
        let mut app = app_with_named_lines(&[(LIB, 12), (NOTES, 3)], &fs);

        let flow = feed(&mut app, "gr", &fs);

        assert_eq!(flow, Flow::Redraw);
        let labels: Vec<&str> = app
            .jump()
            .unwrap()
            .matching()
            .map(|place| place.label.as_str())
            .collect();
        assert_eq!(labels, ["crates/core/lib.rs:12", "/elsewhere/notes.md:3"]);
    }

    #[test]
    fn typing_filters_the_references_by_path_and_line() {
        let fs = elsewhere_fs();
        let mut app = app_with_named_lines(&[(LIB, 12), (LIB, 345), (NOTES, 3)], &fs);

        for (filter, found) in [("lib", 2), (":34", 1), ("rs:12", 1), ("notes.md:3", 1)] {
            feed(&mut app, &format!("gr{filter}"), &fs);
            assert_eq!(matched(&app).len(), found, "{filter}");
            feed(&mut app, "<Esc><Esc>", &fs);
        }
    }

    #[test]
    fn enter_on_a_reference_reveals_its_file_and_opens_its_page_at_the_line() {
        let fs = test_fs::fixture_fs();
        // Folders closed, from the tree, the feed, a call's page and a file's.
        for keys in ["zM", "zM<C-w>j", "zM<C-w>j<Space>", "zMG<CR>"] {
            let mut app = app_with_named_lines(&[(LIB, 12)], &fs);
            fold(&mut app, edit("1", LIB, Phase::Succeeded), &fs);
            feed(&mut app, keys, &fs);

            let flow = feed(&mut app, "gr<CR>", &fs);

            assert_eq!(flow, Flow::Redraw, "{keys}");
            assert!(app.jump().is_none(), "{keys}");
            assert_eq!(cursor_path(&app), Path::new(LIB), "{keys}");
            assert_eq!(previewed(&app), Some((Path::new(LIB), 12)), "{keys}");
            assert_eq!(app.active_region(), Region::Page, "{keys}");
            assert!(!app.is_feed_active(), "{keys}");
            assert!(app.inspected().is_none(), "{keys}");
            assert_eq!(app.root(), Path::new(ROOT), "{keys}");
        }
    }

    #[test]
    fn enter_on_a_reference_outside_the_root_re_roots_at_its_folder() {
        let fs = elsewhere_fs();
        let mut app = app_with_named_lines(&[(NOTES, 3)], &fs);

        feed(&mut app, "gr<CR>", &fs);

        assert_eq!(app.root(), Path::new("/elsewhere"));
        assert_eq!(cursor_path(&app), Path::new(NOTES));
        assert_eq!(previewed(&app), Some((Path::new(NOTES), 3)));
        assert_eq!(app.notice, Some(Notice::FollowAgent(false)));
    }

    #[test]
    fn enter_on_a_reference_to_a_deleted_file_keeps_the_root() {
        let fs = test_fs::fixture_fs();
        let gone = format!("{ROOT}/crates/gone.rs");
        let mut app = app_with_named_lines(&[(&gone, 3)], &fs);
        feed(&mut app, "3j", &fs);
        let cursor = cursor_path(&app);

        feed(&mut app, "gr<CR>", &fs);

        assert!(app.jump().is_none());
        assert_eq!(app.root(), Path::new(ROOT));
        assert_eq!(cursor_path(&app), cursor);
        assert!(!app.is_page_shown());
    }

    #[test]
    fn enter_on_a_reference_to_a_file_gone_from_a_closed_folder_shows_what_the_folder_holds() {
        let fs = test_fs::fixture_fs();
        let gone = format!("{ROOT}/docs/gone.md");
        let mut app = app_with_named_lines(&[(&gone, 3)], &fs);
        feed(&mut app, "G", &fs);
        let cursor = cursor_path(&app);

        feed(&mut app, "gr<CR>", &fs);

        let config = Path::new(ROOT).join("docs/config.md");
        assert!(
            app.rows()
                .iter()
                .any(|row| app.tree().path(row.id) == config)
        );
        assert_eq!(cursor_path(&app), cursor);
        assert!(!app.is_page_shown());
    }

    #[test]
    fn enter_on_a_reference_to_a_hidden_file_under_the_root_says_why_nothing_opened() {
        let mut fs = test_fs::fixture_fs();
        let docs = Path::new(ROOT).join("docs");
        let files = fs.dirs.get_mut(&docs).unwrap();
        files.push(test_fs::file(".env", 1, 1));
        let hidden = format!("{ROOT}/docs/.env");
        let mut app = app_with_named_lines(&[(&hidden, 3)], &fs);
        feed(&mut app, "H3j", &fs);
        let cursor = cursor_path(&app);

        feed(&mut app, "gr<CR>", &fs);

        assert_eq!(app.notice(), Some(Notice::HiddenName));
        assert_eq!(app.root(), Path::new(ROOT));
        assert_eq!(cursor_path(&app), cursor);
        assert!(!app.is_page_shown());
        let docs = app.tree().find(&docs).unwrap();
        assert!(!app.tree().node(docs).is_expanded());
    }

    #[test]
    fn enter_on_a_reference_to_a_hidden_file_outside_the_root_re_roots_without_a_page() {
        let mut fs = elsewhere_fs();
        let files = fs.dirs.get_mut(Path::new("/elsewhere")).unwrap();
        files.push(test_fs::file(".env", 1, 1));
        let mut app = app_with_named_lines(&[("/elsewhere/.env", 3)], &fs);

        feed(&mut app, "Hgr<CR>", &fs);
        app.take_preview_request();

        assert_eq!(app.root(), Path::new("/elsewhere"));
        assert_eq!(app.cursor(), 0);
        assert_eq!(app.notice(), Some(Notice::HiddenName));
        assert_eq!(app.preview_path(), None);
        assert!(!app.is_page_shown());
    }

    #[test]
    fn a_picker_that_closes_leaves_a_page_on_its_line() {
        let fs = elsewhere_fs();
        for (keys, mut app) in [
            ("gr", app_with_named_lines(&[(LIB, 3)], &fs)),
            ("go", app_that_wrote(&[NOTES], &fs)),
        ] {
            app.set_viewport(20);
            feed(&mut app, "G<CR>", &fs);
            let job = app.take_preview_request().unwrap();
            app.apply_preview(done(job.path, 100));
            app.lay_out_page(34, 10);
            feed(&mut app, "20j", &fs);

            feed(&mut app, keys, &fs);
            assert!(app.jump().is_some(), "{keys}");
            feed(&mut app, "<Esc>", &fs);

            assert!(app.is_page_covering(), "{keys}");
            assert_eq!(app.page_line(), NonZeroUsize::new(21), "{keys}");
        }
    }

    #[test]
    fn enter_on_a_reference_whose_folder_is_gone_keeps_the_tree() {
        let mut fs = test_fs::fixture_fs();
        fs.links.insert("/gone".into(), None);
        let mut app = app_with_named_lines(&[("/gone/a.md", 3)], &fs);

        feed(&mut app, "gr<CR>", &fs);

        assert_eq!(app.root(), Path::new(ROOT));
        assert!(!app.is_page_shown());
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
