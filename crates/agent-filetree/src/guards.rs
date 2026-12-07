//! Guards: the worktree paths the guards plugin keeps the agent from editing, read from and
//! written to the worktree's guard file.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

use agent_filetree_core::{GuardFile, GuardPath, repo_key};

use crate::git_status::GitRunner;

/// One tree root's guards: where its file is and what it guards.
// ponytail: the file is re-read on every toggle and re-root, never watched; watch it if
// outside edits must show at once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guards {
    /// The tree root these were opened for, as the tree spells it.
    pub dir: PathBuf,
    /// `dir`'s realpath relative to the worktree root; empty at the worktree root.
    pub prefix: PathBuf,
    /// `<state_home>/agent-filetree/guards/<repo key>.json`.
    pub file: PathBuf,
    /// The file's entries, as written.
    pub paths: BTreeSet<String>,
}

/// Whether a path is guarded: by its own entry, or by a folder above it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coverage {
    Unguarded,
    Own,
    Inherited,
}

/// What a toggle did, with how many entries it added or removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Guarded(usize),
    Unguarded(usize),
}

/// Why guards could not be opened or changed; it carries no text, so the footer stays short.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardError {
    /// The root has no realpath, or it is not UTF-8, or the file is unreadable.
    Unavailable,
    /// The guard file does not parse as the contract; it is never overwritten.
    Invalid,
    /// The write or rename failed.
    NotSaved,
    /// None of the picked paths is under the tree root.
    Outside,
}

/// A toggle the app queued: the file, and the entries to flip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuardToggle {
    pub file: PathBuf,
    pub entries: Vec<String>,
}

