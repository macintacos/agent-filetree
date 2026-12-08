//! `xtask try`: drives a harness's sandbox, turn or TUI.

use std::path::Path;
use std::process::ExitCode;

use crate::cli::{Harness, TryCommand};
use crate::harness::opencode;

/// Runs `command` on `target`, and returns its label for error messages with its result.
pub fn run(
    dir: &Path,
    target: Harness,
    command: TryCommand,
) -> (&'static str, anyhow::Result<ExitCode>) {
    match (target, command) {
        (Harness::Opencode, TryCommand::Sandbox { command }) => (
            "try sandbox",
            super::current_root().and_then(|root| opencode::sandbox::run(&root, &command)),
        ),
        (Harness::Opencode, TryCommand::Turn { args }) => ("try turn", opencode::turn::run(&args)),
        (Harness::Opencode, TryCommand::Tui { args }) => (
            "try tui",
            super::current_root().and_then(|root| opencode::tui::run(&root, dir, &args)),
        ),
    }
}
