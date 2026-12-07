//! Resolves a commit's files: the I/O edge that turns a commit's printed SHA into the paths it
//! changed, so the tree can badge them.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use agent_filetree_core::{Activity, Gap, Phase};

use crate::shell::normalize;

/// Fills each succeeded `commit` Activity's paths with the files `commit_files` lists for its
/// SHA in its location. A commit with no SHA, a failed lookup or an empty list keeps its empty
/// paths and yields a Gap at its time instead, so the tree rescans git.
pub fn resolve(
    mut activity: Vec<Activity>,
    commit_files: impl Fn(&Path, &str) -> io::Result<Vec<PathBuf>>,
) -> (Vec<Activity>, Option<Gap>) {
    let mut gap = None;
    for commit in activity
        .iter_mut()
        .filter(|a| a.phase == Phase::Succeeded && a.git_action.as_deref() == Some("commit"))
    {
        let files = commit
            .commit
            .as_deref()
            .and_then(|sha| commit_files(&commit.location, sha).ok())
            .filter(|files| !files.is_empty());
        match files {
            Some(files) => commit.paths = files,
            None => {
                gap = Some(Gap {
                    agent: commit.agent,
                    from: commit.at,
                    to: commit.at,
                });
            }
        }
    }

    (activity, gap)
}

/// The files `sha` changed, as absolute paths under the repository that contains `dir`.
///
/// # Errors
///
/// When git cannot run, fails, or prints a name that is not UTF-8.
pub fn git_commit_files(dir: &Path, sha: &str) -> io::Result<Vec<PathBuf>> {
    let cdup = git(dir, &["rev-parse", "--show-cdup"])?;
    let root = normalize(&dir.join(cdup.trim_end_matches('\n')));

    let names = git(dir, &["show", "--name-only", "--format=", "-z", sha])?;

    Ok(names
        .split('\0')
        .filter(|name| !name.is_empty())
        .map(|name| root.join(name))
        .collect())
}

/// Runs git in `dir` with `args` and returns its stdout.
fn git(dir: &Path, args: &[&str]) -> io::Result<String> {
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
    if !output.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ));
    }

    String::from_utf8(output.stdout).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}
