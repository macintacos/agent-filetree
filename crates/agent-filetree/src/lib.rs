//! The agent-filetree companion's library: the models its terminal UI renders, the agent
//! adapters that feed them, the theme tokens it draws with, the config and keymap it reads at
//! startup, the watcher that reports outside changes, the launches that open a node outside
//! it, and the recent folders the jump picker offers.

use std::ffi::OsString;
use std::path::PathBuf;

pub mod commits;
pub mod config;
pub mod grep;
pub mod keymap;
pub mod launch;
pub mod opencode;
pub mod preview;
pub mod recent;
pub mod search;
pub mod settings;
pub mod shell;
pub mod theme;
pub mod tree;
pub mod watch;

/// The XDG state base: `$XDG_STATE_HOME` when absolute, else `$HOME/.local/state` when
/// `$HOME` is absolute, else `None`.
#[must_use]
pub fn state_home(xdg_state_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    xdg_state_home
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| {
            home.map(PathBuf::from)
                .filter(|dir| dir.is_absolute())
                .map(|home| home.join(".local/state"))
        })
}
