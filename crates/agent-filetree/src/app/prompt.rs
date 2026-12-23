//! The vim-cmdline-style prompt that the searches and the `?` palette's and jump picker's filters
//! share.

use std::path::{Path, PathBuf};

use agent_filetree::keymap::{Action, Keymap};
use agent_filetree::search::{Matcher, Syntax};
use agent_filetree::tree::Kind;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{App, Flow};

pub(super) const SEARCH_REGEX: Action = Action {
    name: "search_regex",
    default_keys: &["<C-r>"],
    group: "Search",
    description: "in / and g/: toggle regex",
};
pub(super) const SEARCH_FOLDER: Action = Action {
    name: "search_folder",
    default_keys: &["<C-f>"],
    group: "Search",
    description: "in / and g/: only this folder",
};
/// The key actions this module declares; the prompts apply them in [`edit`].
pub(super) const ACTIONS: &[&Action] = &[&SEARCH_REGEX, &SEARCH_FOLDER];

/// Swallows the prompt's toggles pressed outside a prompt.
pub(super) fn perform(action: &Action) -> Option<Flow> {
    ACTIONS.contains(&action).then_some(Flow::Continue)
}

/// A vim-cmdline-style prompt: its text, how the text is read, the folder it limits a search
/// to, and the text compiled.
#[derive(Debug, Default)]
pub struct Prompt {
    open: bool,
    text: String,
    syntax: Syntax,
    /// Absolute.
    folder: Option<PathBuf>,
    /// Kept in step with `text` and `syntax` by [`edit`] and [`type_text`].
    query: Query,
}

/// A prompt's text, compiled.
#[derive(Debug, Default)]
pub enum Query {
    #[default]
    Empty,
    /// A regex that does not compile.
    Invalid,
    Valid(Matcher),
}

impl Query {
    fn new(text: &str, syntax: Syntax) -> Query {
        if text.is_empty() {
            return Query::Empty;
        }
        Matcher::new(text, syntax).map_or(Query::Invalid, Query::Valid)
    }

    /// Whether `text` passes: all text passes an empty query, none an invalid one.
    pub fn admits(&self, text: &str) -> bool {
        match self {
            Query::Empty => true,
            Query::Invalid => false,
            Query::Valid(matcher) => matcher.is_match(text),
        }
    }
}

impl Prompt {
    pub fn query(&self) -> &Query {
        &self.query
    }

    pub(super) fn toggle_folder(&mut self, folder: Option<PathBuf>) {
        self.folder = match self.folder {
            Some(_) => None,
            None => folder,
        };
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn syntax(&self) -> Syntax {
        self.syntax
    }

    pub fn folder(&self) -> Option<&Path> {
        self.folder.as_deref()
    }

    pub(super) fn open(&mut self) {
        self.open = true;
    }

    pub(super) fn close(&mut self) {
        self.open = false;
    }
}

/// What one key did to the prompt.
#[derive(Debug)]
pub(super) enum Edit {
    Changed,
    /// The folder toggle was pressed; the caller runs [`Prompt::toggle_folder`].
    FolderToggled,
    Submitted,
    Cleared,
    Ignored,
}

/// Applies `key` to `prompt`: the toggles first (through the keymap), then [`type_text`].
pub(super) fn edit(prompt: &mut Prompt, key: &KeyEvent, keymap: &Keymap) -> Edit {
    if keymap.binds_key(&SEARCH_FOLDER, key) {
        return Edit::FolderToggled;
    }
    if keymap.binds_key(&SEARCH_REGEX, key) {
        prompt.syntax = match prompt.syntax {
            Syntax::Literal => Syntax::Regex,
            Syntax::Regex => Syntax::Literal,
        };
        prompt.query = Query::new(&prompt.text, prompt.syntax);
        return Edit::Changed;
    }

    type_text(prompt, key)
}

/// Applies `key` to `prompt` by the fixed cmdline keys alone, without the toggles: a typed
/// character or `<BS>` changes the text, `<BS>` on empty text, `<Esc>` and `<C-c>` clear,
/// `<CR>` submits. Submitted and Cleared leave the prompt as it is; the caller decides what
/// they mean.
pub(super) fn type_text(prompt: &mut Prompt, key: &KeyEvent) -> Edit {
    let typed = !key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
    match key.code {
        KeyCode::Esc => return Edit::Cleared,
        KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            return Edit::Cleared;
        }
        KeyCode::Backspace if prompt.text.is_empty() => return Edit::Cleared,
        KeyCode::Backspace => {
            prompt.text.pop();
        }
        KeyCode::Enter => return Edit::Submitted,
        KeyCode::Char(c) if typed => prompt.text.push(c),
        _ => return Edit::Ignored,
    }
    prompt.query = Query::new(&prompt.text, prompt.syntax);

    Edit::Changed
}

impl App {
    /// The folder under the cursor, or the cursor file's folder; `None` at the root.
    pub(super) fn folder_under_cursor(&self) -> Option<PathBuf> {
        let id = self.cursor_node()?;
        let folder = if *self.tree.node(id).kind() == Kind::Dir {
            Some(id)
        } else {
            self.tree.parent(id)
        }?;
        self.tree.parent(folder).map(|_| self.tree.path(folder))
    }
}
