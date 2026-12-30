//! The files a review lists.

use std::sync::Arc;

use agent_filetree::git_diff::Change;
use agent_filetree::preview::Patch;
use agent_filetree::review::{ReviewFile, Section};

/// The changed files, then a stand-in for each other file that has comments.
#[derive(Debug, Default)]
pub(super) struct Files {
    all: Vec<ReviewFile>,
    changed_count: usize,
}

impl Files {
    pub(super) fn new(changed: Vec<ReviewFile>) -> Self {
        Self {
            changed_count: changed.len(),
            all: changed,
        }
    }

    pub(super) fn all(&self) -> &[ReviewFile] {
        &self.all
    }

    pub(super) fn changed(&self) -> &[ReviewFile] {
        &self.all[..self.changed_count]
    }

    pub(super) fn is_changed(&self, index: usize) -> bool {
        index < self.changed_count
    }

    pub(super) fn index_of(&self, path: &str) -> Option<usize> {
        self.all.iter().position(|file| file.path == path)
    }

    /// The index of the file at `path`, standing in for it when it changes no more.
    pub(super) fn index_or_stand_in(&mut self, path: &str) -> usize {
        self.index_of(path).unwrap_or_else(|| {
            self.all.push(unchanged(path));
            self.all.len() - 1
        })
    }

    /// Shows the file at `index` as `patch` has it, which differs only in its colours.
    pub(super) fn recolour(&mut self, index: usize, patch: Arc<Patch>) {
        self.all[index].patch = patch;
    }
}

/// Stands in for the file at `path`, which has comments and no changes.
fn unchanged(path: &str) -> ReviewFile {
    ReviewFile {
        path: path.to_owned(),
        change: Change::Modified,
        section: Section::of(path),
        added: 0,
        removed: 0,
        digest: 0,
        patch: Arc::default(),
    }
}
