//! Sort orders for a folder's children.

use std::cmp::{Ordering, Reverse};

use super::{Kind, Node};

/// How the children of each folder are ordered. Folders always come first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SortOrder {
    #[default]
    Name,
    GitStatus,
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

fn status_rank(status: Option<GitStatus>) -> u8 {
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
    let key = |n: &Node| n.name.to_string_lossy().to_lowercase();
    key(a).cmp(&key(b)).then_with(|| a.name.cmp(&b.name))
}

pub(super) fn compare(order: SortOrder, a: &Node, b: &Node) -> Ordering {
    let dirs_first = (!matches!(a.kind, Kind::Dir)).cmp(&!matches!(b.kind, Kind::Dir));
    let within = match order {
        SortOrder::Name => Ordering::Equal,
        SortOrder::Modified => match (a.modified, b.modified) {
            (Some(x), Some(y)) => Reverse(x).cmp(&Reverse(y)),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        },
        SortOrder::GitStatus => status_rank(a.git_status).cmp(&status_rank(b.git_status)),
    };

    dirs_first.then(within).then_with(|| by_name(a, b))
}
