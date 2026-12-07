//! The agent-filetree companion's library: the models its terminal UI renders, the agent
//! adapters that feed them, the theme tokens it draws with, the config and keymap it reads at
//! startup, the watcher that reports outside changes, the launches that open a node outside
//! it, the recent folders the jump picker offers, and the git status and diffs it reads.

use std::ffi::OsString;
use std::path::PathBuf;

use nix::errno::Errno;
use nix::sys::signal::kill;
use nix::unistd::Pid;

pub mod commits;
pub mod config;
pub mod focus;
pub mod git_diff;
pub mod git_status;
pub mod grep;
pub mod keymap;
pub mod launch;
pub mod opencode;
pub mod preview;
pub mod recent;
pub mod search;
pub mod settings;
pub mod shell;
pub mod theme;
pub mod tree;
pub mod watch;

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
    xdg_state_home
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| {
            home.map(PathBuf::from)
                .filter(|dir| dir.is_absolute())
                .map(|home| home.join(".local/state"))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_esrch_means_the_process_is_gone() {
        assert!(!probe_says_running(Err(Errno::ESRCH)));
        assert!(probe_says_running(Err(Errno::EPERM)));
        assert!(probe_says_running(Ok(())));
    }

    #[test]
    fn state_home_uses_an_absolute_xdg_state_home() {
        assert_eq!(
            state_home(Some("/state".into()), Some("/home/me".into())),
            Some(PathBuf::from("/state"))
        );
    }

    #[test]
    fn state_home_falls_back_to_home_when_xdg_state_home_is_unset_empty_or_relative() {
        let expected = Some(PathBuf::from("/home/me/.local/state"));

        assert_eq!(state_home(None, Some("/home/me".into())), expected);
        assert_eq!(
            state_home(Some("".into()), Some("/home/me".into())),
            expected
        );
        assert_eq!(
            state_home(Some("state".into()), Some("/home/me".into())),
            expected
        );
    }

    #[test]
    fn state_home_is_none_without_either() {
        assert_eq!(state_home(None, None), None);
        assert_eq!(state_home(Some("relative".into()), Some("".into())), None);
    }
}
