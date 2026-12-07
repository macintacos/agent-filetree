//! The guard file, and `repo_key`, the key that names a worktree's guard file.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The guard file: the paths the agent must not touch in one worktree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "GuardFileJson", into = "GuardFileJson")]
pub struct GuardFile {
    pub paths: Vec<GuardPath>,
}

#[derive(Serialize, Deserialize)]
struct GuardFileJson {
    version: u32,
    paths: Vec<GuardPath>,
}

impl TryFrom<GuardFileJson> for GuardFile {
    type Error = &'static str;

    fn try_from(json: GuardFileJson) -> Result<Self, Self::Error> {
        if json.version != 1 {
            return Err("unsupported guard file version");
        }
        Ok(Self { paths: json.paths })
    }
}

impl From<GuardFile> for GuardFileJson {
    fn from(file: GuardFile) -> Self {
        Self {
            version: 1,
            paths: file.paths,
        }
    }
}

/// A worktree-relative, `/`-separated path with no empty, `.` or `..` segment.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct GuardPath(String);

impl std::borrow::Borrow<str> for GuardPath {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl GuardPath {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for GuardPath {
    type Error = &'static str;

    fn try_from(path: String) -> Result<Self, Self::Error> {
        if path
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
        {
            Ok(Self(path))
        } else {
            Err("guard path must be relative with no empty, `.` or `..` segment")
        }
    }
}

impl From<GuardPath> for String {
    fn from(path: GuardPath) -> Self {
        path.0
    }
}

/// The key naming a worktree's guard file: the lowercase hex SHA-256 of the root path's UTF-8 bytes.
#[must_use]
pub fn repo_key(worktree_root: &str) -> String {
    format!("{:x}", Sha256::digest(worktree_root.as_bytes()))
}
