//! The vim-cmdline-style prompt the searches share.

use std::path::{Path, PathBuf};

use agent_filetree::keymap::{Action, Keymap};
use agent_filetree::search::Syntax;
use agent_filetree::tree::Kind;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::App;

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

/// A vim-cmdline-style prompt: its text, how the text is read, and the folder it limits a
/// search to.
#[derive(Debug, Default)]
pub struct Prompt {
    open: bool,
    text: String,
    syntax: Syntax,
    /// Absolute.
    folder: Option<PathBuf>,
}

impl Prompt {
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
pub(super) enum Edit {
    Changed,
    Submitted,
    Cleared,
    Ignored,
}

/// The toggles first (through the keymap), then the fixed cmdline keys: a typed character or
/// `<BS>` changes the text, `<BS>` on empty text, `<Esc>` and `<C-c>` clear, `<CR>` submits.
/// `folder` is what the folder toggle limits the search to. Submitted and Cleared leave the
/// prompt as it is; the caller decides what they mean.
pub(super) fn edit(
    prompt: &mut Prompt,
    key: &KeyEvent,
    keymap: &Keymap,
    folder: Option<PathBuf>,
) -> Edit {
    if keymap.binds_key(&SEARCH_REGEX, key) {
        prompt.syntax = match prompt.syntax {
            Syntax::Literal => Syntax::Regex,
            Syntax::Regex => Syntax::Literal,
        };
        return Edit::Changed;
    }
    if keymap.binds_key(&SEARCH_FOLDER, key) {
        prompt.folder = match prompt.folder {
            Some(_) => None,
            None => folder,
        };
        return Edit::Changed;
    }

    let typed = !key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
    match key.code {
        KeyCode::Esc => Edit::Cleared,
        KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => Edit::Cleared,
        KeyCode::Backspace if prompt.text.is_empty() => Edit::Cleared,
        KeyCode::Backspace => {
            prompt.text.pop();
            Edit::Changed
        }
        KeyCode::Enter => Edit::Submitted,
        KeyCode::Char(c) if typed => {
            prompt.text.push(c);
            Edit::Changed
        }
        _ => Edit::Ignored,
    }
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
