//! The `zi` picker: a list of recent folders whose pick re-roots the tree.

use agent_filetree::keymap::Action;
use agent_filetree::recent::{RecentFolder, RecentJob};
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
pub(super) fn type_key(app: &mut App, key: &KeyEvent, fs: &impl Fs) -> Flow {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let keymap = &app.sections.keymap;
    let down = keymap.binds_key(&DOWN, key)
        || key.code == KeyCode::Down
        || (ctrl && key.code == KeyCode::Char('n'));
    let up = keymap.binds_key(&UP, key)
        || key.code == KeyCode::Up
        || (ctrl && key.code == KeyCode::Char('p'));
    let close = key.code == KeyCode::Esc
        || key.code == KeyCode::Char('q') && !ctrl
        || ctrl && key.code == KeyCode::Char('c');

    let Some(jump) = &mut app.jump else {
        return Flow::Continue;
    };
    let len = jump.folders.as_ref().map_or(0, Vec::len);
    if down {
        jump.cursor = (jump.cursor + 1).min(len.saturating_sub(1));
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

/// Re-roots at `dir`; on success drops the old root's search, returns the keys to the tree
/// and records `dir` in the history.
fn pick(app: &mut App, dir: std::path::PathBuf, fs: &impl Fs) {
    if !app.re_root(&dir, None, fs) {
        return;
    }

    app.clear_search();
    app.leave_preview();
    app.recent_jobs.push(RecentJob::Record(dir));
}

/// Fills the open picker with `folders`; a ranking that lands after it closed is dropped.
pub(super) fn ranked(app: &mut App, folders: Vec<RecentFolder>) -> Flow {
    let Some(jump) = &mut app.jump else {
        return Flow::Continue;
    };
    jump.folders = Some(folders);
    jump.cursor = 0;

    Flow::Redraw
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::app::tests::{app, app_with_config, feed};
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs::{self, ROOT};

    fn folder(path: &str) -> RecentFolder {
        RecentFolder {
            path: PathBuf::from(path),
            label: path.to_owned(),
        }
    }

    fn rank(app: &mut App, paths: &[&str]) {
        let folders = paths.iter().copied().map(folder).collect();
        flow_for_event(app, AppEvent::Ranked(folders), &test_fs::fixture_fs());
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
        assert_eq!(app.active_region(), super::super::Region::Preview);
        feed(&mut app, "zi", &fs);
        app.take_recent_jobs();
        rank(&mut app, &[OTHER, CRATES]);

        let flow = feed(&mut app, "j<CR>", &fs);

        assert_eq!(flow, Flow::Redraw);
        assert!(app.jump().is_none());
        assert_eq!(app.root(), Path::new(CRATES));
        assert_eq!(app.cursor(), 0);
        assert!(!app.search().is_active());
        assert_eq!(app.active_region(), super::super::Region::Tree);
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

        assert!(app.re_root(Path::new(ROOT), None, &fs));

        assert_eq!(app.root(), Path::new(ROOT));
        assert!(app.jump().is_none());
    }
}
