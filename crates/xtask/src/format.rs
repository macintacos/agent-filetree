//! `xtask format`: format all files, formatters only.

use std::path::Path;
use std::process::ExitCode;

use crate::step::{self, Step};

/// Runs `hk fix --all --no-stage` in `root`.
///
/// # Errors
///
/// Fails when hk cannot start.
pub fn run(root: &Path) -> anyhow::Result<ExitCode> {
    step::run(&[Step::new("hk", &["fix", "--all", "--no-stage"], root)])
}
