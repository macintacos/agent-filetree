//! `xtask try tui`: an `OpenCode` TUI with this repo's reporter loaded through
//! `OPENCODE_CLI_CONFIG_CONTENT` and the companion built from it first on its `PATH`.
//!
//! Unless the arguments pick another server (`--server <url>`, `--standalone`), the TUI
//! attaches to the shared service, which never reads the CLI config, so the service is neither
//! reconfigured nor restarted. Installs nothing and writes no file.

use std::env;
use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, ExitCode};

use anyhow::Context;

use crate::harness::{self, opencode};

/// The `opencode` command for `args`, run in `dir` with `repo`'s reporter loaded.
#[must_use]
fn command(repo: &Path, dir: &Path, args: &[OsString]) -> Command {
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

/// Checks the opencode CLI's version, builds the companion, then replaces this process with
/// [`command`], the build's directory first on its `PATH`.
///
/// # Errors
///
/// Fails when the opencode CLI's version does not match the shared service's, the companion
/// doesn't build, or opencode cannot start.
pub fn run(repo: &Path, dir: &Path, args: &[OsString]) -> anyhow::Result<ExitCode> {
    opencode::matching_cli_version()?;

    let companion = harness::build_companion(repo)?;
    let path = harness::path_with_companion(&companion, env::var_os("PATH").as_deref())?;

    Err(command(repo, dir, args).env("PATH", path).exec()).context("running opencode")
}
