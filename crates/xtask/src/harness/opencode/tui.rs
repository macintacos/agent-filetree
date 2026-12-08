//! `xtask try tui`: an `OpenCode` TUI with this repo's reporter loaded through
//! `OPENCODE_CLI_CONFIG_CONTENT`.
//!
//! Unless the arguments pick another server (`--server <url>`, `--standalone`), the TUI
//! attaches to the shared service, which never reads the CLI config, so the service is neither
//! reconfigured nor restarted. Writes no file.

use std::ffi::{OsStr, OsString};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, ExitCode};
use std::{env, fs};

use anyhow::Context;

use crate::harness::opencode;

/// The `opencode` command for `args`, run in `dir` with `repo`'s reporter loaded.
#[must_use]
pub fn command(repo: &Path, dir: &Path, args: &[OsString]) -> Command {
    let mut command = Command::new("opencode");
    command
        .args(args)
        .env(
            "OPENCODE_CLI_CONFIG_CONTENT",
            opencode::cli_config_content(repo),
        )
        .current_dir(dir);
    command
}

/// Checks the preconditions, then replaces this process with [`command`].
///
/// # Errors
///
/// Fails when the opencode CLI's version does not match the shared service's, agent-filetree
/// (the reporter's default command) is not on `PATH`, or opencode cannot start.
pub fn run(repo: &Path, dir: &Path, args: &[OsString]) -> anyhow::Result<ExitCode> {
    opencode::matching_cli_version()?;

    if !on_path("agent-filetree", env::var_os("PATH").as_deref()) {
        anyhow::bail!("agent-filetree is not on PATH; run mise run install");
    }

    Err(command(repo, dir, args).exec()).context("running opencode")
}

/// Whether some entry of `path` holds an executable regular file `name`.
fn on_path(name: &str, path: Option<&OsStr>) -> bool {
    path.into_iter().flat_map(env::split_paths).any(|dir| {
        fs::metadata(dir.join(name))
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use super::on_path;

    #[test]
    fn on_path_finds_only_executable_files() {
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("bin");
        fs::create_dir(&bin).unwrap();
        for (name, mode) in [("exe", 0o755), ("plain", 0o644)] {
            fs::write(bin.join(name), "").unwrap();
            fs::set_permissions(bin.join(name), fs::Permissions::from_mode(mode)).unwrap();
        }
        let path = std::env::join_paths(["/nonexistent".as_ref(), bin.as_path()]).unwrap();

        assert!(on_path("exe", Some(&path)));
        assert!(!on_path("plain", Some(&path)));
        assert!(!on_path("missing", Some(&path)));
        assert!(!on_path("exe", None));
    }
}
