//! One module per command, and [`run`], which dispatches a parsed command to it.

mod build;
pub mod docs_gate;
mod format;
mod lint;
mod preflight;
mod release;
mod release_notes;
mod setup;
pub mod test;
mod r#try;

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::Context;

use crate::cli::Command;
use crate::git;
use crate::harness::opencode;

/// Runs `command`.
///
/// # Errors
///
/// Fails when the command cannot run; [`Command::label`] names it in the message.
pub fn run(command: Command) -> anyhow::Result<ExitCode> {
    match command {
        Command::Build => build::run(&current_root()?),
        Command::DocsGate => docs_gate::run(),
        Command::Format => format::run(&current_root()?),
        Command::Lint => lint::run(&current_root()?),
        Command::OpencodeChecks => opencode::live_test::run_checks(&current_root()?),
        Command::Preflight => preflight::run(&current_root()?),
        Command::Release {
            tag,
            interval,
            limit,
        } => {
            let wait = release::Wait {
                interval: Duration::from_secs(interval),
                limit: Duration::from_secs(limit),
            };
            release::run(&current_root()?, &tag, wait)
        }
        Command::ReleaseNotes { tag } => release_notes::run(&current_root()?, tag.as_deref()),
        Command::Setup => setup::run(&current_root()?),
        Command::Test { targets } => test::run(&current_root()?, &targets),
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
