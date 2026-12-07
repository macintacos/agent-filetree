//! The companion's state and how inputs and events change the loop's course.

mod navigate;

use std::num::{NonZeroU16, NonZeroUsize};
use std::path::Path;

use agent_filetree::keymap::{Action, Keymap, Pending};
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
    /// Rows the tree view showed in the last frame, at least 1.
    viewport: usize,
    pending: Pending,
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
            viewport: 1,
            pending: Pending::default(),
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

    fn perform(&mut self, action: &Action, count: Option<NonZeroUsize>) -> Flow {
        if action == &QUIT {
            return Flow::Quit;
        }
        navigate::perform(self, action, count).unwrap_or(Flow::Continue)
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

/// Key presses go through the keymap and perform the action they complete; a resize redraws;
/// anything else is ignored.
pub fn flow_for_input(app: &mut App, input: &Event) -> Flow {
    match input {
        Event::Key(key) if key.kind == KeyEventKind::Press => {
            match app.sections.keymap.press(&mut app.pending, key) {
                Some(fired) => app.perform(fired.action, fired.count),
                None => Flow::Continue,
            }
        }
        Event::Resize(..) => Flow::Redraw,
        _ => Flow::Continue,
    }
}

/// Every module's key actions, as the keymap registers them.
pub fn actions() -> Vec<&'static Action> {
    [navigate::ACTIONS, ACTIONS].concat()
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
    use agent_filetree::keymap::KeySequence;
    use agent_filetree::tree::{ScanState, Totals};

    use super::*;
    use crate::test_fs;

    fn press(code: KeyCode, modifiers: KeyModifiers) -> Event {
        Event::Key(KeyEvent::new(code, modifiers))
    }

    fn keymap(text: &str) -> Keymap {
        Keymap::load(&mut Config::new(text), &actions()).unwrap()
    }

    fn app_with_config(text: &str) -> App {
        App::new(
            test_fs::fixture(),
            GlyphSet::Nerd,
            Sections {
                keymap: keymap(text),
                feed: ui::Feed::default(),
            },
        )
    }

    fn app() -> App {
        app_with_config("")
    }

    /// Types `keys`, written in vim notation, and returns the last key's flow.
    fn feed(app: &mut App, keys: &str) -> Flow {
        let sequence: KeySequence = keys.parse().unwrap();
        sequence
            .events()
            .map(|key| flow_for_input(app, &Event::Key(key)))
            .last()
            .unwrap()
    }

    /// The state a case checks: the flow, the root's name, the cursor's index and
    /// root-relative path, the offset, and the visible row count.
    fn summary(app: &App, flow: &Flow) -> String {
        let root = app.root().file_name().unwrap().to_string_lossy();
        let path = app.rows().get(app.cursor()).map_or_default(|row| {
            let path = app.tree().path(row.id);
            path.strip_prefix(app.root()).unwrap().display().to_string()
        });
        format!(
            "{flow:?} {root} cursor={} {path} offset={} rows={}",
            app.cursor(),
            app.offset(),
            app.rows().len()
        )
    }

    /// (action name, keys typed first to set up, keys under test, expected summary)
    const CASES: &[(&str, &str, &str, &str)] = &[
        (
            "quit",
            "",
            "q",
            "Quit agent-filetree cursor=0 .git offset=0 rows=17",
        ),
        (
            "quit",
            "",
            "<C-c>",
            "Quit agent-filetree cursor=0 .git offset=0 rows=17",
        ),
        (
            "down",
            "",
            "j",
            "Redraw agent-filetree cursor=1 crates offset=0 rows=17",
        ),
        (
            "down",
            "",
            "5j",
            "Redraw agent-filetree cursor=5 crates/Cargo.toml offset=1 rows=17",
        ),
        (
            "down",
            "G",
            "j",
            "Redraw agent-filetree cursor=16 README.md offset=12 rows=17",
        ),
        (
            "up",
            "G",
            "k",
            "Redraw agent-filetree cursor=15 modified.rs offset=12 rows=17",
        ),
        (
            "up",
            "G",
            "3k",
            "Redraw agent-filetree cursor=13 link-in-root offset=12 rows=17",
        ),
        (
            "up",
            "",
            "k",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17",
        ),
        (
            "top",
            "G",
            "gg",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17",
        ),
        (
            "top",
            "G",
            "4gg",
            "Redraw agent-filetree cursor=3 crates/core/CLAUDE.md offset=3 rows=17",
        ),
        (
            "bottom",
            "",
            "G",
            "Redraw agent-filetree cursor=16 README.md offset=12 rows=17",
        ),
        (
            "bottom",
            "",
            "7G",
            "Redraw agent-filetree cursor=6 docs offset=2 rows=17",
        ),
        (
            "half_page_down",
            "",
            "<C-d>",
            "Redraw agent-filetree cursor=2 crates/core offset=2 rows=17",
        ),
        (
            "half_page_down",
            "",
            "3<C-d>",
            "Redraw agent-filetree cursor=3 crates/core/CLAUDE.md offset=3 rows=17",
        ),
        (
            "half_page_down",
            "15j",
            "<C-d>",
            "Redraw agent-filetree cursor=16 README.md offset=12 rows=17",
        ),
        (
            "half_page_up",
            "G",
            "<C-u>",
            "Redraw agent-filetree cursor=14 link-out offset=10 rows=17",
        ),
        (
            "half_page_up",
            "G",
            "2<C-u>",
            "Redraw agent-filetree cursor=14 link-out offset=10 rows=17",
        ),
        (
            "scroll_down",
            "",
            "<C-e>",
            "Redraw agent-filetree cursor=1 crates offset=1 rows=17",
        ),
        (
            "scroll_down",
            "",
            "4<C-e>",
            "Redraw agent-filetree cursor=4 crates/core/lib.rs offset=4 rows=17",
        ),
        (
            "scroll_down",
            "",
            "20<C-e>",
            "Redraw agent-filetree cursor=12 link-broken offset=12 rows=17",
        ),
        (
            "scroll_up",
            "G",
            "<C-y>",
            "Redraw agent-filetree cursor=15 modified.rs offset=11 rows=17",
        ),
        (
            "scroll_up",
            "G",
            "2<C-y>",
            "Redraw agent-filetree cursor=14 link-out offset=10 rows=17",
        ),
        (
            "search",
            "",
            "/",
            "Continue agent-filetree cursor=0 .git offset=0 rows=17",
        ),
        (
            "search",
            "",
            "n",
            "Continue agent-filetree cursor=0 .git offset=0 rows=17",
        ),
        (
            "search",
            "",
            "N",
            "Continue agent-filetree cursor=0 .git offset=0 rows=17",
        ),
    ];

    #[test]
    fn every_binding_changes_the_state_it_documents() {
        for &case @ (_, setup, keys, expected) in CASES {
            let mut app = app();
            app.set_viewport(5);
            if !setup.is_empty() {
                feed(&mut app, setup);
            }

            let flow = feed(&mut app, keys);

            assert_eq!(summary(&app, &flow), expected, "{case:?}");
        }
    }

    #[test]
    fn every_action_has_a_case() {
        for action in actions() {
            for &key in action.default_keys {
                assert!(
                    CASES
                        .iter()
                        .any(|&(name, _, keys, _)| name == action.name && keys == key),
                    "no case for `{}` on `{key}`",
                    action.name
                );
            }
        }
    }

    #[test]
    fn a_remapped_key_moves_and_the_old_one_does_not() {
        let mut app = app_with_config("[keymap]\ndown = [\"<C-n>\"]\n");
        app.set_viewport(5);

        feed(&mut app, "j");
        assert_eq!(app.cursor(), 0);

        feed(&mut app, "<C-n>");
        assert_eq!(app.cursor(), 1);
    }

    #[test]
    fn q_and_ctrl_c_quit() {
        let mut app = app();

        assert_eq!(
            flow_for_input(&mut app, &press(KeyCode::Char('q'), KeyModifiers::NONE)),
            Flow::Quit
        );
        assert_eq!(
            flow_for_input(&mut app, &press(KeyCode::Char('c'), KeyModifiers::CONTROL)),
            Flow::Quit
        );
    }

    #[test]
    fn a_remapped_quit_key_quits_and_the_old_one_does_not() {
        let mut app = app_with_config("[keymap]\nquit = [\"x\"]\n");

        assert_eq!(
            flow_for_input(&mut app, &press(KeyCode::Char('x'), KeyModifiers::NONE)),
            Flow::Quit
        );
        assert_eq!(
            flow_for_input(&mut app, &press(KeyCode::Char('q'), KeyModifiers::NONE)),
            Flow::Continue
        );
    }

    #[test]
    fn resize_redraws() {
        assert_eq!(
            flow_for_input(&mut app(), &Event::Resize(80, 24)),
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

        let mut app = app();

        assert_eq!(
            flow_for_input(&mut app, &press(KeyCode::Char('c'), KeyModifiers::NONE)),
            Flow::Continue
        );
        assert_eq!(flow_for_input(&mut app, &release), Flow::Continue);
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
