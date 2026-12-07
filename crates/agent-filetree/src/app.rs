//! The companion's state and how inputs and events change the loop's course.

use std::num::NonZeroU16;
use std::path::Path;

use agent_filetree::keymap::{Action, Keymap};
use agent_filetree::opencode::ConnectionState;
use agent_filetree::theme::{GlyphSet, Glyphs};
use agent_filetree::tree::{Row, ScanDone, ScanJob, Tree};
use crossterm::event::{Event, KeyEventKind};

use crate::ui;

/// Leaves the companion.
pub const QUIT: Action = Action {
    name: "quit",
    default_keys: &["q", "<C-c>"],
    group: "General",
    description: "quit",
};
/// The key actions this module performs.
pub const ACTIONS: &[&Action] = &[&QUIT];

/// The config sections the companion reads.
#[derive(Debug, PartialEq, Eq)]
pub struct Sections {
    pub keymap: Keymap,
    pub feed: ui::Feed,
}

/// The state views read.
pub struct App {
    tree: Tree,
    /// `tree.visible_rows()`; refresh after anything that changes which nodes show, their
    /// depth, or their git status (`Row::dimmed`).
    rows: Vec<Row>,
    cursor: usize,
    offset: usize,
    glyphs: GlyphSet,
    sections: Sections,
    // TODO: the activity shimmer sets this.
    animating: bool,
}

impl App {
    pub fn new(tree: Tree, glyphs: GlyphSet, sections: Sections) -> Self {
        Self {
            rows: tree.visible_rows(),
            tree,
            cursor: 0,
            offset: 0,
            glyphs,
            sections,
            animating: false,
        }
    }

    pub fn root(&self) -> &Path {
        self.tree.root()
    }

    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn offset(&self) -> usize {
        self.offset
    }

    pub fn glyphs(&self) -> &'static Glyphs {
        self.glyphs.glyphs()
    }

    pub fn keymap(&self) -> &Keymap {
        &self.sections.keymap
    }

    pub fn feed_height(&self) -> NonZeroU16 {
        self.sections.feed.height
    }

    pub fn take_scan_requests(&mut self) -> Vec<ScanJob> {
        self.tree.take_scan_requests()
    }

    /// Whether anything on screen animates, which is what arms the frame tick.
    pub fn is_animating(&self) -> bool {
        self.animating
    }

    /// Records finished scans; a scan changes no row, so `rows` stays valid.
    fn apply_scans(&mut self, batch: Vec<ScanDone>) {
        for done in batch {
            self.tree.apply_scan(done);
        }
    }
}

/// What the loop hears besides terminal input.
#[derive(Debug)]
pub enum AppEvent {
    /// Background scans finished, batched by what was queued at once.
    Scanned(Vec<ScanDone>),
    /// The `--parent-pid` process has exited.
    ParentExited,
    /// SIGTERM or SIGHUP arrived.
    Terminated,
    /// The `OpenCode` connection changed.
    Connection(ConnectionState),
}

/// What the loop does after one input, event or frame tick.
#[derive(Debug, PartialEq, Eq)]
pub enum Flow {
    /// Nothing visible changed.
    Continue,
    /// Something visible changed; draw before waiting again.
    Redraw,
    /// Leave the loop.
    Quit,
}

/// The quit action's keys quit (key presses only); a resize redraws; anything else is ignored.
pub fn flow_for_input(input: &Event, keymap: &Keymap) -> Flow {
    match input {
        Event::Key(key)
            if key.kind == KeyEventKind::Press && keymap.action_for(key) == Some(&QUIT) =>
        {
            Flow::Quit
        }
        Event::Resize(..) => Flow::Redraw,
        _ => Flow::Continue,
    }
}

