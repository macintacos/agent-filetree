//! Git calls that find the repository from a directory alone.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, bail};

/// Runs `git` in `dir` and returns its stdout.
///
/// Drops every inherited `GIT_*` variable, so a git hook's `GIT_DIR` cannot point git at
/// another repository.
///
/// # Errors
///
/// Fails when git cannot start, exits non-zero, or prints output that is not UTF-8.
pub fn git(dir: &Path, args: &[&str]) -> anyhow::Result<String> {
    let mut command = Command::new("git");
    for (key, _) in std::env::vars_os() {
        if key.as_encoded_bytes().starts_with(b"GIT_") {
            command.env_remove(key);
        }
    }
    let output = command
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("running git {}", args.join(" ")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stderr = stderr.trim();
        let detail = if stderr.is_empty() {
            String::new()
        } else {
            format!(": {stderr}")
        };
        bail!("git {} failed ({}){detail}", args.join(" "), output.status);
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

/// The main checkout of the repository around `dir`, shared by every linked worktree.
///
/// # Errors
///
/// Fails when `dir` is in no git repository or the git common dir has no parent.
pub fn main_checkout(dir: &Path) -> anyhow::Result<PathBuf> {
    let common = git(
        dir,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    let common = Path::new(common.trim_end_matches('\n'));

    common
        .parent()
        .map(Path::to_path_buf)
        .context("the git common dir has no parent")
}
