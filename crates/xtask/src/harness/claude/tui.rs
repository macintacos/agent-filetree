//! `xtask try tui -t claude`: an interactive Claude Code with this repo's plugin loaded
//! through `--plugin-dir` and the companion built from it first on its `PATH`.
//!
//! Sets nothing else, so Claude Code reads the caller's config or the `CLAUDE_CONFIG_DIR` the
//! caller set. Installs nothing and writes no config.

use std::env;
use std::ffi::{OsStr, OsString};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, ExitCode};

use anyhow::Context;

/// What the `claude` command is built from.
#[derive(Debug, Clone, Copy)]
struct Launch<'a> {
    repo: &'a Path,
    companion: &'a Path,
    dir: &'a Path,
    path: Option<&'a OsStr>,
    args: &'a [OsString],
}

/// `claude --plugin-dir <repo>/plugins/claude <args>`, run in `dir` with the companion's
/// directory first on `PATH`.
fn command(launch: &Launch<'_>) -> anyhow::Result<Command> {
    let mut command = Command::new("claude");
    command
        .arg("--plugin-dir")
        .arg(super::plugin_dir(launch.repo))
        .args(launch.args)
        .env(
            "PATH",
            super::path_with_companion(launch.companion, launch.path)?,
        )
        .current_dir(launch.dir);
    Ok(command)
}

/// Fails unless `rex_block`, the caller's `REX_BLOCK`, is set and non-empty.
fn require_rex(rex_block: Option<&OsStr>) -> anyhow::Result<()> {
    anyhow::ensure!(
        rex_block.is_some_and(|block| !block.is_empty()),
        "the companion needs a Rex pane, and REX_BLOCK is unset or empty"
    );
    Ok(())
}

/// Checks for Rex, builds the companion, then replaces this process with [`command`].
///
/// # Errors
///
/// Fails outside Rex, when the companion doesn't build, or when claude cannot start.
pub fn run(repo: &Path, dir: &Path, args: &[OsString]) -> anyhow::Result<ExitCode> {
    require_rex(env::var_os("REX_BLOCK").as_deref())?;

    let companion = super::build_companion(repo)?;

    let path = env::var_os("PATH");
    let launch = Launch {
        repo,
        companion: &companion,
        dir,
        path: path.as_deref(),
        args,
    };

    Err(command(&launch)?.exec()).context("running claude")
}

#[cfg(test)]
mod tests {
    use std::ffi::{OsStr, OsString};
    use std::path::Path;

    use super::{Launch, command, require_rex};

    #[test]
    fn command_runs_claude_with_the_plugin_and_the_build_first_on_path() {
        let path = OsString::from("/usr/bin:/bin");
        let args = [OsString::from("--resume"), OsString::from("s1")];
        let launch = Launch {
            repo: Path::new("/r"),
            companion: Path::new("/r/target/debug/agent-filetree"),
            dir: Path::new("/d"),
            path: Some(&path),
            args: &args,
        };

        let command = command(&launch).unwrap();

        assert_eq!(command.get_program(), "claude");
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            ["--plugin-dir", "/r/plugins/claude", "--resume", "s1"]
        );
        assert_eq!(
            command.get_envs().collect::<Vec<_>>(),
            [(
                OsStr::new("PATH"),
                Some(OsStr::new("/r/target/debug:/usr/bin:/bin"))
            )]
        );
        assert_eq!(command.get_current_dir(), Some(Path::new("/d")));
    }

    #[test]
    fn the_companion_needs_a_rex_pane() {
        require_rex(Some(OsStr::new("block:1"))).unwrap();
        for rex_block in [None, Some(OsStr::new(""))] {
            let err = require_rex(rex_block).unwrap_err();
            assert!(err.to_string().contains("needs a Rex pane"), "{err}");
        }
    }
}
