//! Guards: the worktree paths that the guards plugin and the Claude Code hook keep the agent
//! from editing, read from and written to the worktree's guard file.

pub mod decide;
pub mod paths;

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use agent_filetree_core::{GuardFile, GuardPath, repo_key};

use crate::git_status::GitRunner;
use decide::GuardList;
use paths::PathCase;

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
    pub paths: BTreeSet<GuardPath>,
    /// How the worktree's volume compares names.
    pub case: PathCase,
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

/// Why guards could not be opened or changed; each cause is logged where it occurs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardError {
    /// The root has no realpath, or it is not UTF-8, or the tree root is not under the
    /// worktree root git reported, or the file is unreadable.
    Unavailable,
    /// The guard file does not parse as the contract; it is never overwritten.
    Invalid,
    /// The write or rename failed.
    NotSaved,
}

/// A toggle the app queued: the file, and the validated entries to flip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuardToggle {
    pub file: PathBuf,
    pub entries: Vec<GuardPath>,
    pub case: PathCase,
}

impl Guards {
    /// `path`'s entry: `prefix` joined with `path` relative to `dir`; `None` outside `dir`, at
    /// `dir` itself, for a non-UTF-8 name, or when [`GuardPath`] rejects it.
    #[must_use]
    pub fn entry(&self, path: &Path) -> Option<GuardPath> {
        let relative = self.prefix.join(path.strip_prefix(&self.dir).ok()?);
        GuardPath::try_from(relative.to_str()?.to_owned()).ok()
    }

    /// `Own` when a listed path and `path`'s entry cover each other, `Inherited` when one
    /// covers the entry (`src` covers `src/a`, never `srcx`), compared under [`paths::covers`].
    // ponytail: guards compare lexically, so a guarded symlink's target shows no lock though
    // the hook and the plugin deny it; realpath the guards at `open` if that matters.
    #[must_use]
    pub fn coverage(&self, path: &Path) -> Coverage {
        if self.paths.is_empty() {
            return Coverage::Unguarded;
        }
        let Some(entry) = self.entry(path) else {
            return Coverage::Unguarded;
        };

        if self
            .paths
            .iter()
            .any(|guard| same_path(guard, &entry, self.case))
        {
            Coverage::Own
        } else if self.paths.iter().any(|guard| {
            paths::covers(
                Path::new(guard.as_str()),
                Path::new(entry.as_str()),
                self.case,
            )
        }) {
            Coverage::Inherited
        } else {
            Coverage::Unguarded
        }
    }
}

/// The guard directory, relative to the state home.
// keep in sync with GUARD_SUBDIR in plugins/opencode/guards/guard-file.ts and GUARDS_DIR in
// crates/xtask/src/harness.rs
pub const GUARD_SUBDIR: &str = "agent-filetree/guards";

/// `<state_home>/agent-filetree/guards`.
#[must_use]
pub fn guard_dir(state_home: &Path) -> PathBuf {
    state_home.join(GUARD_SUBDIR)
}

/// Whether the guard directory holds a file, or can't be read to tell.
#[must_use]
pub fn has_files(state_home: &Path) -> bool {
    match fs::read_dir(guard_dir(state_home)) {
        Ok(mut files) => files.next().is_some(),
        Err(error) => error.kind() != io::ErrorKind::NotFound,
    }
}

/// `<state_home>/agent-filetree/guards/<repo_key(worktree_root)>.json`.
#[must_use]
pub fn guard_file(state_home: &Path, worktree_root: &str) -> PathBuf {
    guard_dir(state_home).join(format!("{}.json", repo_key(worktree_root)))
}

