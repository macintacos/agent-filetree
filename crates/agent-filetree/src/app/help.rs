//! The keys sheet `?` opens: every key action, grouped and paired as `SHEET` words them, or in a
//! review those of `REVIEW_SHEET`. Pressing a key on it runs it, and `/` filters it to one action a
//! row. Also the `[footer]` section, which says whether the footer hints its key. The companion's
//! version tops the sheet, and opens its commit's page.

use agent_filetree::config::Section;
use agent_filetree::keymap::{Action, Fired, Keymap, Pending};
use agent_filetree::launch::Launch;
use agent_filetree::tree::Fs;
use agent_filetree::version::Version;
use crossterm::event::{KeyCode, KeyEvent};
use serde::Deserialize;

use self::Row::{Many, One};
use super::palette::{Lines, List, Pressed};
use super::prompt::{self, Edit, Prompt, Query};
use super::view::View;
use super::{App, FEED_ONLY, Flow, HELP, QUIT, dispatch};

/// `[footer]`: whether the footer shows the help action's key, and the row above it and a peek
/// theirs.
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

/// Rows of the sheet under one heading, or under none when `name` is empty.
struct Group {
    name: &'static str,
    rows: &'static [Row],
}

/// A row of the sheet, naming its actions as `[keymap]` does.
enum Row {
    /// An action, and what it does.
    One(&'static str, &'static str),
    /// What related actions do together, then each with what it does alone, which the filtered
    /// sheet shows without the heading.
    Many(&'static str, &'static [(&'static str, &'static str)]),
}

impl Row {
    fn text(&self) -> &'static str {
        match self {
            One(_, text) | Many(text, _) => text,
        }
    }

    /// Each action's name, and what it does alone.
    fn actions(&self) -> Vec<(&'static str, &'static str)> {
        match self {
            One(name, text) => vec![(name, text)],
            Many(_, actions) => actions.to_vec(),
        }
    }
}

