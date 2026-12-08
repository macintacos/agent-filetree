//! One module per command, and [`run`], which dispatches a parsed command to it.

pub mod docs_gate;
pub mod format;
mod install;
pub mod lint;
mod preflight;
mod setup;
pub mod test;
mod r#try;

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Context;

use crate::cli::Command;
use crate::git;
use crate::harness::opencode;

/// Runs `command`, and returns its label for error messages with its result.
pub fn run(command: Command) -> (&'static str, anyhow::Result<ExitCode>) {
    match command {
        Command::DocsGate => ("xtask", docs_gate::run()),
        Command::Format => ("format", current_root().and_then(|root| format::run(&root))),
        Command::Install => (
            "install",
            current_root().and_then(|root| install::run(&root)),
        ),
        Command::Lint => ("lint", current_root().and_then(|root| lint::run(&root))),
        Command::OpencodeChecks => (
            "test opencode",
            current_root().and_then(|root| opencode::live_test::run_checks(&root)),
        ),
        Command::Preflight => (
            "preflight",
            current_root().and_then(|root| preflight::run(&root)),
        ),
        Command::Setup => ("setup", current_root().and_then(|root| setup::run(&root))),
        Command::Test { targets } => (
            "xtask",
            current_root().and_then(|root| test::run(&root, &targets)),
        ),
        Command::Try {
            dir,
            target,
            command,
        } => r#try::run(&dir, target, command),
    }
}

/// The root of the git repository containing the directory cargo ran in, wherever in it
/// that was.
fn current_root() -> anyhow::Result<PathBuf> {
    let dir = env::current_dir().context("reading the working directory")?;
    git::toplevel(&dir)
}
