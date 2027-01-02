//! Reading a path's git diff, as the [`Patch`] a preview draws.

use std::fs;
use std::path::Path;

use super::highlight::Highlighter;
use super::patch::Patch;
use super::{Content, DiffGroups};
use crate::git_diff::{self, Body, Change, DiffScope, FileDiff, RepoDiff};
use crate::git_status::GitRunner;

/// What diffs are read with.
#[derive(Debug, Clone, Copy)]
pub struct DiffConfig {
    /// `commits::run_git` outside tests.
    pub git: GitRunner,
    /// The order of a folder's files.
    pub groups: DiffGroups,
}

/// The diff of `scope`, highlighted; `None` once `stop` returns true.
#[must_use]
pub fn load_diff(
    scope: DiffScope<'_>,
    git: GitRunner,
    highlighter: &Highlighter,
    stop: &dyn Fn() -> bool,
) -> Option<Content> {
    let path = scope.path;
    let diff = match git_diff::read(scope, git, stop) {
        Ok(diff) => diff?,
        Err(error) => {
            tracing::warn!(error = %format_args!("{error:#}"), path = %path.display(), "reading the diff");
            return Some(Content::DiffFailed);
        }
    };

    Some(match diff {
        RepoDiff::NotARepo => Content::NotARepo,
        RepoDiff::NoCommits => Content::NoCommits,
        RepoDiff::Files {
            files,
            truncated,
            base,
        } => match binary_len(path, &files) {
            Some(len) => Content::Binary { len },
            None => Content::Diff {
                patch: Patch {
                    base,
                    ..Patch::new(&files, highlighter, stop)?
                },
                truncated,
            },
        },
    })
}

/// The length of the file at `path` when its diff is only that it is binary.
fn binary_len(path: &Path, files: &[FileDiff]) -> Option<u64> {
    let [file] = files else { return None };
    if file.body != Body::Binary || matches!(file.change, Change::Renamed { .. }) {
        return None;
    }

    let meta = fs::metadata(path).ok()?;
    meta.is_file().then_some(meta.len())
}
