//! The agent-filetree companion's library: the models its terminal UI renders, the agent
//! adapters that feed them, the theme tokens it draws with, the colours it asks the terminal
//! for, the config and keymap it reads at startup, the watcher that reports outside changes,
//! the launches that open a node outside it, the pastes that put paths and reviews into the
//! agent's prompt, the files a prompt or a reply names, the lookup that finds which paths a tool
//! call names, the recent folders the jump picker offers, the git status and diffs it reads, git's
//! ignore rules as they are on disk, the review of what a branch changed, the Claude Code hook that
//! records tool calls and the files prompts and replies name, the `setup` command that registers
//! the plugins, and the version it was built as.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use nix::errno::Errno;
use nix::sys::signal::kill;
use nix::unistd::Pid;

pub mod claude;
pub mod commits;
pub mod config;
pub mod corners;
pub mod file_watch;
pub mod focus;
pub mod follow;
pub mod git_diff;
pub mod git_status;
pub mod grep;
pub mod ignore_rules;
pub mod keymap;
pub mod launch;
pub mod mentions;
pub mod opencode;
pub mod pane_paste;
pub mod preview;
pub mod recent;
pub mod review;
pub mod rex;
pub mod search;
pub mod setup;
pub mod shell;
pub mod terminal_colours;
pub mod theme;
pub mod tool_paths;
pub mod tree;
pub mod version;
pub mod watch;
mod worker;

/// Whether process `pid` exists. Only `ESRCH` means gone; `EPERM` is another user's process.
#[must_use]
pub fn is_running(pid: Pid) -> bool {
    probe_says_running(kill(pid, None))
}

fn probe_says_running(probe: nix::Result<()>) -> bool {
    probe != Err(Errno::ESRCH)
}

/// The XDG state base: `$XDG_STATE_HOME` when absolute, else `$HOME/.local/state` when
/// `$HOME` is absolute, else `None`.
#[must_use]
pub fn state_home(xdg_state_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    base_dir(xdg_state_home, home, ".local/state")
}

/// `xdg` when absolute, else `home_fallback` under `home` when `home` is absolute, else `None`.
#[must_use]
pub(crate) fn base_dir(
    xdg: Option<OsString>,
    home: Option<OsString>,
    home_fallback: &str,
) -> Option<PathBuf> {
    xdg.map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| {
            home.map(PathBuf::from)
                .filter(|dir| dir.is_absolute())
                .map(|home| home.join(home_fallback))
        })
}

/// `path` relative to `directory` when strictly below it, else `path` as given.
#[must_use]
pub(crate) fn relative_if_below<'a>(path: &'a Path, directory: &Path) -> &'a Path {
    path.strip_prefix(directory)
        .ok()
        .filter(|relative| !relative.as_os_str().is_empty())
        .unwrap_or(path)
}

/// Writes `contents` to `file` through a temp file in the same folder and a rename, so a
/// reader sees the old bytes or the new ones, never a part; creates the folder.
///
/// # Errors
///
/// When the folder cannot be created or the write or rename fails; the temp file is removed.
pub fn write_atomic(file: &Path, contents: &[u8]) -> io::Result<()> {
    write_atomic_mode(file, contents, 0o666)
}

/// [`write_atomic`], creating the file with `mode` (before the umask).
///
/// # Errors
///
/// Any I/O error creating the folder, writing the temp file or renaming it; the temp file is
/// removed. The folder gets the default mode; create a private folder first, as
/// `ContextFile` does.
pub fn write_atomic_mode(file: &Path, contents: &[u8], mode: u32) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;

    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    let temp = file.with_added_extension(format!("{}.tmp", std::process::id()));
    // sync before the rename, or a crash can leave the renamed file empty
    fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(mode)
        .open(&temp)
        .and_then(|mut out| {
            io::Write::write_all(&mut out, contents)?;
            out.sync_all()
        })
        .and_then(|()| fs::rename(&temp, file))
        .inspect_err(|_| {
            let _ = fs::remove_file(&temp);
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_atomic_replaces_the_file_and_leaves_no_temp() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("state/file.json");

        write_atomic(&file, b"first").unwrap();
        write_atomic(&file, b"second").unwrap();

        assert_eq!(std::fs::read(&file).unwrap(), b"second");
        let names: Vec<_> = std::fs::read_dir(temp.path().join("state"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["file.json"]);
    }

    #[test]
    fn write_atomic_mode_sets_the_file_mode() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("secret");

        write_atomic_mode(&file, b"x", 0o600).unwrap();

        let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn only_esrch_means_the_process_is_gone() {
        assert!(!probe_says_running(Err(Errno::ESRCH)));
        assert!(probe_says_running(Err(Errno::EPERM)));
        assert!(probe_says_running(Ok(())));
    }

    #[test]
    fn base_dir_uses_an_absolute_xdg_value() {
        assert_eq!(
            base_dir(Some("/xdg".into()), Some("/home/me".into()), ".default"),
            Some(PathBuf::from("/xdg"))
        );
    }

    #[test]
    fn base_dir_falls_back_to_home_when_the_xdg_value_is_unset_empty_or_relative() {
        for xdg in [None, Some(""), Some("relative")] {
            assert_eq!(
                base_dir(xdg.map(OsString::from), Some("/home/me".into()), ".default"),
                Some(PathBuf::from("/home/me/.default")),
                "{xdg:?}"
            );
        }
    }

    #[test]
    fn base_dir_is_none_when_home_is_unset_empty_or_relative_too() {
        for home in [None, Some(""), Some("relative")] {
            assert_eq!(
                base_dir(
                    Some("relative".into()),
                    home.map(OsString::from),
                    ".default"
                ),
                None,
                "{home:?}"
            );
        }
    }
}