/// The tree's sheet: its groups in order. A new action needs a row here, or in `REVIEW_SHEET` when
/// it works only in a review, which fits the narrowest pane.
const SHEET: &[Group] = &[
    Group {
        name: "",
        rows: &[
            Many("down, up", &[("down", "down"), ("up", "up")]),
            Many(
                "open, back out",
                &[("open", "open, peek, page"), ("close_node", "back out")],
            ),
            One("go_to_agent_file", "the agent's file"),
            Many(
                "files it changed",
                &[
                    ("next_changed", "next changed file"),
                    ("prev_changed", "prior changed file"),
                ],
            ),
            One("send_context", "give to the agent"),
            One("menu", "menu for this row"),
        ],
    },
    Group {
        name: "Look",
        rows: &[
            One("open_page", "the whole page"),
            Many(
                "between changes",
                &[
                    ("next_change", "next change"),
                    ("prev_change", "previous change"),
                ],
            ),
            One("toggle_diff", "diff or whole file"),
            One("toggle_preview", "keep a peek open"),
            One("look", "fullscreen"),
            One("review", "review the branch"),
            One("comment", "comment on it"),
            One("quick_look", "Quick Look"),
        ],
    },
    Group {
        name: "Find",
        rows: &[
            Many("a name", &[("search", "find a name")]),
            Many("inside files", &[("grep", "find inside files")]),
            Many(
                "between matches",
                &[
                    ("search_next", "next match"),
                    ("search_prev", "previous match"),
                ],
            ),
            One("references", "lines it mentioned"),
            One("jump_outside", "edits outside"),
            One("jump", "recent folders"),
            Many(
                "regex, one folder",
                &[
                    ("search_regex", "regex in a search"),
                    ("search_folder", "find in one folder"),
                ],
            ),
        ],
    },
    Group {
        name: "Agent",
        rows: &[
            One("go_to_agent", "go to its pane"),
            One("insert_path", "name in the prompt"),
            One("clear_context", "take context back"),
            Many(
                "follow its folder",
                &[("follow_agent", "the agent's folder")],
            ),
        ],
    },
    Group {
        name: "Activity",
        rows: &[
            Many("show or hide", &[("toggle_feed", "activity on or off")]),
            Many("go in, come out", &[("enter_feed", "go into activity")]),
            One("switch_region", "tree or activity"),
            Many(
                "taller, shorter",
                &[
                    ("feed_taller", "taller activity"),
                    ("feed_shorter", "shorter activity"),
                ],
            ),
            One("inspect", "the call's page"),
            One("hide_outside", "hide edits outside"),
        ],
    },
    Group {
        name: "Move",
        rows: &[
            Many(
                "past this folder",
                &[
                    ("next_sibling", "past this folder"),
                    ("prev_sibling", "back past a folder"),
                ],
            ),
            Many("top, bottom", &[("top", "top"), ("bottom", "bottom")]),
            Many(
                "half a page",
                &[
                    ("half_page_down", "half a page down"),
                    ("half_page_up", "half a page up"),
                ],
            ),
            Many(
                "scroll",
                &[("scroll_down", "scroll down"), ("scroll_up", "scroll up")],
            ),
        ],
    },
    Group {
        name: "Open",
        rows: &[
            One("edit", "edit over window"),
            One("shell", "shell here"),
            One("default_app", "default app"),
            Many(
                "copy path, in full",
                &[
                    ("yank_relative", "copy path"),
                    ("yank_absolute", "copy full path"),
                ],
            ),
        ],
    },
    Group {
        name: "Folders",
        rows: &[
            Many(
                "open, close all",
                &[
                    ("expand_all", "open all folders"),
                    ("collapse_all", "close all folders"),
                ],
            ),
            Many(
                "open, close, flip",
                &[
                    ("fold_open", "open folder"),
                    ("fold_close", "close folder"),
                    ("fold_toggle", "flip folder"),
                ],
            ),
            One("toggle_auto_collapse", "auto-close"),
            One("navigate_up", "root one folder up"),
        ],
    },
    Group {
        name: "Show",
        rows: &[
            Many(
                "by name, git, age",
                &[
                    ("sort_by_name", "sort by name"),
                    ("sort_by_git_status", "sort by git state"),
                    ("sort_by_modified", "sort by age"),
                ],
            ),
            One("toggle_details", "size, lines, age"),
            One("toggle_touched", "all or touched"),
            One("toggle_dotfiles", "dotfiles"),
            One("toggle_gitignored", "gitignored files"),
        ],
    },
    Group {
        name: "Mark",
        rows: &[
            Many(
                "one, start a range",
                &[("mark", "mark this row"), ("mark_range", "start a range")],
            ),
            Many(
                "grow the range",
                &[
                    ("extend_down", "grow range down"),
                    ("extend_up", "grow range up"),
                ],
            ),
            One("clear_marks", "unmark, end search"),
        ],
    },
    Group {
        name: "",
        rows: &[
            One("rebuild", "rebuild this app"),
            Many(
                "these keys, quit",
                &[("help", "these keys"), ("quit", "quit")],
            ),
        ],
    },
];