impl Guards {
    /// `path`'s entry: `prefix` joined with `path` relative to `dir`, `/`-separated; `None`
    /// outside `dir`, at `dir` itself, for a non-UTF-8 name, or when [`GuardPath`] rejects it.
    #[must_use]
    pub fn entry(&self, path: &Path) -> Option<String> {
        let relative = self.prefix.join(path.strip_prefix(&self.dir).ok()?);
        let segments = relative
            .components()
            .map(|component| match component {
                Component::Normal(name) => name.to_str(),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?;

        GuardPath::try_from(segments.join("/"))
            .ok()
            .map(String::from)
    }

    /// `Own` when `path`'s entry is listed, `Inherited` when an entry is a whole-segment
    /// prefix of it (`src` covers `src/a`, never `srcx`).
    // ponytail: an entry differing from the on-disk name only by case or Unicode form shows
    // no lock, though the plugin honours it.
    #[must_use]
    pub fn coverage(&self, path: &Path) -> Coverage {
        let Some(entry) = self.entry(path) else {
            return Coverage::Unguarded;
        };

        if self.paths.contains(&entry) {
            Coverage::Own
        } else if entry
            .match_indices('/')
            .any(|(i, _)| self.paths.contains(&entry[..i]))
        {
            Coverage::Inherited
        } else {
            Coverage::Unguarded
        }
    }
}

/// `<state_home>/agent-filetree/guards/<repo_key(worktree_root)>.json`.
#[must_use]
pub fn guard_file(state_home: &Path, worktree_root: &str) -> PathBuf {
    state_home
        .join("agent-filetree/guards")
        .join(format!("{}.json", repo_key(worktree_root)))
}

/// Finds `dir`'s worktree root with `git rev-parse --show-toplevel` (realpathed), or `dir`'s
/// realpath when git fails, and reads its file; a missing file is no guards.
///
/// # Errors
///
/// [`GuardError::Unavailable`] when a realpath fails, the root is not UTF-8 or the file is
/// unreadable; [`GuardError::Invalid`] when the file breaks the contract.
pub fn open(dir: &Path, state_home: &Path, git: GitRunner) -> Result<Guards, GuardError> {
    let canonical_dir = fs::canonicalize(dir).map_err(|error| {
        tracing::warn!(%error, dir = %dir.display(), "resolving the guards' tree root");
        GuardError::Unavailable
    })?;

    let root = match git(dir, &["rev-parse", "--show-toplevel"]) {
        Ok(output) => {
            let toplevel = output.strip_suffix(b"\n").unwrap_or(&output);
            fs::canonicalize(OsStr::from_bytes(toplevel)).map_err(|error| {
                tracing::warn!(%error, "resolving the worktree root");
                GuardError::Unavailable
            })?
        }
        Err(error) => {
            tracing::debug!(%error, "no git worktree; guarding the folder itself");
            canonical_dir.clone()
        }
    };

    let Some(root_str) = root.to_str() else {
        tracing::warn!(root = %root.display(), "the worktree root is not UTF-8");
        return Err(GuardError::Unavailable);
    };
    let prefix = canonical_dir
        .strip_prefix(&root)
        .map_err(|_| GuardError::Unavailable)?
        .to_path_buf();
    let file = guard_file(state_home, root_str);

    let paths = read(&file)?;

    Ok(Guards {
        dir: dir.to_path_buf(),
        prefix,
        file,
        paths,
    })
}

/// Re-reads `job.file`, flips `job.entries` (see [`toggled`]), writes the result with
/// [`crate::write_atomic`], and returns the new set and what changed.
///
/// # Errors
///
/// As [`open`] for reading the file, and [`GuardError::NotSaved`] when the write fails.
///
/// # Panics
///
/// Never: a [`GuardFile`] of strings always serializes.
// ponytail: two companions racing a toggle lose one (last rename wins); lock the file if
// guards go missing.
pub fn toggle(job: &GuardToggle) -> Result<(BTreeSet<String>, Change), GuardError> {
    let current = read(&job.file)?;

    let (paths, change) = toggled(&current, &job.entries);

    let guard_file = GuardFile {
        paths: paths
            .iter()
            .filter_map(|path| GuardPath::try_from(path.clone()).ok())
            .collect(),
    };
    let contents = serde_json::to_vec(&guard_file).expect("a guard file should serialize");
    crate::write_atomic(&job.file, &contents).map_err(|error| {
        tracing::warn!(%error, file = %job.file.display(), "writing the guard file");
        GuardError::NotSaved
    })?;

    Ok((paths, change))
}

/// The entries in the guard `file`; none when it is missing.
fn read(file: &Path) -> Result<BTreeSet<String>, GuardError> {
    let contents = match fs::read(file) {
        Ok(contents) => contents,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeSet::new()),
        Err(error) => {
            tracing::warn!(%error, file = %file.display(), "reading the guard file");
            return Err(GuardError::Unavailable);
        }
    };

    let parsed = serde_json::from_slice::<GuardFile>(&contents).map_err(|error| {
        tracing::warn!(%error, file = %file.display(), "the guard file is invalid");
        GuardError::Invalid
    })?;

    Ok(parsed.paths.into_iter().map(String::from).collect())
}

/// Guards every entry unless all are already guarded, then unguards them all.
fn toggled(current: &BTreeSet<String>, entries: &[String]) -> (BTreeSet<String>, Change) {
    let mut paths = current.clone();

    if entries.iter().all(|entry| current.contains(entry)) {
        let removed = entries.iter().filter(|entry| paths.remove(*entry)).count();
        (paths, Change::Unguarded(removed))
    } else {
        let added = entries
            .iter()
            .filter(|entry| paths.insert((*entry).clone()))
            .count();
        (paths, Change::Guarded(added))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(paths: &[&str]) -> BTreeSet<String> {
        paths.iter().map(|path| (*path).to_owned()).collect()
    }

    fn entries(paths: &[&str]) -> Vec<String> {
        paths.iter().map(|path| (*path).to_owned()).collect()
    }

    fn guards(paths: &[&str]) -> Guards {
        Guards {
            dir: PathBuf::from("/w/sub"),
            prefix: PathBuf::from("sub"),
            file: PathBuf::from("/state/guards.json"),
            paths: set(paths),
        }
    }

    #[test]
    fn toggled_guards_every_entry_unless_all_are_guarded() {
        let (paths, change) = toggled(&set(&["a", "b"]), &entries(&["b", "c"]));

        assert_eq!(paths, set(&["a", "b", "c"]));
        assert_eq!(change, Change::Guarded(1));
    }

    #[test]
    fn toggled_unguards_when_all_are_guarded() {
        let (paths, change) = toggled(&set(&["a", "b", "c"]), &entries(&["b", "c"]));

        assert_eq!(paths, set(&["a"]));
        assert_eq!(change, Change::Unguarded(2));
    }

    #[test]
    fn entry_is_worktree_relative_with_slashes() {
        assert_eq!(
            guards(&[]).entry(Path::new("/w/sub/a/b.txt")),
            Some("sub/a/b.txt".to_owned())
        );
    }

    #[test]
    fn entry_is_none_outside_the_dir_and_at_it() {
        let guards = Guards {
            prefix: PathBuf::new(),
            ..guards(&[])
        };

        assert_eq!(guards.entry(Path::new("/w/other.txt")), None);
        assert_eq!(guards.entry(Path::new("/w/sub")), None);
    }

    #[test]
    fn coverage_is_own_inherited_or_unguarded() {
        let guards = guards(&["sub/src"]);

        assert_eq!(guards.coverage(Path::new("/w/sub/src")), Coverage::Own);
        assert_eq!(
            guards.coverage(Path::new("/w/sub/src/a.rs")),
            Coverage::Inherited
        );
        assert_eq!(
            guards.coverage(Path::new("/w/sub/srcx/a.rs")),
            Coverage::Unguarded
        );
    }
}
