//! The `xtask` command line.

use std::ffi::OsString;
use std::path::PathBuf;

use clap::{Parser, Subcommand};

use crate::test::Target;

/// The logic behind the repo's mise tasks.
#[derive(Debug, Parser)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

/// An `xtask` subcommand.
#[derive(Debug, Clone, PartialEq, Eq, Subcommand)]
pub enum Command {
    /// Check every doc, pointer file, crate and plugin is on the docs map.
    ///
    /// Prints nothing and exits 0 when the map is complete; otherwise prints one
    /// "docs-map: <gap>" line per gap to stderr and exits 1. Untracked docs count;
    /// the router fences are not read.
    DocsMap,
    /// Fail a pull request that changes a user-visible path but no user doc.
    ///
    /// Reads the changed paths on stdin, one per line, and the PR's labels from `PR_LABELS` as
    /// a JSON array of names (unset means none). Prints nothing and exits 0 when the PR
    /// passes; otherwise prints a `::error::docs gate: <reason>` annotation to stdout and
    /// exits 1. Exits 1 with an "xtask:" line on stderr when stdin can't be read or
    /// `PR_LABELS` isn't a JSON array of strings.
    DocsGate,
    /// Check every fixture under tests/fixtures/ is free of personal data.
    ///
    /// Checks every tracked or untracked regular file under tests/fixtures/ of the repository
    /// it runs in for home paths, email addresses, Authorization headers, password values, git
    /// remote URLs and each non-blank line of .scrub-patterns at the root of the main checkout,
    /// trimmed, as a fixed string, all case-insensitively. Prints nothing and exits 0 when none
    /// matches; otherwise prints one "scrub: <path>:<line>: <class>" line per match to stderr,
    /// never the matched text, and exits 1. Exits 2 outside a git repo, with no fixtures, when
    /// git fails, or when a fixture or .scrub-patterns can't be read as text.
    Scrub,
    /// Start a throwaway private `OpenCode` server with the guards plugin loaded.
    ///
    /// Prints where the server is. With no command, waits for Ctrl-C, SIGTERM or SIGHUP and
    /// exits 0. With one, runs it with the sandbox's env set and exits with its status,
    /// 128 + the signal's number when signalled, or 127 when it cannot start. Teardown deletes
    /// the sandbox's sessions, stops the server and removes the temp root. Never touches the
    /// shared `OpenCode` service.
    OpencodeSandbox {
        /// The command to run inside the sandbox; with none, wait for Ctrl-C
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<OsString>,
    },
    /// Run one cheap-model `OpenCode` turn inside opencode-sandbox.
    ///
    /// Runs opencode run against the sandbox's server, from its project dir, in this
    /// process's place; the turn's NDJSON is the only stdout. `OPENCODE_TURN_MODEL` picks
    /// another model than openai/gpt-6-luna-fast.
    OpencodeTurn {
        /// Arguments for opencode run, such as the prompt
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<OsString>,
    },
    /// Run the live `OpenCode` checks inside opencode-sandbox; `xtask test opencode` runs it.
    #[command(hide = true)]
    OpencodeChecks,
    /// Run the test suites: rust and plugins when none is given.
    Test {
        /// The suites to run, in the order given
        targets: Vec<Target>,
    },
    /// Open an `OpenCode` TUI with this repo's reporter loaded.
    ///
    /// Refuses when the opencode CLI's version differs from the shared service's, or
    /// agent-filetree is not on PATH; otherwise runs opencode in its place.
    Try {
        /// The directory to open the TUI in; the task passes the caller's
        #[arg(long)]
        dir: PathBuf,
        /// Arguments for opencode
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<OsString>,
    },
    /// Run every check: docs-map, scrub, lint and test, in that order.
    ///
    /// Runs them in-process on the repository cargo runs in, stopping at the first that fails
    /// and exiting with its status. Does not run setup, which `mise run check` runs first as
    /// its dependency.
    Check,
    /// Install the pinned tools, register the git hooks, and fetch the Rust and Bun
    /// dependencies.
    ///
    /// Runs `mise install`, whose postinstall hook runs `hk install --mise`, then `cargo fetch
    /// --locked`, then `bun install --frozen-lockfile` in each plugin under plugins/opencode,
    /// stopping at the first that fails and exiting with its status.
    Setup,
    /// Check formatting and lint rules, read-only, through `hk check --all`.
    Lint,
    /// Format all files, formatters only, through `hk fix --all --no-stage`.
    Format,
    /// Install the companion with cargo and print the plugin directories.
    ///
    /// Runs `cargo install --locked --path crates/agent-filetree` in the repo root, which
    /// replaces any agent-filetree in cargo's bin dir (`~/.cargo/bin`, or
    /// `$CARGO_INSTALL_ROOT/bin`), then prints each plugin's directory and the config it
    /// belongs in.
    Install,
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::PathBuf;

    use clap::{CommandFactory, Parser, ValueEnum};