/// The sheet of a review: every action that does something there.
const REVIEW_SHEET: &[Group] = &[
    Group {
        name: "",
        rows: &[
            Many("line down, up", &[("down", "line down"), ("up", "line up")]),
            Many(
                "between changes",
                &[
                    ("next_change", "next change"),
                    ("prev_change", "previous change"),
                    ("next_sibling", "next change"),
                    ("prev_sibling", "previous change"),
                ],
            ),
            Many(
                "between files",
                &[
                    ("next_changed", "next file"),
                    ("prev_changed", "previous file"),
                ],
            ),
            Many(
                "to diff, to list",
                &[("open", "open, or to diff"), ("close_node", "to the list")],
            ),
            One("switch_region", "list or diff"),
        ],
    },
    Group {
        name: "Comment",
        rows: &[
            One("comment", "on line, selection"),
            One("suggest", "suggest code"),
            Many(
                "select lines",
                &[("mark", "select lines"), ("mark_range", "select lines")],
            ),
            Many(
                "grow the selection",
                &[("extend_down", "select down"), ("extend_up", "select up")],
            ),
            One("comment_on_file", "on the whole file"),
            Many(
                "between comments",
                &[
                    ("next_comment", "next comment"),
                    ("prev_comment", "previous comment"),
                ],
            ),
            One("open_page", "edit, open, close"),
            Many(
                "delete, undo that",
                &[
                    ("delete_comment", "delete a comment"),
                    ("restore_comments", "bring back last"),
                ],
            ),
            One("submit_review", "submit to agent"),
            One("copy_comments", "copy saved ones"),
        ],
    },
    Group {
        name: "File",
        rows: &[
            One("viewed", "viewed, go to next"),
            Many(
                "open, close, flip",
                &[
                    ("fold_open", "open file"),
                    ("fold_close", "close file"),
                    ("fold_toggle", "flip file"),
                ],
            ),
            Many(
                "open, close all",
                &[
                    ("expand_all", "open all files"),
                    ("collapse_all", "close all files"),
                ],
            ),
            One("edit", "edit over window"),
            One("yank_relative", "copy path and line"),
        ],
    },
    Group {
        name: "Find",
        rows: &[
            One("search", "find in the diff"),
            Many(
                "between matches",
                &[
                    ("search_next", "next match"),
                    ("search_prev", "previous match"),
                ],
            ),
            One("search_regex", "regex in a search"),
        ],
    },
    Group {
        name: "Move",
        rows: &[
            Many("top, bottom", &[("top", "top"), ("bottom", "bottom")]),
            Many(
                "half a page",
                &[
                    ("half_page_down", "half a page down"),
                    ("half_page_up", "half a page up"),
                ],
            ),
            Many(
                "scroll",
                &[("scroll_down", "scroll down"), ("scroll_up", "scroll up")],
            ),
        ],
    },
    Group {
        name: "",
        rows: &[
            One("look", "fullscreen"),
            One("go_to_agent", "go to the agent"),
            One("clear_marks", "unselect, end find"),
            One("help", "these keys"),
            Many(
                "leave the review",
                &[("quit", "leave the review"), ("review", "leave the review")],
            ),
        ],
    },
];

/// The names of the actions on `sheet`, in order.
fn names(sheet: &'static [Group]) -> impl Iterator<Item = &'static str> {
    let rows = sheet.iter().flat_map(|group| group.rows);
    rows.flat_map(Row::actions).map(|(name, _)| name)
}

/// The open sheet: its filter, which has focus while the prompt is open, and the view over the
/// lines that match it.
#[derive(Debug)]
pub struct Help {
    /// The version, then every row in its group, with each action's first key.
    grouped: Vec<SheetLine>,
    /// Every action on its own row with all of its keys, and the text the filter searches.
    alone: Vec<(SheetLine, String)>,
    filter: Prompt,
    /// The lines the filter admits.
    lines: Vec<SheetLine>,
    /// The indices in `lines` the cursor can be on.
    stops: Vec<usize>,
    view: View,
}

/// A line of the sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SheetLine {
    Blank,
    Heading(&'static str),
    Version(Version),
    Keys(SheetRow),
}

/// Keys that share a line, and what they do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetRow {
    /// The action `<CR>` runs.
    pub action: &'static Action,
    /// None when nothing is bound.
    pub keys: Vec<SheetKey>,
    pub text: &'static str,
}

/// A key as the sheet writes it, and the action it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetKey {
    pub action: &'static Action,
    pub label: String,
}

impl Help {
    /// The sheet for the tree and what it opens.
    pub(super) fn of_tree(app: &App) -> Self {
        Self::new(SHEET, Labels::of(app), app.version)
    }

    pub(super) fn of_review(app: &App) -> Self {
        Self::new(REVIEW_SHEET, Labels::of(app), app.version)
    }

    /// `sheet` unfiltered, under `version`.
    fn new(sheet: &'static [Group], labels: Labels<'_>, version: Version) -> Self {
        let grouped = grouped(sheet, labels, version);
        let mut view = View::new();
        // Until the first draw says how many lines fit, all do, so the version stays in view.
        view.set_height(grouped.len(), grouped.len());

        let mut help = Self {
            grouped,
            alone: alone(sheet, labels),
            filter: Prompt::default(),
            lines: Vec::new(),
            stops: Vec::new(),
            view,
        };
        help.apply_filter();

        help
    }

    pub fn filter(&self) -> &Prompt {
        &self.filter
    }

    pub fn lines(&self) -> &[SheetLine] {
        &self.lines
    }

    /// The cursor's index into the lines.
    pub fn cursor(&self) -> usize {
        self.view.cursor()
    }

