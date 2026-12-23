//! The `?` palette: every key action in one list, which `/` filters and `<CR>` runs from.
//! Also the `[footer]` section, which says whether the footer hints its key.

use agent_filetree::config::Section;
use agent_filetree::keymap::{Action, Fired, Keymap, Pending};
use agent_filetree::tree::Fs;
use crossterm::event::{KeyCode, KeyEvent};
use serde::Deserialize;

use super::palette::{List, Pressed};
use super::prompt::{self, Edit, Prompt};
use super::view::View;
use super::{App, FEED_ONLY, Flow, HELP, QUIT, dispatch};

/// `[footer]`: whether the footer shows the help action's first key.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct FooterSection {
    pub key_hint: bool,
}

impl Default for FooterSection {
    fn default() -> Self {
        Self { key_hint: true }
    }
}

impl Section for FooterSection {
    const NAME: &'static str = "footer";
}

/// The open `?` palette: every entry, its filter line, which has focus while the prompt is open,
/// and the view over the entries that match it.
#[derive(Debug)]
pub struct Help {
    entries: Vec<Entry>,
    filter: Prompt,
    view: View,
}

/// A key action as the palette lists it.
#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    pub action: &'static Action,
    /// Its keys joined by spaces; empty when it is unbound.
    pub keys: String,
}

impl Help {
    pub(super) fn new(keymap: &Keymap) -> Self {
        Self {
            entries: entries(keymap),
            filter: Prompt::default(),
            view: View::new(),
        }
    }

    pub fn filter(&self) -> &Prompt {
        &self.filter
    }

    /// The cursor's index into the matching entries.
    pub fn cursor(&self) -> usize {
        self.view.cursor()
    }

    pub fn offset(&self) -> usize {
        self.view.offset()
    }

    /// Every entry, before the filter.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The entries that match the filter, in the order the cursor indexes them.
    pub fn matching(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(|entry| self.matches(entry))
    }

    /// The matching entries, as the shared keys move over them.
    fn palette_list(&mut self) -> List<'_> {
        let len = self.matching().count();
        List::new(&mut self.view, len)
    }

    /// Whether the filter is empty, or found in the entry's keys or its description.
    fn matches(&self, entry: &Entry) -> bool {
        let query = self.filter.query();
        query.admits(&entry.keys) || query.admits(entry.action.description)
    }
}

/// Every action `keymap` registers, groups together in first-registration order.
fn entries(keymap: &Keymap) -> Vec<Entry> {
    let mut entries: Vec<Entry> = keymap
        .bindings()
        .map(|(action, keys)| {
            let keys: Vec<String> = keys.iter().map(ToString::to_string).collect();
            Entry {
                action,
                keys: keys.join(" "),
            }
        })
        .collect();

    let mut groups: Vec<&str> = Vec::new();
    for entry in &entries {
        if !groups.contains(&entry.action.group) {
            groups.push(entry.action.group);
        }
    }
    entries.sort_by_key(|entry| groups.iter().position(|&group| group == entry.action.group));

    entries
}

/// Takes `key` while the palette is open. `<CR>` runs the entry under the cursor; any other key
/// goes to the filter while it has focus, and to the list otherwise.
pub(super) fn type_key(app: &mut App, key: &KeyEvent, fs: &impl Fs) -> Flow {
    let Some(help) = &mut app.help else {
        return Flow::Continue;
    };

    if key.code == KeyCode::Enter {
        run_picked(app, fs)
    } else if help.filter.is_open() {
        type_in_filter(help, &app.sections.keymap, key)
    } else {
        type_in_list(app, key)
    }
}