    use super::{Cli, Command, Target};

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn parses_docs_map() {
        let cli = Cli::try_parse_from(["xtask", "docs-map"]).unwrap();

        assert_eq!(cli.command, Command::DocsMap);
    }

    #[test]
    fn parses_docs_gate() {
        let cli = Cli::try_parse_from(["xtask", "docs-gate"]).unwrap();

        assert_eq!(cli.command, Command::DocsGate);
    }

    #[test]
    fn parses_scrub() {
        let cli = Cli::try_parse_from(["xtask", "scrub"]).unwrap();

        assert_eq!(cli.command, Command::Scrub);
    }

    #[test]
    fn parses_test_with_and_without_targets() {
        let without_targets = Cli::try_parse_from(["xtask", "test"]).unwrap();
        let with_targets = Cli::try_parse_from(["xtask", "test", "rust", "plugins"]).unwrap();

        assert_eq!(without_targets.command, Command::Test { targets: vec![] });
        assert_eq!(
            with_targets.command,
            Command::Test {
                targets: vec![Target::Rust, Target::Plugins]
            }
        );
        assert_eq!(
            Cli::try_parse_from(["xtask", "test", "opencode"])
                .unwrap()
                .command,
            Command::Test {
                targets: vec![Target::Opencode]
            }
        );
        assert!(Cli::try_parse_from(["xtask", "test", "nope"]).is_err());
    }

    #[test]
    fn opencode_checks_parses_but_is_hidden() {
        let cli = Cli::try_parse_from(["xtask", "opencode-checks"]).unwrap();
        let help = Cli::command().render_long_help().to_string();

        assert_eq!(cli.command, Command::OpencodeChecks);
        assert!(!help.contains("opencode-checks"), "{help}");
    }

    fn parse_try(args: &[&str]) -> Command {
        let command_line = ["xtask", "try", "--dir", "/d"].iter().chain(args);
        Cli::try_parse_from(command_line).unwrap().command
    }

    fn try_with(args: &[&str]) -> Command {
        Command::Try {
            dir: PathBuf::from("/d"),
            args: args.iter().map(OsString::from).collect(),
        }
    }

    #[test]
    fn parses_try_passing_its_arguments_to_opencode() {
        assert_eq!(
            parse_try(&["--", "--server", "u"]),
            try_with(&["--server", "u"])
        );
        assert_eq!(parse_try(&["--server", "u"]), try_with(&["--server", "u"]));
        assert_eq!(parse_try(&["--version"]), try_with(&["--version"]));
        assert_eq!(parse_try(&[]), try_with(&[]));
    }

    fn parse_opencode_turn(args: &[&str]) -> Vec<OsString> {
        let command_line = ["xtask", "opencode-turn"].iter().chain(args);
        match Cli::try_parse_from(command_line).unwrap().command {
            Command::OpencodeTurn { args } => args,
            other => panic!("parsed as {other:?}"),
        }
    }

    #[test]
    fn parses_opencode_turn_passing_its_arguments_to_opencode_run() {
        assert_eq!(parse_opencode_turn(&["--", "hi"]), ["hi"]);
        assert_eq!(
            parse_opencode_turn(&["--title", "x", "hi"]),
            ["--title", "x", "hi"]
        );
    }

    fn parse_opencode_sandbox(args: &[&str]) -> Vec<OsString> {
        let command_line = ["xtask", "opencode-sandbox"].iter().chain(args);
        match Cli::try_parse_from(command_line).unwrap().command {
            Command::OpencodeSandbox { command } => command,
            other => panic!("parsed as {other:?}"),
        }
    }

    #[test]
    fn parses_opencode_sandbox_with_and_without_a_command() {
        assert_eq!(parse_opencode_sandbox(&[]), Vec::<OsString>::new());
        assert_eq!(
            parse_opencode_sandbox(&["--", "sh", "-c", "x"]),
            ["sh", "-c", "x"]
        );
        assert_eq!(
            parse_opencode_sandbox(&["sh", "-c", "x"]),
            ["sh", "-c", "x"]
        );
    }

    #[test]
    fn parses_the_argumentless_tasks() {
        for (name, command) in [
            ("check", Command::Check),
            ("setup", Command::Setup),
            ("lint", Command::Lint),
            ("format", Command::Format),
            ("install", Command::Install),
        ] {
            assert_eq!(
                Cli::try_parse_from(["xtask", name]).unwrap().command,
                command
            );
            assert!(Cli::try_parse_from(["xtask", name, "extra"]).is_err());
        }
    }

    #[test]
    fn test_help_lists_every_target() {
        let help = Cli::command()
            .find_subcommand_mut("test")
            .unwrap()
            .render_long_help()
            .to_string();

        for target in Target::value_variants() {
            let name = target.to_possible_value().unwrap().get_name().to_owned();
            assert!(
                help.contains(&format!("- {name}:")),
                "{name} missing from:\n{help}"
            );
        }
    }
}