    pub fn offset(&self) -> usize {
        self.view.offset()
    }

    /// The row on the line at `index`, unless that is no action's.
    pub fn row(&self, index: usize) -> Option<&SheetRow> {
        match self.lines.get(index)? {
            SheetLine::Keys(row) => Some(row),
            SheetLine::Blank | SheetLine::Heading(_) | SheetLine::Version(_) => None,
        }
    }

    pub(super) fn list(&mut self) -> List<'_> {
        List::new(&mut self.view, Lines::At(&self.stops, self.lines.len()))
    }

    /// Lists what the filter admits, with the cursor on the first action's row.
    fn apply_filter(&mut self) {
        self.lines = match self.filter.query() {
            Query::Empty => self.grouped.clone(),
            query => self
                .alone
                .iter()
                .filter(|(_, searched)| query.admits(searched))
                .map(|(line, _)| line.clone())
                .collect(),
        };
        let is_stop = |line| matches!(line, &SheetLine::Version(_) | &SheetLine::Keys(_));
        self.stops = (0..self.lines.len())
            .filter(|&index| is_stop(&self.lines[index]))
            .collect();

        let first_action = self
            .stops
            .iter()
            .position(|&index| self.row(index).is_some())
            .unwrap_or(0);
        // By way of the top, to scroll the version into view.
        self.list().move_to_first();
        self.list().move_to_stop(first_action);
    }
}

/// What the sheet writes keys with.
#[derive(Debug, Clone, Copy)]
struct Labels<'a> {
    keymap: &'a Keymap,
    /// What `<CR>` reads as.
    enter: &'a str,
}

impl<'a> Labels<'a> {
    fn of(app: &'a App) -> Self {
        Self {
            keymap: &app.sections.keymap,
            enter: app.glyphs().enter,
        }
    }

    /// The action the keymap registers under `name`, and its keys as the sheet writes them.
    fn keys_of(self, name: &str) -> Option<(&'static Action, Vec<SheetKey>)> {
        let mut bindings = self.keymap.bindings();
        let (action, keys) = bindings.find(|(action, _)| action.name == name)?;
        let keys = keys
            .iter()
            .map(|keys| SheetKey {
                action,
                label: keys.label(self.enter),
            })
            .collect();

        Some((action, keys))
    }
}

/// `sheet` unfiltered: `version`, then its groups with a blank line before each and a heading on each
/// named one.
fn grouped(sheet: &[Group], labels: Labels<'_>, version: Version) -> Vec<SheetLine> {
    let mut lines = vec![SheetLine::Version(version)];
    for group in sheet {
        lines.push(SheetLine::Blank);
        if !group.name.is_empty() {
            lines.push(SheetLine::Heading(group.name));
        }

        lines.extend(group.rows.iter().filter_map(|row| {
            let actions: Vec<_> = row
                .actions()
                .into_iter()
                .filter_map(|(name, _)| labels.keys_of(name))
                .collect();

            Some(SheetLine::Keys(SheetRow {
                action: actions.first()?.0,
                keys: actions
                    .into_iter()
                    .filter_map(|(_, keys)| keys.into_iter().next())
                    .collect(),
                text: row.text(),
            }))
        }));
    }

    lines
}

/// Each action of `sheet` on a row of its own, and what finds it: its keys as the sheet and as the
/// config file write them, its texts and its name.
fn alone(sheet: &[Group], labels: Labels<'_>) -> Vec<(SheetLine, String)> {
    sheet
        .iter()
        .flat_map(|group| group.rows)
        .flat_map(Row::actions)
        .filter_map(|(name, text)| {
            let (action, keys) = labels.keys_of(name)?;
            let searched = keys
                .iter()
                .map(|key| key.label.clone())
                .chain(labels.keymap.keys(action).iter().map(ToString::to_string))
                .chain([text, action.description, action.name].map(str::to_owned))
                .collect::<Vec<_>>()
                .join("\n");

            Some((SheetLine::Keys(SheetRow { action, keys, text }), searched))
        })
        .collect()
}

