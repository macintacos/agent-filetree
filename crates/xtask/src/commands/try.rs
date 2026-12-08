//! `xtask try`: drives a harness's sandbox, turn or TUI.

use std::path::Path;
use std::process::ExitCode;

use crate::cli::{Harness, TryCommand};
use crate::harness::opencode;

/// Runs `command` on `target`.
pub fn run(dir: &Path, target: Harness, command: TryCommand) -> anyhow::Result<ExitCode> {
    match (target, command) {
        (Harness::Opencode, TryCommand::Sandbox { command }) => {
            opencode::sandbox::run(&super::current_root()?, &command)
        }
        (Harness::Opencode, TryCommand::Turn { args }) => opencode::turn::run(&args),
        (Harness::Opencode, TryCommand::Tui { args }) => {
            opencode::tui::run(&super::current_root()?, dir, &args)
        }
    }
}