/// Scan results land in the tree and redraw; the parent exiting or a signal quits; connection
/// changes draw nothing yet.
pub fn flow_for_event(app: &mut App, event: AppEvent) -> Flow {
    match event {
        AppEvent::Scanned(batch) => {
            app.apply_scans(batch);
            Flow::Redraw
        }
        AppEvent::ParentExited | AppEvent::Terminated => Flow::Quit,
        // TODO: redraw once the header shows the connection state. Until then only the derived
        // Debug reads the state, which dead-code analysis ignores, so the arm names its variants.
        AppEvent::Connection(
            ConnectionState::Connected { .. }
            | ConnectionState::Reconnecting
            | ConnectionState::NoService,
        ) => Flow::Continue,
    }
}

#[cfg(test)]
mod tests {
    use std::assert_matches;

    use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};

    use agent_filetree::config::Config;
    use agent_filetree::tree::{ScanState, Totals};

    use super::*;
    use crate::test_fs;

    fn press(code: KeyCode, modifiers: KeyModifiers) -> Event {
        Event::Key(KeyEvent::new(code, modifiers))
    }

    fn keymap(text: &str) -> Keymap {
        Keymap::load(&mut Config::new(text), ACTIONS).unwrap()
    }

    fn app() -> App {
        App::new(
            test_fs::fixture(),
            GlyphSet::Nerd,
            Sections {
                keymap: keymap(""),
                feed: ui::Feed::default(),
            },
        )
    }

    #[test]
    fn q_and_ctrl_c_quit() {
        let keymap = keymap("");

        assert_eq!(
            flow_for_input(&press(KeyCode::Char('q'), KeyModifiers::NONE), &keymap),
            Flow::Quit
        );
        assert_eq!(
            flow_for_input(&press(KeyCode::Char('c'), KeyModifiers::CONTROL), &keymap),
            Flow::Quit
        );
    }

    #[test]
    fn a_remapped_quit_key_quits_and_the_old_one_does_not() {
        let keymap = keymap("[keymap]\nquit = [\"x\"]\n");

        assert_eq!(
            flow_for_input(&press(KeyCode::Char('x'), KeyModifiers::NONE), &keymap),
            Flow::Quit
        );
        assert_eq!(
            flow_for_input(&press(KeyCode::Char('q'), KeyModifiers::NONE), &keymap),
            Flow::Continue
        );
    }

    #[test]
    fn resize_redraws() {
        assert_eq!(
            flow_for_input(&Event::Resize(80, 24), &keymap("")),
            Flow::Redraw
        );
    }

    #[test]
    fn other_keys_and_key_releases_do_nothing() {
        let release = Event::Key(KeyEvent::new_with_kind_and_state(
            KeyCode::Char('q'),
            KeyModifiers::NONE,
            KeyEventKind::Release,
            KeyEventState::NONE,
        ));

        let keymap = keymap("");

        assert_eq!(
            flow_for_input(&press(KeyCode::Char('c'), KeyModifiers::NONE), &keymap),
            Flow::Continue
        );
        assert_eq!(flow_for_input(&release, &keymap), Flow::Continue);
    }

    #[test]
    fn parent_exit_and_termination_quit() {
        let mut app = app();

        assert_eq!(flow_for_event(&mut app, AppEvent::ParentExited), Flow::Quit);
        assert_eq!(flow_for_event(&mut app, AppEvent::Terminated), Flow::Quit);
    }

    #[test]
    fn scan_results_update_the_tree_and_redraw() {
        let mut app = app();
        let crates = app.tree().find(Path::new("crates")).unwrap();
        let totals = Totals { bytes: 7, lines: 3 };
        let done = ScanDone {
            path: app.root().join("crates"),
            totals: Some(totals),
        };

        let flow = flow_for_event(&mut app, AppEvent::Scanned(vec![done]));

        assert_eq!(flow, Flow::Redraw);
        assert_matches!(app.tree().node(crates).scan(), ScanState::Done(t) if *t == totals);
    }

    #[test]
    fn connection_changes_draw_nothing_yet() {
        let mut app = app();

        assert_eq!(
            flow_for_event(&mut app, AppEvent::Connection(ConnectionState::NoService)),
            Flow::Continue
        );
    }
}