/// Takes `key` while the sheet is open. `<CR>` runs the row under the cursor; any other key goes
/// to the filter while it has focus, and to the list otherwise.
pub(super) fn type_key(app: &mut App, key: &KeyEvent, fs: &impl Fs) -> Flow {
    let Some(help) = &mut app.help else {
        return Flow::Continue;
    };

    if key.code == KeyCode::Enter {
        let index = help.cursor();
        app.pending = Pending::default();
        app.run_sheet_row(index, fs)
    } else if help.filter.is_open() {
        type_in_filter(help, &app.sections.keymap, key)
    } else {
        type_in_list(app, key, fs)
    }
}

/// Edits the filter, or moves the cursor on a key the filter has no use for; clearing the filter
/// drops its focus too.
fn type_in_filter(help: &mut Help, keymap: &Keymap, key: &KeyEvent) -> Flow {
    match prompt::type_text(&mut help.filter, key) {
        Edit::Changed => {}
        Edit::Cleared => help.filter = Prompt::default(),
        Edit::FolderToggled | Edit::Submitted | Edit::Ignored => {
            let moved = help.list().step(keymap, key);
            return if moved { Flow::Redraw } else { Flow::Continue };
        }
    }
    help.apply_filter();

    Flow::Redraw
}

/// Moves the cursor, focuses the filter or closes the sheet; any other bound key closes it and does
/// what it does without the sheet.
fn type_in_list(app: &mut App, key: &KeyEvent, fs: &impl Fs) -> Flow {
    // The list reads keys as the tree or a review does, where a feed-only action has none.
    let in_feed = FEED_ONLY
        .iter()
        .find(|action| app.can_run(action) && app.sections.keymap.binds_key(action, key));
    if let Some(action) = in_feed
        && app.pending.is_empty()
    {
        return app.run_from_sheet(action, fs);
    }
    let is_reviewing = app.is_reviewing();
    let Some(help) = &mut app.help else {
        return Flow::Continue;
    };

    let keymap = &app.sections.keymap;
    let pressed = if is_reviewing {
        let fire = |pending: &mut Pending| keymap.press_in_review(pending, key);
        help.list().press_by(fire, &mut app.pending, key)
    } else {
        help.list().press(keymap, &mut app.pending, key)
    };
    match pressed {
        Pressed::Moved => {}
        Pressed::Filter => help.filter.open(),
        Pressed::Close => app.help = None,
        Pressed::Fired(fired) => return app.close_sheet_for(&fired, fs),
        Pressed::Ignored => return Flow::Continue,
    }

    Flow::Redraw
}

impl App {
    /// Runs the first action of the sheet's row at `index`, or opens the version's commit there.
    pub(super) fn run_sheet_row(&mut self, index: usize, fs: &impl Fs) -> Flow {
        let line = self.help.as_ref().and_then(|help| help.lines.get(index));
        match line {
            Some(&SheetLine::Version(version)) => self.open_commit(version),
            Some(SheetLine::Keys(row)) => {
                let action = row.action;
                self.run_from_sheet(action, fs)
            }
            Some(SheetLine::Blank | SheetLine::Heading(_)) | None => Flow::Continue,
        }
    }

    /// Closes the sheet and asks for `version`'s commit in a browser, unless the build couldn't tell
    /// which it is.
    fn open_commit(&mut self, version: Version) -> Flow {
        let Some(url) = version.commit_url() else {
            return Flow::Continue;
        };
        self.help = None;
        self.launch = Some(Launch::Link { url });

        Flow::Redraw
    }

    /// Closes the sheet and does what `action`'s key does.
    pub(super) fn run_from_sheet(&mut self, action: &'static Action, fs: &impl Fs) -> Flow {
        let fired = Fired {
            action,
            count: None,
        };

        self.close_sheet_for(&fired, fs)
    }

    /// Closes the sheet and performs `fired` as its key would, except that outside a review `quit`
    /// always quits, and `help` only closes the sheet, because performing it would open a new one.
    /// Does nothing when the action can't run here.
    fn close_sheet_for(&mut self, fired: &Fired, fs: &impl Fs) -> Flow {
        if !self.can_run(fired.action) {
            return Flow::Continue;
        }

        self.help = None;
        let flow = match fired.action {
            a if a == &HELP => Flow::Redraw,
            a if a == &QUIT && !self.is_reviewing() => self.perform(a, None, fs),
            _ => dispatch(self, fired, fs),
        };

        // The sheet left the screen even when the action changed nothing.
        if flow == Flow::Continue {
            Flow::Redraw
        } else {
            flow
        }
    }
}

