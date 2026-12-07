//! Sort orders for a folder's children.

use std::cmp::Ordering;
use std::ffi::OsStr;

use super::Node;

/// How the children of each folder are ordered. Folders always come first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SortOrder {
    /// Case-insensitive, ties broken by the raw name.
    #[default]
    Name,
    /// Conflicted, modified, added, renamed, deleted, untracked, then unchanged, then ignored.
    GitStatus,
    /// Newest first; unknown times last.
    Modified,
}

/// A path's state in git, as supplied by the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GitStatus {
    Conflicted,
    Modified,
    Added,
    Renamed,
    Deleted,
    Untracked,
    Ignored,
}

pub(crate) fn status_rank(status: Option<GitStatus>) -> u8 {
    match status {
        Some(GitStatus::Conflicted) => 0,
        Some(GitStatus::Modified) => 1,
        Some(GitStatus::Added) => 2,
        Some(GitStatus::Renamed) => 3,
        Some(GitStatus::Deleted) => 4,
        Some(GitStatus::Untracked) => 5,
        None => 6,
        Some(GitStatus::Ignored) => 7,
    }
}

fn by_name(a: &Node, b: &Node) -> Ordering {
    compare_names(&a.name, &b.name)
}

/// Case-insensitive, ties broken by the raw name.
pub(super) fn compare_names(a: &OsStr, b: &OsStr) -> Ordering {
    let (x, y) = (a.to_string_lossy(), b.to_string_lossy());
    x.chars()
        .flat_map(char::to_lowercase)
        .cmp(y.chars().flat_map(char::to_lowercase))
        .then_with(|| a.cmp(b))
}

pub(super) fn compare(order: SortOrder, a: &Node, b: &Node) -> Ordering {
    let dirs_first = b.is_dir().cmp(&a.is_dir());
    let within = match order {
        SortOrder::Name => Ordering::Equal,
        SortOrder::Modified => b.modified.cmp(&a.modified),
        SortOrder::GitStatus => status_rank(a.git_status).cmp(&status_rank(b.git_status)),
    };

    dirs_first.then(within).then_with(|| by_name(a, b))
}
