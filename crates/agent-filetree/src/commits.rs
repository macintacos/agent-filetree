//! Resolves a commit's files: the I/O edge that turns a commit's printed SHA into the paths it
//! changed, so the tree can badge them, and runs git for the crate with inherited `GIT_*`
//! variables removed.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use agent_filetree_core::{Activity, Gap, GitAction, Phase};

use crate::shell::normalize;

/// Fills each succeeded `commit` Activity's paths with the files `commit_files` lists for its
/// SHA in its location. A commit with no SHA, a failed lookup or an empty list keeps its empty
/// paths; the batch then yields one Gap spanning those commits, so the tree rescans git.
pub fn resolve(
    activity: &mut [Activity],
    mut commit_files: impl FnMut(&Path, &str) -> anyhow::Result<Vec<PathBuf>>,
) -> Option<Gap> {
    let mut gap: Option<Gap> = None;
    for commit in activity
        .iter_mut()
        .filter(|a| a.phase == Phase::Succeeded && a.git_action == Some(GitAction::Commit))
    {
        let files = match commit
            .commit
            .as_deref()
            .map(|sha| commit_files(&commit.location, sha))
        {
            Some(Ok(files)) if !files.is_empty() => Some(files),
            Some(Err(error)) => {
                tracing::warn!(
                    location = %commit.location.display(),
                    error = format!("{error:#}"),
                    "reading a commit's files failed"
                );
                None
            }
            _ => None,
        };
        match files {
            Some(files) => commit.paths = files,
            None => {
                gap = Some(gap.map_or(
                    Gap {
                        agent: commit.agent,
                        from: commit.at,
                        to: commit.at,
                    },
                    |g| Gap {
                        from: g.from.min(commit.at),
                        to: g.to.max(commit.at),
                        ..g
                    },
                ));
            }
        }
    }

    gap
}

/// The files `sha` changed, as absolute paths under the repository that contains `dir`.
///
/// # Errors
///
/// When git cannot run, fails, or prints a name that is not UTF-8.
pub fn git_commit_files(dir: &Path, sha: &str) -> anyhow::Result<Vec<PathBuf>> {
    // --show-toplevel would canonicalize (/private/var/…); --show-cdup
    // keeps the agent's spelling of dir.
    let cdup = git(dir, &["rev-parse", "--show-cdup"])?;
    let root = normalize(&dir.join(cdup.trim_end_matches('\n')));

    // Plumbing: porcelain show honours diff.relative and would list only dir's files.
    let names = git(
        dir,
        &[
            "diff-tree",
            "-r",
            "--root",
            "--no-commit-id",
            "--name-only",
            "-z",
            "--end-of-options",
            sha,
        ],
    )?;

    Ok(names
        .split('\0')
        .filter(|name| !name.is_empty())
        .map(|name| root.join(name))
        .collect())
}

fn git(dir: &Path, args: &[&str]) -> anyhow::Result<String> {
    Ok(String::from_utf8(run_git(dir, args)?)?)
}

/// Runs git in `dir` with every inherited `GIT_*` variable removed and returns its stdout.
///
/// # Errors
///
/// When git cannot run or exits unsuccessfully.
pub fn run_git(dir: &Path, args: &[&str]) -> anyhow::Result<Vec<u8>> {
    let mut command = Command::new("git");
    // A hook-exported GIT_DIR would point git at another repository.
    for (key, _) in std::env::vars_os() {
        if key.as_encoded_bytes().starts_with(b"GIT_") {
            command.env_remove(key);
        }
    }

    let output = command
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .output()?;
    anyhow::ensure!(
        output.status.success(),
        "git {} in {}: {}",
        args.join(" "),
        dir.display(),
        String::from_utf8_lossy(&output.stderr).trim()
    );

    Ok(output.stdout)
}