impl App {
    /// The open keys sheet.
    pub fn help(&self) -> Option<&Help> {
        self.help.as_ref()
    }

    /// Whether `[footer] key_hint` lets the footer show the help key, and the row above it and a
    /// peek theirs.
    pub fn is_key_hint_shown(&self) -> bool {
        self.sections.footer.key_hint
    }

    /// Records how many lines the sheet shows, scrolling so its cursor stays on screen.
    pub fn set_help_viewport(&mut self, rows: usize) {
        if let Some(help) = &mut self.help {
            help.list().set_height(rows);
        }
    }

    /// Whether `<CR>` and a click do something on `line` of the sheet now.
    pub fn can_run_line(&self, line: &SheetLine) -> bool {
        match line {
            SheetLine::Version(version) => version.commit.is_some(),
            SheetLine::Keys(row) => self.can_run(row.action),
            SheetLine::Blank | SheetLine::Heading(_) => false,
        }
    }

    /// Whether the sheet may run `action` now: a prompt's toggles need their prompt, a feed-only
    /// action needs the feed to hold the keys, and a review takes only what its sheet lists.
    pub fn can_run(&self, action: &Action) -> bool {
        if prompt::ACTIONS.contains(&action) {
            return false;
        }
        if self.is_reviewing() {
            return names(REVIEW_SHEET).any(|name| name == action.name);
        }

        self.is_feed_active() || !FEED_ONLY.contains(&action)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    use agent_filetree::launch::Launch;
    use agent_filetree::theme::GlyphSet;
    use agent_filetree::version::Version;

    use super::*;
    use crate::app::actions;
    use crate::app::feed::tests::{app_with, call};
    use crate::app::review::tests::{SPLIT, file, reviewing};
    use crate::app::review::{self, REVIEW_ONLY};
    use crate::app::tests::{app, app_with_config, feed, relative_cursor_path, summary};
    use crate::test_fs;

    /// The cells a row has in the narrowest pane, 28 columns with a margin at each side.
    const ROOM: usize = 26;
    /// The key column, past which longer keys push the text.
    const KEY_COLUMN: usize = 7;

    /// The line of the first action's row, under the version and a blank.
    const FIRST_ACTION: usize = 2;

    /// The names of the first actions on the open sheet's rows, in order.
    fn listed(app: &App) -> Vec<&'static str> {
        let help = app.help().unwrap();
        (0..help.lines().len())
            .filter_map(|index| help.row(index))
            .map(|row| row.action.name)
            .collect()
    }