/// Edits the filter, or moves the cursor on a key the filter has no use for; clearing the filter
/// drops its focus too.
fn type_in_filter(help: &mut Help, keymap: &Keymap, key: &KeyEvent) -> Flow {
    match prompt::type_text(&mut help.filter, key) {
        Edit::Changed => {}
        Edit::Cleared => help.filter = Prompt::default(),
        Edit::FolderToggled | Edit::Submitted | Edit::Ignored => {
            let moved = help.palette_list().step(keymap, key);
            return if moved { Flow::Redraw } else { Flow::Continue };
        }
    }
    help.palette_list().move_to_first();

    Flow::Redraw
}

/// Moves the cursor, focuses the filter or closes the palette; every other action does nothing,
/// because only `<CR>` runs an entry.
fn type_in_list(app: &mut App, key: &KeyEvent) -> Flow {
    let Some(help) = &mut app.help else {
        return Flow::Continue;
    };

    match help
        .palette_list()
        .press(&app.sections.keymap, &mut app.pending, key)
    {
        Pressed::Moved => {}
        Pressed::Filter => help.filter.open(),
        Pressed::Close => app.help = None,
        Pressed::Fired(_) | Pressed::Ignored => return Flow::Continue,
    }

    Flow::Redraw
}

/// Closes the palette and performs the entry under its cursor as its key would, except that
/// `quit` always quits and `help` only closes the palette, because performing it would open a new
/// one; when no entry matches or the entry can't run here, only drops a count or a half-typed
/// chord.
fn run_picked(app: &mut App, fs: &impl Fs) -> Flow {
    app.pending = Pending::default();

    let Some(action) = app.picked().filter(|action| app.can_run(action)) else {
        return Flow::Continue;
    };

    app.help = None;
    let flow = match action {
        a if a == &HELP => Flow::Redraw,
        a if a == &QUIT => app.perform(action, None, fs),
        _ => {
            let fired = Fired {
                action,
                count: None,
            };
            dispatch(app, &fired, fs)
        }
    };

    // The palette left the screen even when the action changed nothing.
    if flow == Flow::Continue {
        Flow::Redraw
    } else {
        flow
    }
}

impl App {
    /// The open `?` palette.
    pub fn help(&self) -> Option<&Help> {
        self.help.as_ref()
    }

    /// Whether `[footer] key_hint` lets the footer show the help key.
    pub fn is_key_hint_shown(&self) -> bool {
        self.sections.footer.key_hint
    }

    /// Records how many entries the palette shows, scrolling so its cursor stays on screen.
    pub fn set_help_viewport(&mut self, rows: usize) {
        if let Some(help) = &mut self.help {
            help.palette_list().set_height(rows);
        }
    }

    /// Whether the palette may run `action` now: a prompt's toggles need their prompt, and a
    /// feed-only action needs the feed to hold the keys.
    pub fn can_run(&self, action: &Action) -> bool {
        !prompt::ACTIONS.contains(&action)
            && (self.is_feed_active() || !FEED_ONLY.contains(&action))
    }

    /// The action under the palette's cursor; `None` when no entry matches.
    fn picked(&self) -> Option<&'static Action> {
        let help = self.help.as_ref()?;
        help.matching().nth(help.cursor()).map(|entry| entry.action)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::path::Path;

    use agent_filetree::config::Config;

    use super::*;
    use crate::app::feed::tests::{app_with, call};
    use crate::app::tests::{app, app_with_config, feed, relative_cursor_path, summary};
    use crate::app::{FEED_ONLY, actions};
    use crate::test_fs;

