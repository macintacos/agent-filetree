//! The command a subcommand runs, and the runner they share.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::Context;

/// One command, run in `dir`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub program: &'static str,
    pub args: &'static [&'static str],
    pub dir: PathBuf,
}

impl Step {
    #[must_use]
    pub fn new(program: &'static str, args: &'static [&'static str], dir: &Path) -> Self {
        Self {
            program,
            args,
            dir: dir.to_path_buf(),
        }
    }
}

/// Runs `steps` in order with inherited stdio, stopping at the first that fails and
/// returning its exit code (1 when a signal killed it).
///
/// # Errors
///
/// Fails when a step cannot start.
pub fn run(steps: &[Step]) -> anyhow::Result<ExitCode> {
    for step in steps {
        let status = std::process::Command::new(step.program)
            .args(step.args)
            .current_dir(&step.dir)
            .status()
            .with_context(|| format!("running {} {}", step.program, step.args.join(" ")))?;
        if !status.success() {
            return Ok(status
                .code()
                .and_then(|code| u8::try_from(code).ok())
                .map_or(ExitCode::FAILURE, ExitCode::from));
        }
    }

    Ok(ExitCode::SUCCESS)
}
