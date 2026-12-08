//! Git calls that find the repository from a directory alone.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, bail};

/// Runs `git` in `dir` and returns its stdout.
///
/// Drops the `GIT_DIR`-style variables a git hook exports, so git finds the repository from
/// `dir` rather than from the hook's.
///
/// # Errors
///
/// Fails when git cannot start, exits non-zero, or prints output that is not UTF-8.
pub fn git(dir: &Path, args: &[&str]) -> anyhow::Result<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .output()
        .with_context(|| format!("running git {}", args.join(" ")))?;
    if !output.status.success() {
        bail!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }

    String::from_utf8(output.stdout).context("reading git's output")
}

/// The top-level directory of the git repository around `dir`.
///
/// # Errors
///
/// Fails when `dir` is in no git repository.
pub fn toplevel(dir: &Path) -> anyhow::Result<PathBuf> {
    let top = git(dir, &["rev-parse", "--show-toplevel"])
        .with_context(|| format!("finding the git repository around {}", dir.display()))?;

    Ok(PathBuf::from(top.trim_end_matches('\n')))
}