    /// The names of the entries that match the open palette's filter, in order.
    fn listed(app: &App) -> Vec<&'static str> {
        let help = app.help().unwrap();
        help.matching().map(|entry| entry.action.name).collect()
    }

    /// The open palette's cursor and offset.
    fn cursor_and_offset(app: &App) -> (usize, usize) {
        let help = app.help().unwrap();
        (help.cursor(), help.offset())
    }

    /// Opens the palette, puts its cursor on `name`'s entry and presses `<CR>`.
    pub(in crate::app) fn run_entry(app: &mut App, name: &str, fs: &impl Fs) -> Flow {
        feed(app, "?", fs);
        let row = listed(app).iter().position(|&n| n == name).unwrap() + 1;
        feed(app, &format!("{row}G<CR>"), fs)
    }

    #[test]
    fn an_action_added_to_the_keymap_appears_under_its_group() {
        const SIDEWAYS: Action = Action {
            name: "sideways",
            default_keys: &["<C-t>", "gs"],
            group: "Move",
            description: "move sideways",
        };
        let mut registered = actions();
        registered.push(&SIDEWAYS);
        let keymap = Keymap::load(&mut Config::new(""), &registered, FEED_ONLY).unwrap();

        let entries = entries(&keymap);

        assert_eq!(entries.len(), registered.len());
        for action in registered {
            let count = entries.iter().filter(|e| e.action == action).count();
            assert_eq!(count, 1, "{}", action.name);
        }
        let last_moves: Vec<_> = entries[9..12].iter().map(|e| e.action.name).collect();
        assert_eq!(last_moves, ["prev_sibling", "sideways", "close_node"]);
        assert_eq!(entries[10].keys, "<C-t> gs");
    }

    #[test]
    fn the_move_keys_move_and_scroll_a_list_taller_than_the_pane() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "?", &fs);
        app.set_help_viewport(5);
        let last = actions().len() - 1;

        for (keys, expected) in [
            ("<C-d>", (2, 2)),
            ("<C-d>", (4, 4)),
            ("<C-u>", (2, 2)),
            ("10j", (12, 8)),
            ("G", (last, last - 4)),
            ("gg", (0, 0)),
        ] {
            feed(&mut app, keys, &fs);
            assert_eq!(cursor_and_offset(&app), expected, "{keys}");
        }

        let mut app = app_with_config("[keymap]\ndown = [\"<C-t>\"]\n");
        feed(&mut app, "?<C-t>j", &fs);
        assert_eq!(cursor_and_offset(&app).0, 1);
    }

    #[test]
    fn the_filter_matches_keys_or_descriptions_and_takes_q_and_question_mark() {
        let fs = test_fs::fixture_fs();
        for (filter, expected) in [
            ("zR", &["expand_all"][..]),
            ("quick", &["quick_look"]),
            // A group's name, which no key or description holds.
            ("general", &[]),
        ] {
            let mut app = app();
            feed(&mut app, &format!("?/{filter}"), &fs);
            assert_eq!(listed(&app), expected, "{filter}");
        }

        let mut app = app();
        feed(&mut app, "?/q?", &fs);
        assert_eq!(app.help().unwrap().filter().text(), "q?");
    }

    #[test]
    fn the_cursor_moves_while_the_filter_has_focus() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "?/", &fs);
        app.set_help_viewport(5);

        for (key, cursor) in [
            ("<Down>", 1),
            ("<C-n>", 2),
            ("<Up>", 1),
            ("<C-p>", 0),
            ("<C-d>", 2),
            ("e", 0),
            ("<Esc>", 0),
            ("<Down>", 1),
        ] {
            feed(&mut app, key, &fs);
            assert_eq!(cursor_and_offset(&app).0, cursor, "{key}");
        }
    }

    #[test]
    fn escape_clears_the_filter_then_closes() {
        let fs = test_fs::fixture_fs();
        for (typed, clear) in [
            ("?/o<Down>", "<Esc>"),
            ("?/o<Down>", "<C-c>"),
            ("?/<Down>", "<BS>"),
        ] {
            let mut app = app();
            feed(&mut app, typed, &fs);
            assert_eq!(cursor_and_offset(&app).0, 1, "{clear}");

            feed(&mut app, clear, &fs);

            let help = app.help().unwrap();
            assert_eq!((help.filter().text(), help.cursor()), ("", 0), "{clear}");
            assert!(!help.filter().is_open(), "{clear}");

            assert_eq!(feed(&mut app, "<Esc>", &fs), Flow::Redraw, "{clear}");
            assert!(!app.is_help_open(), "{clear}");
        }
    }

    #[test]
    fn escape_after_a_count_or_a_half_typed_chord_only_cancels_it() {
        let fs = test_fs::fixture_fs();
        for pending in ["5", "g"] {
            let mut app = app();

            feed(&mut app, &format!("?{pending}<Esc>j"), &fs);

            assert_eq!(cursor_and_offset(&app).0, 1, "{pending}");
        }
    }

    #[test]
    fn help_and_quit_close_the_list() {
        let fs = test_fs::fixture_fs();
        for keys in ["?", "q", "<C-c>", "<C-x>d"] {
            let mut app = app();
            feed(&mut app, "?", &fs);

            assert_eq!(feed(&mut app, keys, &fs), Flow::Redraw, "{keys}");

            assert!(!app.is_help_open(), "{keys}");
            assert!(!app.quit_by_user(), "{keys}");
        }
    }

    #[test]
    fn other_keys_do_nothing_in_the_list() {
        let fs = test_fs::fixture_fs();
        for keys in ["l", "v", "P", "zR", "<Space>"] {
            let mut app = app();
            feed(&mut app, "?", &fs);
            let before = summary(&app, &Flow::Continue);

            let flow = feed(&mut app, keys, &fs);

            assert_eq!(summary(&app, &flow), before, "{keys}");
            assert_eq!(cursor_and_offset(&app), (0, 0), "{keys}");
        }
    }

    #[test]
    fn enter_runs_the_match_under_the_cursor() {
        let fs = test_fs::fixture_fs();

        assert_eq!(feed(&mut app(), "?/quit<CR>", &fs), Flow::Quit);

        let mut app = app();
        feed(&mut app, "?/fold<Down><CR>", &fs);
        assert!(app.jump().is_some());
    }

    #[test]
    fn a_prompt_only_entry_and_an_empty_list_cannot_run() {
        let fs = test_fs::fixture_fs();
        for name in ["search_regex", "search_folder"] {
            let mut app = app();
            assert_eq!(run_entry(&mut app, name, &fs), Flow::Continue, "{name}");
            assert!(app.is_help_open(), "{name}");

            let row = cursor_and_offset(&app).0;
            feed(&mut app, "g<CR>g", &fs);
            assert_eq!(cursor_and_offset(&app).0, row, "{name}");
            feed(&mut app, "5<CR>k", &fs);
            assert_eq!(cursor_and_offset(&app).0, row - 1, "{name}");
        }

        let mut app = app();
        assert_eq!(feed(&mut app, "?/zzz<CR>", &fs), Flow::Continue);
        assert!(app.is_help_open());
    }

    #[test]
    fn inspect_runs_only_while_the_feed_holds_the_keys() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(vec![call("1", &["README.md"])]);

        run_entry(&mut app, "inspect", &fs);
        assert!(app.is_help_open());
        assert!(app.inspected().is_none());

        feed(&mut app, "<Esc><C-w>j", &fs);
        run_entry(&mut app, "inspect", &fs);
        assert!(!app.is_help_open());
        assert!(app.inspected().is_some());
    }

    #[test]
    fn quit_run_over_the_feed_quits() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "<C-w>j", &fs);

        assert_eq!(run_entry(&mut app, "quit", &fs), Flow::Quit);
        assert!(app.quit_by_user());
    }

    #[test]
    fn an_entry_run_over_the_feed_acts_there() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(vec![call("1", &["crates/core/lib.rs"])]);
        feed(&mut app, "<C-w>j", &fs);
        run_entry(&mut app, "open", &fs);
        assert_eq!(relative_cursor_path(&app), Path::new("crates/core/lib.rs"));
    }

    #[test]
    fn a_count_typed_in_the_palette_does_not_outlive_it() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        feed(&mut app, "?5<CR>", &fs);
        assert_eq!(app.cursor(), 1);

        feed(&mut app, "j", &fs);
        assert_eq!(app.cursor(), 2);
    }
}
