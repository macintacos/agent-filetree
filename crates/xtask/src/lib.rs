//! The logic behind the repo's mise tasks: the command line, one module per command, the
//! repo checks, the harnesses `try` drives, and the runners they share.

pub mod checks;
pub mod cli;
pub mod commands;
pub mod git;
pub mod harness;
pub mod plugins;
pub mod step;
