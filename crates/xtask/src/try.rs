//! `xtask try`: an `OpenCode` TUI with this repo's reporter loaded through
//! `OPENCODE_CLI_CONFIG_CONTENT`.
//!
//! Unless the arguments pick another server (`--server <url>`, `--standalone`), the TUI
//! attaches to the shared service, which never reads the CLI config, so the service is neither
//! reconfigured nor restarted. Writes no file.

use std::env;
use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, ExitCode};

use crate::opencode;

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

    if !opencode::on_path("agent-filetree", env::var_os("PATH").as_deref()) {
        anyhow::bail!("agent-filetree is not on PATH; run mise run install");
    }

    let err = command(repo, dir, args).exec();

    Err(anyhow::Error::new(err).context("running opencode"))
}
