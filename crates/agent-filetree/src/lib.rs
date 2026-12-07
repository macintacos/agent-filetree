//! The agent-filetree companion's library: the models its terminal UI renders, the agent
//! adapters that feed them, the theme tokens it draws with, the config and keymap it reads at
//! startup, and the watcher that reports outside changes.

pub mod commits;
pub mod config;
pub mod keymap;
pub mod launch;
pub mod opencode;
pub mod preview;
pub mod search;
pub mod settings;
pub mod shell;
pub mod theme;
pub mod tree;
pub mod watch;
