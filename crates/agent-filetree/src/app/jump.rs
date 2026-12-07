//! The `zi` picker: a list of recent folders whose pick re-roots the tree.

use std::path::PathBuf;

use agent_filetree::keymap::Action;
use agent_filetree::recent::{Ranking, RecentFolder, RecentJob};
use agent_filetree::tree::Fs;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::navigate::{DOWN, UP};
use super::{App, Flow};

const JUMP: Action = Action {
    name: "jump",
    default_keys: &["zi"],
    group: "Tree",
    description: "jump to a recent folder",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&JUMP];

/// The open picker: its folders (`None` while ranking) and the selected row.
#[derive(Debug, Default)]
pub struct Jump {
    folders: Option<Vec<RecentFolder>>,
    cursor: usize,
}

impl Jump {
    /// The folders to offer, or `None` while they are being ranked.
    pub fn folders(&self) -> Option<&[RecentFolder]> {
        self.folders.as_deref()
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }
}

impl App {
    /// The open picker.
    pub fn jump(&self) -> Option<&Jump> {
        self.jump.as_ref()
    }

    /// The recent-folder work asked for since the last call.
    pub fn take_recent_jobs(&mut self) -> Vec<RecentJob> {
        std::mem::take(&mut self.recent_jobs)
    }
}

/// Opens the picker and asks for its folders when `action` is the jump action.
pub(super) fn perform(app: &mut App, action: &Action) -> Option<Flow> {
    if action != &JUMP {
        return None;
    }

    app.jump = Some(Jump::default());
    app.recent_jobs.push(RecentJob::Rank {
        root: app.root().to_path_buf(),
    });

    Some(Flow::Redraw)
}

/// Moves the selection, picks, or closes the picker; every other key does nothing.
///
/// `down` and `up` follow the keymap's single-key bindings; `<Down>`/`<Up>`,
/// `<C-n>`/`<C-p>`, `<CR>`, `<Esc>`, `<C-c>` and `q` are fixed.
pub(super) fn type_key(app: &mut App, key: &KeyEvent, fs: &impl Fs) -> Flow {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let keymap = &app.sections.keymap;
    let down = keymap.binds_key(&DOWN, key)
        || matches!(
            (key.code, ctrl),
            (KeyCode::Down, _) | (KeyCode::Char('n'), true)
        );
    let up = keymap.binds_key(&UP, key)
        || matches!(
            (key.code, ctrl),
            (KeyCode::Up, _) | (KeyCode::Char('p'), true)
        );
    let close = matches!(
        (key.code, ctrl),
        (KeyCode::Esc, _) | (KeyCode::Char('q'), false) | (KeyCode::Char('c'), true)
    );

    let Some(jump) = &mut app.jump else {
        return Flow::Continue;
    };
    let folder_count = jump.folders.as_ref().map_or(0, Vec::len);
    if down {
        jump.cursor = (jump.cursor + 1).min(folder_count.saturating_sub(1));
    } else if up {
        jump.cursor = jump.cursor.saturating_sub(1);
    } else if close {
        app.jump = None;
    } else if key.code == KeyCode::Enter {
        let Some(folder) = jump.folders.as_ref().and_then(|f| f.get(jump.cursor)) else {
            return Flow::Continue;
        };
        let dir = folder.path.clone();
        app.jump = None;
        pick(app, dir, fs);
    } else {
        return Flow::Continue;
    }

    Flow::Redraw
}

/// Re-roots at `dir`; on success drops the old root's searches, returns the keys to the tree
/// and records `dir` in the history.
fn pick(app: &mut App, dir: PathBuf, fs: &impl Fs) {
    if !app.re_root(&dir, None, fs) {
        return;
    }

    app.clear_search();
    app.clear_grep();
    app.leave_preview();
    app.recent_jobs.push(RecentJob::Record(dir));
}

/// Fills the picker still ranking for the shown root; any other ranking is stale and dropped.
pub(super) fn ranked(app: &mut App, ranking: Ranking) -> Flow {
    let root_matches = ranking.root == app.root();
    let Some(jump) = &mut app.jump else {
        return Flow::Continue;
    };
    if !root_matches || jump.folders.is_some() {
        return Flow::Continue;
    }

    jump.folders = Some(ranking.folders);
    jump.cursor = 0;

    Flow::Redraw
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;
    use std::path::Path;

    use agent_filetree::grep::{Grepped, Hit, Hits, Tool};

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
        feed(&mut app, "j", &fs);

        rank(&mut app, &[OTHER]);

        let jump = app.jump().unwrap();
        assert_eq!(jump.folders().unwrap(), [folder(CRATES), folder(OTHER)]);
        assert_eq!(jump.cursor(), 1);
    }

    #[test]
    fn the_selection_moves_and_clamps_at_both_ends() {
        let fs = test_fs::fixture_fs();
        for (down, up) in [("j", "k"), ("<Down>", "<Up>"), ("<C-n>", "<C-p>")] {
            let mut app = app();
            feed(&mut app, "zi", &fs);
            rank(&mut app, &[CRATES, OTHER, ROOT]);

            feed(&mut app, &format!("{down}{down}{down}"), &fs);
            assert_eq!(app.jump().unwrap().cursor(), 2, "{down}");

            feed(&mut app, &format!("{up}{up}{up}"), &fs);
            assert_eq!(app.jump().unwrap().cursor(), 0, "{up}");
        }
    }

    #[test]
    fn a_remapped_down_key_moves_the_selection() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with_config("[keymap]\ndown = [\"s\"]\n");
        feed(&mut app, "zi", &fs);
        rank(&mut app, &[CRATES, OTHER]);

        feed(&mut app, "s", &fs);

        assert_eq!(app.jump().unwrap().cursor(), 1);
    }

    #[test]
    fn esc_ctrl_c_and_q_close_without_re_rooting() {
        let fs = test_fs::fixture_fs();
        for key in ["<Esc>", "<C-c>", "q"] {
            let mut app = app();
            feed(&mut app, "zi", &fs);
            rank(&mut app, &[CRATES]);

            let flow = feed(&mut app, key, &fs);

            assert_eq!(flow, Flow::Redraw, "{key}");
            assert!(app.jump().is_none(), "{key}");
            assert_eq!(app.root(), Path::new(ROOT), "{key}");
        }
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

        let flow = feed(&mut app, "j<CR>", &fs);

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
    fn the_picker_opened_over_a_hits_list_takes_the_keys_and_its_pick_ends_the_search() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "g/a<CR>", &fs);
        let job = app.take_grep_job().unwrap();
        let hit = |relative: &str| Hit {
            path: Path::new(ROOT).join(relative),
            line: NonZeroUsize::MIN,
            snippet: "a".to_owned(),
        };
        let grepped = Grepped {
            generation: job.generation,
            outcome: Ok(Hits {
                tool: Tool::Rg,
                hits: vec![hit("README.md"), hit("Cargo.toml")],
                more: false,
            }),
        };
        flow_for_event(&mut app, AppEvent::Grepped(grepped), &fs);
        feed(&mut app, "zi", &fs);
        rank(&mut app, &[OTHER, CRATES]);

        feed(&mut app, "j", &fs);

        assert_eq!(app.jump().unwrap().cursor(), 1);
        assert_eq!(app.grep().list().unwrap().cursor(), 0);

        feed(&mut app, "<CR>", &fs);

        assert_eq!(app.root(), Path::new(CRATES));
        assert!(!app.grep().is_active());
        assert!(job.cancel.is_cancelled());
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
