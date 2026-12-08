//! The logic behind the repo's mise tasks: the command line, one module per subcommand, and
//! the modules they share.

pub mod cli;
pub mod docs_gate;
pub mod docs_map;
pub mod format;
pub mod git;
pub mod install;
pub mod lint;
pub mod opencode;
pub mod opencode_sandbox;
pub mod opencode_test;
pub mod opencode_turn;
pub mod plugins;
pub mod scrub;
pub mod setup;
pub mod step;
pub mod test;
pub mod r#try;
