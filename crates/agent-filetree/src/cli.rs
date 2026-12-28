//! The companion's command-line flags and its `hook` and `setup` subcommands.

use std::path::PathBuf;

use clap::{Parser, Subcommand};
use tracing::level_filters::LevelFilter;

use agent_filetree::version::Version;

/// A terminal file tree that follows a coding agent's session.
#[derive(Debug, Parser)]
#[command(version = Version::OWN.to_string(), long_version = Version::OWN.with_url())]
pub struct Cli {
    /// The terminal pane this companion follows; inside Rex, quitting focuses it. Without
    /// it, follows the most recently active `OpenCode` root session under `--root`.
    #[arg(long, value_name = "ID")]
    pub pane: Option<String>,
    /// Exit when this process exits.
    // kill(0) or a negative pid would probe a process group, not one process.
    #[arg(long, value_name = "PID", value_parser = clap::value_parser!(i32).range(1..))]
    pub parent_pid: Option<i32>,
    /// The directory the tree shows.
    #[arg(long, value_name = "DIR", default_value = ".")]
    pub root: PathBuf,
    // Not a doc comment: pedantic `doc_markdown` flags `OpenCode`, and backticks would show in --help.
    #[arg(
        long,
        value_name = "PATH",
        help = "The OpenCode service file to read instead of the default"
    )]
    pub service_file: Option<PathBuf>,
    /// How much to write to the log file: off, error, warn, info, debug or trace.
    #[arg(long, value_name = "LEVEL", default_value = "info")]
    pub log_level: LevelFilter,
    #[command(subcommand)]
    pub command: Option<Command>,
}

/// What to run instead of the tree.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Read one Claude Code hook payload on stdin and record the tool call it describes
    Hook,
    // Not a doc comment, for the same reason as `service_file`'s help.
    #[command(about = "Register the plugins with OpenCode and Claude Code, asking first")]
    Setup,
}

#[cfg(test)]
mod tests {
    use std::assert_matches;
    use std::path::Path;

    use clap::{CommandFactory, Parser};
    use tracing::level_filters::LevelFilter;

    use super::{Cli, Command};

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn parses_every_flag() {
        let cli = Cli::try_parse_from([
            "agent-filetree",
            "--pane",
            "pane-7",
            "--parent-pid",
            "42",
            "--root",
            "/srv/project",
            "--service-file",
            "/srv/opencode.json",
            "--log-level",
            "debug",
        ])
        .unwrap();

        assert_eq!(cli.pane.as_deref(), Some("pane-7"));
        assert_eq!(cli.parent_pid, Some(42));
        assert_eq!(cli.root, Path::new("/srv/project"));
        assert_eq!(
            cli.service_file.as_deref(),
            Some(Path::new("/srv/opencode.json"))
        );
        assert_eq!(cli.log_level, LevelFilter::DEBUG);
    }

    #[test]
    fn defaults_root_to_the_current_directory_and_logs_at_info() {
        let cli = Cli::try_parse_from(["agent-filetree"]).unwrap();

        assert_eq!(cli.root, Path::new("."));
        assert_eq!(cli.log_level, LevelFilter::INFO);
        assert!(cli.command.is_none());
    }

    #[test]
    fn parses_the_hook_subcommand() {
        let cli = Cli::try_parse_from(["agent-filetree", "hook"]).unwrap();

        assert_matches!(cli.command, Some(Command::Hook));
    }

    #[test]
    fn rejects_a_parent_pid_below_one() {
        assert!(Cli::try_parse_from(["agent-filetree", "--parent-pid", "0"]).is_err());
    }

    #[test]
    fn rejects_an_unknown_log_level() {
        assert!(Cli::try_parse_from(["agent-filetree", "--log-level", "loud"]).is_err());
    }
}