/// The guard `file`'s entries (none when it is missing), or `<file>: <reason>` when it is
/// unreadable or invalid.
#[must_use]
pub fn list(file: &Path) -> GuardList {
    match load(file) {
        Ok(paths) => GuardList::Paths(paths.into_iter().collect()),
        Err((_, reason)) => GuardList::Invalid(format!("{}: {reason}", file.display())),
    }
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

    let root = paths::worktree_root(dir, git, |path| fs::canonicalize(path)).map_err(|error| {
        tracing::warn!(%error, "resolving the worktree root");
        GuardError::Unavailable
    })?;

    let Some(root_str) = root.to_str() else {
        tracing::warn!(root = %root.display(), "the worktree root is not UTF-8");
        return Err(GuardError::Unavailable);
    };
    let prefix = canonical_dir
        .strip_prefix(&root)
        .map_err(|_| {
            tracing::warn!(
                dir = %canonical_dir.display(),
                root = %root.display(),
                "the tree root is outside its worktree root"
            );
            GuardError::Unavailable
        })?
        .to_path_buf();
    let file = guard_file(state_home, root_str);

    let paths = read(&file)?;

    Ok(Guards {
        dir: dir.to_path_buf(),
        prefix,
        file,
        paths,
        case: paths::volume_case(&root),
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
pub fn toggle(job: &GuardToggle) -> Result<(BTreeSet<GuardPath>, Change), GuardError> {
    let (paths, change) = toggled(read(&job.file)?, &job.entries, job.case);

    let updated = GuardFile {
        paths: paths.iter().cloned().collect(),
    };
    let contents = serde_json::to_vec(&updated).expect("a guard file should serialize");
    crate::write_atomic(&job.file, &contents).map_err(|error| {
        tracing::warn!(%error, file = %job.file.display(), "writing the guard file");
        GuardError::NotSaved
    })?;

    Ok((paths, change))
}

/// The entries in the guard `file`; none when it is missing.
fn read(file: &Path) -> Result<BTreeSet<GuardPath>, GuardError> {
    load(file).map_err(|(kind, reason)| {
        tracing::warn!(error = %reason, file = %file.display(), "reading the guard file");
        kind
    })
}

fn load(file: &Path) -> Result<BTreeSet<GuardPath>, (GuardError, String)> {
    let contents = match fs::read(file) {
        Ok(contents) => contents,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeSet::new()),
        Err(error) => return Err((GuardError::Unavailable, error.to_string())),
    };

    let parsed = serde_json::from_slice::<GuardFile>(&contents)
        .map_err(|error| (GuardError::Invalid, error.to_string()))?;

    Ok(parsed.paths.into_iter().collect())
}

/// Guards every entry unless all are already guarded, then unguards them all.
fn toggled(
    mut paths: BTreeSet<GuardPath>,
    entries: &[GuardPath],
    case: PathCase,
) -> (BTreeSet<GuardPath>, Change) {
    let listed = |paths: &BTreeSet<GuardPath>, entry: &GuardPath| {
        paths.iter().any(|path| same_path(path, entry, case))
    };
    if entries.iter().all(|entry| listed(&paths, entry)) {
        let before = paths.len();
        paths.retain(|path| !entries.iter().any(|entry| same_path(path, entry, case)));
        let removed = before - paths.len();
        (paths, Change::Unguarded(removed))
    } else {
        let added = entries
            .iter()
            .filter(|entry| !listed(&paths, entry) && paths.insert((*entry).clone()))
            .count();
        (paths, Change::Guarded(added))
    }
}

/// Whether `a` and `b` name the same path under `case`.
fn same_path(a: &GuardPath, b: &GuardPath, case: PathCase) -> bool {
    let (a, b) = (Path::new(a.as_str()), Path::new(b.as_str()));
    paths::covers(a, b, case) && paths::covers(b, a, case)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(path: &str) -> GuardPath {
        GuardPath::try_from(path.to_owned()).unwrap()
    }

    fn set(paths: &[&str]) -> BTreeSet<GuardPath> {
        paths.iter().map(|p| path(p)).collect()
    }

    fn entries(paths: &[&str]) -> Vec<GuardPath> {
        paths.iter().map(|p| path(p)).collect()
    }

    fn guards(paths: &[&str]) -> Guards {
        Guards {
            dir: PathBuf::from("/w/sub"),
            prefix: PathBuf::from("sub"),
            file: PathBuf::from("/state/guards.json"),
            paths: set(paths),
            case: PathCase::Sensitive,
        }
    }

    #[test]
    fn coverage_folds_case_on_an_insensitive_volume() {
        let row = Path::new("/w/sub/src/a.rs");
        let sensitive = guards(&["Sub/SRC"]);
        let insensitive = Guards {
            case: PathCase::Insensitive,
            ..sensitive.clone()
        };

        assert_eq!(insensitive.coverage(row), Coverage::Inherited);
        assert_eq!(sensitive.coverage(row), Coverage::Unguarded);
    }

    #[test]
    fn coverage_matches_nfc_and_nfd() {
        let sensitive = guards(&["sub/caf\u{e9}"]);
        let insensitive = Guards {
            case: PathCase::Insensitive,
            ..sensitive.clone()
        };
        let row = Path::new("/w/sub/cafe\u{301}");

        assert_eq!(sensitive.coverage(row), Coverage::Own);
        assert_eq!(insensitive.coverage(row), Coverage::Own);
    }

    #[test]
    fn toggled_unguards_an_entry_spelled_another_way() {
        let (paths, change) = toggled(set(&["SRC"]), &entries(&["src"]), PathCase::Insensitive);

        assert_eq!(paths, set(&[]));
        assert_eq!(change, Change::Unguarded(1));
    }

    #[test]
    fn toggled_guards_every_entry_unless_all_are_guarded() {
        let (paths, change) = toggled(set(&["a", "b"]), &entries(&["b", "c"]), PathCase::Sensitive);

        assert_eq!(paths, set(&["a", "b", "c"]));
        assert_eq!(change, Change::Guarded(1));
    }

    #[test]
    fn toggled_unguards_when_all_are_guarded() {
        let (paths, change) = toggled(
            set(&["a", "b", "c"]),
            &entries(&["b", "c"]),
            PathCase::Sensitive,
        );

        assert_eq!(paths, set(&["a"]));
        assert_eq!(change, Change::Unguarded(2));
    }

    #[test]
    fn entry_is_worktree_relative_with_slashes() {
        assert_eq!(
            guards(&[]).entry(Path::new("/w/sub/a/b.txt")),
            Some(path("sub/a/b.txt"))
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
    fn entry_is_none_at_the_dir_below_the_worktree_root() {
        assert_eq!(guards(&[]).entry(Path::new("/w/sub")), None);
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
