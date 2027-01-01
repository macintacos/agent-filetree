//! What a branch changed since it started, committed or not.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::{Counted, GitRunner, Head, LineCounts, ask_about, parse_counts, with_folder_sums};
use crate::review::{Base, find_base};

/// What the work tree changed since the checked-out branch started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Since {
    pub base: Base,
    /// Root-relative files that differ from the base, an untracked one with every line added, and
    /// each folder above them with their sum. A binary file, or one that only moved, has no lines.
    pub line_counts: HashMap<PathBuf, LineCounts>,
}

/// Where the branch started and what its commits changed, found again only once a ref moves: both
/// take longer than the rest of a read.
#[derive(Debug, Default)]
pub struct BranchStart {
    found: Option<Found>,
}

#[derive(Debug)]
struct Found {
    at: At,
    base: Base,
    committed: Vec<Counted>,
}

/// All that a branch's start depends on.
#[derive(Debug, PartialEq, Eq)]
struct At {
    root: PathBuf,
    head: Head,
    commit: String,
    refs: Vec<u8>,
}

/// What a read found before it asks what the branch changed.
pub(super) struct WorkTree<'a> {
    pub(super) root: &'a Path,
    /// `root`'s path from its work tree's root.
    pub(super) prefix: &'a Path,
    pub(super) head: &'a Head,
    /// HEAD's full hash.
    pub(super) commit: &'a str,
    /// The tracked files that differ from HEAD, and where each renamed one was; repo-relative.
    pub(super) dirty: &'a [&'a Path],
    /// The lines of those, against HEAD.
    pub(super) dirty_counts: &'a [Counted],
    /// Root-relative.
    pub(super) untracked: &'a [(PathBuf, LineCounts)],
}

impl BranchStart {
    /// What `tree` changed since its branch started.
    pub(super) fn since(
        &mut self,
        tree: &WorkTree<'_>,
        git: GitRunner,
    ) -> anyhow::Result<Option<Since>> {
        let Some(found) = self.find(tree, git)? else {
            return Ok(None);
        };

        let asked = found.with_earlier_names(tree.dirty);
        let dirty = if found.base.commit == tree.commit {
            tree.dirty_counts.to_vec()
        } else if asked.is_empty() {
            Vec::new()
        } else {
            let command = [
                "diff-index",
                "--numstat",
                "-z",
                "-M",
                &found.base.commit,
                "--",
            ];
            parse_counts(&ask_about(tree.root, &command, &asked, git)?)
        };

        let asked: HashSet<&Path> = asked.into_iter().collect();
        let clean = found
            .committed
            .iter()
            .filter(|file| !asked.contains(file.path.as_path()));
        let mut files: HashMap<PathBuf, LineCounts> = clean
            .chain(&dirty)
            .filter_map(|file| {
                let path = file.path.strip_prefix(tree.prefix).ok()?;
                Some((path.to_path_buf(), file.counts))
            })
            .collect();
        files.extend(tree.untracked.iter().cloned());

        Ok(Some(Since {
            base: found.base.clone(),
            line_counts: with_folder_sums(&files),
        }))
    }

    fn find(&mut self, tree: &WorkTree<'_>, git: GitRunner) -> anyhow::Result<Option<&Found>> {
        let list_refs = [
            "for-each-ref",
            "--format=%(objectname) %(refname)",
            "refs/heads",
            "refs/remotes",
        ];
        let at = At {
            root: tree.root.to_path_buf(),
            head: tree.head.clone(),
            commit: tree.commit.to_owned(),
            refs: git(tree.root, &list_refs)?,
        };
        if self.found.as_ref().is_some_and(|found| found.at == at) {
            return Ok(self.found.as_ref());
        }

        self.found = None;
        let branch = match &at.head {
            Head::Branch(name) => Some(name.as_str()),
            Head::Detached(_) => None,
        };
        let Some(base) = find_base(tree.root, branch, git) else {
            return Ok(None);
        };
        let committed = if base.commit == at.commit {
            Vec::new()
        } else {
            let command = ["diff-tree", "-r", "--numstat", "-z", "-M"];
            let range = [base.commit.as_str(), &at.commit];
            parse_counts(&git(tree.root, &[&command[..], &range].concat())?)
        };

        Ok(Some(self.found.insert(Found {
            at,
            base,
            committed,
        })))
    }
}

impl Found {
    /// `dirty` and where the branch's commits moved each from, which git has to be asked about too
    /// to tell a file that moved from a new one.
    fn with_earlier_names<'a>(&'a self, dirty: &[&'a Path]) -> Vec<&'a Path> {
        let moved: HashMap<&Path, &Path> = self
            .committed
            .iter()
            .filter_map(|file| Some((file.path.as_path(), file.from.as_deref()?)))
            .collect();
        let earlier = dirty.iter().filter_map(|path| moved.get(path).copied());

        dirty.iter().copied().chain(earlier).collect()
    }
}
