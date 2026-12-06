//! The filesystem seam the tree reads through.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Directory listing and path resolution, as the tree needs them.
pub trait Fs {
    /// Lists `dir` without following symlinks.
    ///
    /// # Errors
    ///
    /// Returns the error from reading `dir` or one of its entries.
    fn read_dir(&self, dir: &Path) -> io::Result<Vec<DirEntry>>;

    /// Resolves `path` to an absolute path with every symlink followed.
    ///
    /// # Errors
    ///
    /// Returns an error when `path`, or a symlink along it, does not resolve.
    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf>;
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
        std::fs::read_dir(dir)?
            .map(|entry| {
                let entry = entry?;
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
            })
            .collect()
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        std::fs::canonicalize(path)
    }
}
