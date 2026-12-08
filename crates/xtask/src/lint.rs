//! `xtask lint`: check formatting and lint rules, read-only.

use std::path::Path;
use std::process::ExitCode;

use crate::step::{self, Step};

/// Runs `hk check --all` in `root`.
///
/// # Errors
///
/// Fails when hk cannot start.
pub fn run(root: &Path) -> anyhow::Result<ExitCode> {
    step::run(&[Step::new("hk", &["check", "--all"], root)])
}
