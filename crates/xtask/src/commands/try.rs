//! `xtask try`: drives a harness's sandbox, turn or TUI.

use std::path::Path;
use std::process::ExitCode;

use crate::cli::{Harness, TryCommand};
use crate::harness::{claude, opencode};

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
        (Harness::Claude, TryCommand::Tui { args }) => {
            claude::tui::run(&super::current_root()?, dir, &args)
        }
        (Harness::Claude, TryCommand::Sandbox { .. } | TryCommand::Turn { .. }) => {
            anyhow::bail!("only try tui supports -t claude")
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::run;
    use crate::cli::{Harness, TryCommand};

    #[test]
    fn claude_supports_only_tui() {
        for command in [
            TryCommand::Sandbox { command: vec![] },
            TryCommand::Turn { args: vec![] },
        ] {
            let err = run(Path::new("/d"), Harness::Claude, command).unwrap_err();
            assert_eq!(err.to_string(), "only try tui supports -t claude");
        }
    }
}