    /// The first action on the row under the open sheet's cursor.
    fn picked(app: &App) -> &'static str {
        let help = app.help().unwrap();
        help.row(help.cursor()).unwrap().action.name
    }

    /// Opens the sheet, filters it to `name`'s row and presses `<CR>` on it.
    pub(in crate::app) fn run_entry(app: &mut App, name: &str, fs: &impl Fs) -> Flow {
        feed(app, &format!("?/{name}"), fs);
        let row = listed(app).iter().position(|&n| n == name).unwrap();
        feed(app, &format!("{}<CR>", "<Down>".repeat(row)), fs)
    }

    #[test]
    fn every_action_is_on_the_sheet_once() {
        let is_shown_there = |action: &&&Action| !REVIEW_ONLY.contains(*action);
        let mut rows: Vec<&str> = names(SHEET).collect();
        rows.sort_unstable();
        let actions = actions();
        let actions: BTreeSet<&str> = actions
            .iter()
            .filter(is_shown_there)
            .map(|action| action.name)
            .collect();

        assert_eq!(rows, Vec::from_iter(actions));
    }

    #[test]
    fn the_reviews_sheet_has_each_of_its_actions_once() {
        let mut rows: Vec<&str> = names(REVIEW_SHEET).collect();
        let len = rows.len();
        rows.sort_unstable();
        rows.dedup();

        assert_eq!(rows.len(), len);
        for action in REVIEW_ONLY {
            assert!(rows.contains(&action.name), "{}", action.name);
        }
        let known: BTreeSet<&str> = actions().iter().map(|action| action.name).collect();
        assert!(rows.iter().all(|name| known.contains(name)), "{rows:?}");
    }

    #[test]
    fn an_action_that_the_reviews_sheet_leaves_out_does_nothing_there() {
        let mut app = reviewing(vec![file("src/a.rs", "@1 \n one\n+two")], SPLIT);
        let listed: BTreeSet<&str> = names(REVIEW_SHEET).collect();

        for action in actions() {
            if listed.contains(action.name) {
                continue;
            }
            let fired = Fired {
                action,
                count: None,
            };
            let flow = review::perform_open(&mut app, &fired);

            assert_eq!(flow, Flow::Continue, "{}", action.name);
        }
    }

    #[test]
    fn no_row_is_wider_than_the_narrowest_pane() {
        let app = app();
        let labels = Labels {
            enter: GlyphSet::Text.glyphs().enter,
            ..Labels::of(&app)
        };
        let sheets = [SHEET, REVIEW_SHEET].map(|sheet| Help::new(sheet, labels, app.version));
        let rows = sheets
            .iter()
            .flat_map(|help| {
                let alone = help.alone.iter().map(|(line, _)| line);
                help.grouped.iter().chain(alone)
            })
            .filter_map(|line| match line {
                SheetLine::Keys(row) => Some(row),
                SheetLine::Blank | SheetLine::Heading(_) | SheetLine::Version(_) => None,
            });

        for row in rows {
            let keys: Vec<_> = row.keys.iter().map(|key| key.label.as_str()).collect();
            let width = keys.join(" ").len().max(KEY_COLUMN) + 1 + row.text.len();
            assert!(width <= ROOM, "{}: {keys:?}", row.text);
        }
    }

    #[test]
    fn the_move_keys_step_over_headings_and_scroll() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "?", &fs);
        app.set_help_viewport(6);
        assert_eq!(picked(&app), "down");

        for (keys, expected) in [
            ("5j", "menu"),
            ("j", "open_page"),
            ("k", "menu"),
            ("G", "help"),
            ("ggj", "down"),
        ] {
            feed(&mut app, keys, &fs);
            assert_eq!(picked(&app), expected, "{keys}");
        }

        feed(&mut app, "Ggg", &fs);
        let help = app.help().unwrap();
        assert_eq!((help.cursor(), help.offset()), (0, 0));

        let mut app = app_with_config("[keymap]\ndown = [\"<C-t>\"]\n");
        feed(&mut app, "?<C-t>", &fs);
        assert_eq!(picked(&app), "open");
    }

    #[test]
    fn the_filter_gives_each_action_a_row_with_all_its_keys() {
        let fs = test_fs::fixture_fs();
        for (filter, expected) in [
            ("zR", &["expand_all"][..]),
            ("^d", &["half_page_down"]),
            ("<C-d>", &["half_page_down"]),
            ("feed_", &["feed_taller", "feed_shorter"]),
            // Words that only the action's longer description holds.
            ("over the window", &["edit"]),
        ] {
            let mut app = app();
            feed(&mut app, &format!("?/{}", filter.replace('<', "<lt>")), &fs);
            assert_eq!(listed(&app), expected, "{filter}");
        }

        let mut app = app();
        feed(&mut app, "?/quit", &fs);
        let help = app.help().unwrap();
        let keys: Vec<_> = help.row(0).unwrap().keys.iter().map(|k| &k.label).collect();
        assert_eq!(keys, ["q", "^c", "^xd"]);
    }

    #[test]
    fn the_filter_takes_every_letter() {
        let mut app = app();
        feed(&mut app, "?/q?", &test_fs::fixture_fs());
        assert_eq!(app.help().unwrap().filter().text(), "q?");
    }

    #[test]
    fn the_cursor_moves_while_the_filter_has_focus() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "?/", &fs);
        app.set_help_viewport(5);

        for (key, expected) in [
            ("<Down>", "open"),
            ("<C-n>", "go_to_agent_file"),
            ("<Up>", "open"),
            ("<C-p>", "down"),
            ("<C-d>", "go_to_agent_file"),
        ] {
            feed(&mut app, key, &fs);
            assert_eq!(picked(&app), expected, "{key}");
        }
        for (key, cursor) in [("e", 0), ("<Esc>", FIRST_ACTION)] {
            feed(&mut app, key, &fs);
            assert_eq!(app.help().unwrap().cursor(), cursor, "{key}");
        }
    }

    #[test]
    fn escape_clears_the_filter_then_closes() {
        let fs = test_fs::fixture_fs();
        for (typed, cursor, clear) in [
            ("?/o<Down>", 1, "<Esc>"),
            ("?/o<Down>", 1, "<C-c>"),
            ("?/<Down>", FIRST_ACTION + 1, "<BS>"),
        ] {
            let mut app = app();
            feed(&mut app, typed, &fs);
            assert_eq!(app.help().unwrap().cursor(), cursor, "{clear}");

            feed(&mut app, clear, &fs);

            let help = app.help().unwrap();
            let shown = (help.filter().text(), help.cursor(), help.offset());
            assert_eq!(shown, ("", FIRST_ACTION, 0), "{clear}");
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

            assert_eq!(picked(&app), "open", "{pending}");
        }
    }

    #[test]
    fn help_and_quit_close_the_sheet() {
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
    fn a_key_on_the_sheet_closes_it_and_does_what_it_does_without_it() {
        let fs = test_fs::fixture_fs();
        for keys in ["l", "v", "P", "zR", "<Space>", "2}", "g/", "zi"] {
            let mut without = app();
            let flow = feed(&mut without, keys, &fs);
            let expected = summary(&without, &flow);

            let mut app = app();
            feed(&mut app, "?", &fs);
            let flow = feed(&mut app, keys, &fs);

            assert_eq!(summary(&app, &flow), expected, "{keys}");
        }
    }

    #[test]
    fn enter_runs_the_row_under_the_cursor() {
        let fs = test_fs::fixture_fs();

        assert_eq!(feed(&mut app(), "?/quit<CR>", &fs), Flow::Quit);

        let mut app = app();
        feed(&mut app, "?/recent<CR>", &fs);
        assert!(app.jump().is_some());
    }

    #[test]
    fn a_prompts_key_and_an_empty_sheet_cannot_run() {
        let fs = test_fs::fixture_fs();
        for name in ["search_regex", "search_folder"] {
            let mut app = app();
            assert_eq!(run_entry(&mut app, name, &fs), Flow::Continue, "{name}");
            assert!(app.is_help_open(), "{name}");
        }
        for keys in ["?/zzz<CR>", "?<C-r>"] {
            let mut app = app();
            assert_eq!(feed(&mut app, keys, &fs), Flow::Continue, "{keys}");
            assert!(app.is_help_open(), "{keys}");
        }
    }

    #[test]
    fn inspect_runs_only_while_the_feed_holds_the_keys() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(vec![call("1", &["README.md"])]);

        run_entry(&mut app, "inspect", &fs);
        assert!(app.is_help_open());
        assert!(app.inspected().is_none());

        feed(&mut app, "<Esc><Esc><C-w>j?<Space>", &fs);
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
    fn a_row_run_over_the_feed_acts_there() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with(vec![call("1", &["crates/core/lib.rs"])]);
        feed(&mut app, "<C-w>j", &fs);
        run_entry(&mut app, "open", &fs);
        assert_eq!(relative_cursor_path(&app), Path::new("crates/core/lib.rs"));
    }

    #[test]
    fn enter_on_the_version_opens_its_commit_and_closes_the_sheet() {
        let mut app = app();

        feed(&mut app, "?k<CR>", &test_fs::fixture_fs());

        let url = test_fs::VERSION.commit_url().unwrap();
        assert_eq!(app.take_launch(), Some(Launch::Link { url }));
        assert!(!app.is_help_open());
    }

    #[test]
    fn a_version_with_no_known_commit_opens_nothing() {
        let mut app = app();
        app.set_version(Version::default());

        feed(&mut app, "?k<CR>", &test_fs::fixture_fs());

        assert_eq!(app.take_launch(), None);
        assert!(app.is_help_open());
    }

    #[test]
    fn a_count_before_enter_does_not_outlive_the_sheet() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        feed(&mut app, "?5<CR>", &fs);
        assert_eq!(app.cursor(), 1);

        feed(&mut app, "j", &fs);
        assert_eq!(app.cursor(), 2);
    }
}
