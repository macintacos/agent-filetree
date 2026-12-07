//! The agent-filetree companion's library: the models its terminal UI renders, the agent
//! adapters that feed them, the theme tokens it draws with, the config and keymap it reads at
//! startup, the watcher that reports outside changes, and the launches that open a node
//! outside it.

pub mod commits;
pub mod config;
pub mod grep;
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
