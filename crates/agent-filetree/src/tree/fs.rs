//! The filesystem seam the tree and the git folder lookup read through.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Directory listing, path resolution and small file reads, for the tree and for finding a
/// folder's repository.
pub trait Fs {
    /// Lists `dir` without following symlinks.
    ///
    /// # Errors
    ///
    /// Returns the error from reading `dir` or one of its entries. An entry
    /// deleted mid-listing is skipped, not an error.
    fn read_dir(&self, dir: &Path) -> io::Result<Vec<DirEntry>>;

    /// Resolves `path` to an absolute path with every symlink followed.
    ///
    /// # Errors
    ///
    /// Returns an error when `path`, or a symlink along it, does not resolve.
    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf>;

    /// Reads the file at `path` as UTF-8.
    ///
    /// # Errors
    ///
    /// Returns the error from reading `path`, of kind `IsADirectory` when it is a folder.
    fn read_to_string(&self, path: &Path) -> io::Result<String>;
}

/// One entry of a directory listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    pub name: OsString,
    pub kind: EntryKind,
    pub len: u64,
    pub modified: Option<SystemTime>,
}

/// What a directory entry is, without following symlinks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Dir,
    /// `link` is the symlink's own text, as `read_link` returns it.
    Symlink {
        link: PathBuf,
    },
}

/// [`Fs`] over the real filesystem.
#[derive(Debug, Clone, Copy, Default)]
pub struct RealFs;

impl Fs for RealFs {
    fn read_dir(&self, dir: &Path) -> io::Result<Vec<DirEntry>> {
        std::fs::read_dir(dir)
            .and_then(present_entries)
            .map_err(|source| {
                let kind = source.kind();
                io::Error::new(
                    kind,
                    ListError {
                        path: dir.to_path_buf(),
                        source,
                    },
                )
            })
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        std::fs::canonicalize(path)
    }

    fn read_to_string(&self, path: &Path) -> io::Result<String> {
        std::fs::read_to_string(path)
    }
}

/// Converts listed entries, skipping any deleted between the listing and its `lstat`.
fn present_entries(
    entries: impl IntoIterator<Item = io::Result<std::fs::DirEntry>>,
) -> io::Result<Vec<DirEntry>> {
    entries
        .into_iter()
        .filter_map(|entry| match entry.and_then(|e| dir_entry(&e)) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => None,
            other => Some(other),
        })
        .collect()
}

fn dir_entry(entry: &std::fs::DirEntry) -> io::Result<DirEntry> {
    let meta = entry.metadata()?;
    let kind = if meta.is_symlink() {
        EntryKind::Symlink {
            link: std::fs::read_link(entry.path())?,
        }
    } else if meta.is_dir() {
        EntryKind::Dir
    } else {
        EntryKind::File
    };

    Ok(DirEntry {
        name: entry.file_name(),
        kind,
        len: meta.len(),
        modified: meta.modified().ok(),
    })
}

#[derive(Debug)]
struct ListError {
    path: PathBuf,
    source: io::Error,
}

impl std::fmt::Display for ListError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "listing {}", self.path.display())
    }
}

impl std::error::Error for ListError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_deleted_after_listing_is_skipped() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("kept"), "").unwrap();
        std::fs::write(dir.path().join("gone"), "").unwrap();
        let listed: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
        std::fs::remove_file(dir.path().join("gone")).unwrap();

        let entries = present_entries(listed).unwrap();

        let names: Vec<_> = entries.iter().map(|e| e.name.clone()).collect();
        assert_eq!(names, ["kept"]);
    }

    #[test]
    fn listing_a_missing_folder_names_it() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing");

        let err = RealFs.read_dir(&missing).unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        assert!(err.to_string().contains(&*missing.to_string_lossy()));
    }
}
