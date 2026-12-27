//! The per-session files of [`SessionLine`]s Claude Code's hook writes and the companion follows;
//! [`follower`] tails the file of the session the pane's Focus names; [`context`] writes the
//! context file the plugin's mod adds to each turn.

pub mod context;
pub mod follower;
pub mod hook;

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use agent_filetree_core::{Activity, Phase, SessionLine};
use serde::Deserialize;

/// How long a session file may go untouched before `prune` deletes it.
const STALE_AFTER: Duration = Duration::from_hours(7 * 24);

/// A Claude Code session id that is safe as a file name: ASCII letters, digits, `-` and `_`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize)]
#[serde(try_from = "String")]
pub struct SessionId(String);

impl TryFrom<String> for SessionId {
    type Error = InvalidSessionId;

    fn try_from(id: String) -> Result<Self, Self::Error> {
        let plain = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_';

        if id.is_empty() || !id.bytes().all(plain) {
            return Err(InvalidSessionId(id));
        }

        Ok(Self(id))
    }
}

impl SessionId {
    /// The id as Claude Code sent it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A session id holding something other than ASCII letters, digits, `-` and `_`.
#[derive(Debug, thiserror::Error)]
#[error("session id {0:?} is not a plain id")]
pub struct InvalidSessionId(String);

/// Whether `append` made the session file or found it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opened {
    Created,
    Existing,
}

/// `<state_home>/agent-filetree/claude`.
#[must_use]
pub fn sessions_dir(state_home: &Path) -> PathBuf {
    // keep in sync with SESSIONS_DIR in crates/xtask/src/harness/claude.rs and
    // plugins/claude/context.ts
    state_home.join("agent-filetree/claude")
}

/// `<dir>/<session>.jsonl`.
#[must_use]
pub fn session_file(dir: &Path, session: &SessionId) -> PathBuf {
    dir.join(format!("{}.jsonl", session.as_str()))
}

/// `<dir>/<session>.context`.
#[must_use]
pub fn context_file(dir: &Path, session: &SessionId) -> PathBuf {
    // keep in sync with plugins/claude/context.ts; tests/fixtures/contracts/context-files.jsonl
    // pins it
    dir.join(format!("{}.context", session.as_str()))
}

/// Appends each of `lines` as one JSON session line under an exclusive lock, one `write_all`
/// per line; creates `dir` at mode 0700 and the file at 0600.
///
/// # Errors
///
/// Any I/O or serialization error.
pub fn append(dir: &Path, session: &SessionId, lines: &[SessionLine]) -> io::Result<Opened> {
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;

    let (mut file, opened) = open(&session_file(dir, session))?;
    file.lock()?;

    for entry in lines {
        let mut line = serde_json::to_vec(entry)?;
        line.push(b'\n');
        file.write_all(&line)?;
    }

    Ok(opened)
}

/// The folder `call_id` started in, from the newest start record the session's file in `dir` holds
/// for it; `None` when the file or the record is missing.
#[must_use]
pub fn started_in(dir: &Path, session: &SessionId, call_id: &str) -> Option<PathBuf> {
    // shortcut: loads the whole file, though the record is near its end; read it backwards in
    // pieces if session files grow past tens of megabytes.
    let written = fs::read(session_file(dir, session)).ok()?;

    written
        .rsplit(|&byte| byte == b'\n')
        .filter_map(|line| serde_json::from_slice::<Activity>(line).ok())
        .find(|record| record.phase == Phase::Started && record.call_id == call_id)
        .map(|record| record.location)
}

fn open(path: &Path) -> io::Result<(File, Opened)> {
    match OpenOptions::new()
        .append(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
    {
        Ok(file) => Ok((file, Opened::Created)),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok((
            OpenOptions::new().append(true).open(path)?,
            Opened::Existing,
        )),
        Err(error) => Err(error),
    }
}

/// Deletes the `.jsonl` files in `dir` untouched for more than seven days before `now`.
/// A file another hook removed first is skipped.
///
/// # Errors
///
/// When `dir` or one of its entries cannot be read.
pub fn prune(dir: &Path, now: SystemTime) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "jsonl") && is_stale(&path, now) {
            let _ = fs::remove_file(&path);
        }
    }

    Ok(())
}

fn is_stale(path: &Path, now: SystemTime) -> bool {
    fs::metadata(path)
        .and_then(|meta| meta.modified())
        .is_ok_and(|modified| {
            now.duration_since(modified)
                .is_ok_and(|age| age > STALE_AFTER)
        })
}
