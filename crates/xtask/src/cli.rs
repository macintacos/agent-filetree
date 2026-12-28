//! The `xtask` command line.

use std::ffi::OsString;
use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};

use crate::commands::test::Target;

/// The logic behind the repo's mise tasks.
#[derive(Debug, Parser)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

/// An `xtask` subcommand.
#[derive(Debug, Clone, PartialEq, Eq, Subcommand)]
pub enum Command {
    /// Fail a pull request that changes a user-visible path but no user doc.
    ///
    /// Reads the changed paths on stdin, one per line, and the PR's labels from `PR_LABELS` as
    /// a JSON array of names (unset means none). Prints nothing and exits 0 when the PR
    /// passes; otherwise prints a `::error::docs gate: <reason>` annotation to stdout and
    /// exits 1. Exits 1 with an "xtask:" line on stderr when stdin can't be read or
    /// `PR_LABELS` isn't a JSON array of strings.
    DocsGate,
    /// Merge a release's pull request, tag the merged commit, and check what that publishes.
    ///
    /// Run it with the pull request's branch checked out, or a commit of `main` when nothing is
    /// left to merge. Merges once the pull request's checks pass, only when it changes nothing
    /// but the version files and `CHANGELOG.md` and has every commit of `main`. Pushes the tag
    /// once `CI` passes on the merged commit, waits for the `Release` run, then checks the
    /// release's notes, archives, checksums and an install with mise. Exits 1 with a "release:"
    /// line on stderr at the first step that fails. Run again, it goes on from there. Needs
    /// `gh`, `mise` and `shasum`.
    Release {
        /// The tag to publish, such as v0.1.0; it must match the version in `Cargo.toml`
        tag: String,
        /// Seconds between two looks at GitHub
        #[arg(long, default_value_t = 15)]
        interval: u64,
        /// Seconds to wait for a workflow run before giving up
        #[arg(long, default_value_t = 3600)]
        limit: u64,
    },
    /// Print a release's notes, after checking its versions agree.
    ///
    /// Prints the section `CHANGELOG.md` has for the version in `Cargo.toml`. Exits 1 with a
    /// "release-notes:" line on stderr when `TAG` isn't `v<version>`, the Claude Code plugin's
    /// `plugin.json` has another version or none, or the section is missing or blank.
    ReleaseNotes {
        /// The tag being released, such as v0.1.0; with none, no tag is checked
        tag: Option<String>,
    },
    /// Run the live `OpenCode` checks inside `try sandbox`; `xtask test opencode` runs it.
    #[command(hide = true)]
    OpencodeChecks,
    /// Run the test suites: rust and plugins when none is given.
    Test {
        /// The suites to run, in the order given
        targets: Vec<Target>,
    },
    /// Try the companion against a harness: a private sandbox, one turn in it, or a TUI.
    ///
    /// Local only: needs the harness's CLI and model credentials.
    Try {
        /// The caller's directory, where `tui` opens; the task passes it
        #[arg(long)]
        dir: PathBuf,
        /// The harness to drive
        #[arg(short, long, value_enum, global = true, default_value_t = Harness::Opencode)]
        target: Harness,
        #[command(subcommand)]
        command: TryCommand,
    },
    /// Run every step before a push: docs-map, scrub, format, lint and test, in that order.
    ///
    /// Runs them on the repository cargo runs in, stopping at the first that fails and exiting
    /// with its status. docs-map checks that every doc, pointer file, crate and plugin is on the
    /// doc landscape, printing one "docs-map: <gap>" line per gap. scrub checks every fixture
    /// under tests/fixtures/ for home paths, email addresses, Authorization headers, password
    /// values, git remote URLs and each non-blank line of .scrub-patterns at the root of the main
    /// checkout, printing one "scrub: <path>:<line>: <class>" line per match, never the matched
    /// text, and exiting 1, or a "scrub: <error>" line and exiting 2. format rewrites files
    /// through `hk fix --all --no-stage`. Does not run setup, which `mise run preflight` runs
    /// first as its dependency.
    Preflight,
    /// Install the pinned tools, register the git hooks, and fetch the Rust and Bun
    /// dependencies.
    ///
    /// Runs `mise install`, whose postinstall hook runs `hk install --mise`, then `cargo fetch
    /// --locked`, then `bun install --frozen-lockfile` in each Bun package under plugins/,
    /// stopping at the first that fails and exiting with its status.
    Setup,
    /// Run the linters, read-only, through `hk check --all`.
    Lint,
    /// Format all files, formatters only, through `hk fix --all --no-stage`.
    Format,
    /// Install the companion with cargo and print the plugin directories.
    ///
    /// Runs `cargo install --locked --path crates/agent-filetree` in the repo root, which
    /// replaces any agent-filetree in cargo's bin dir (`~/.cargo/bin`, or
    /// `$CARGO_INSTALL_ROOT/bin`), then prints each plugin's directory and the config it
    /// belongs in.
    Build,
}

impl Command {
    /// The prefix of this command's error messages.
    #[must_use]
    pub const fn label(&self) -> &'static str {
        match self {
            Self::DocsGate | Self::Test { .. } => "xtask",
            Self::Release { .. } => "release",
            Self::ReleaseNotes { .. } => "release-notes",
            Self::OpencodeChecks => "test opencode",
            Self::Preflight => "preflight",
            Self::Setup => "setup",
            Self::Lint => "lint",
            Self::Format => "format",
            Self::Build => "build",
            Self::Try { command, .. } => match command {
                TryCommand::Sandbox { .. } => "try sandbox",
                TryCommand::Turn { .. } => "try turn",
                TryCommand::Tui { .. } => "try tui",
            },
        }
    }
}

/// The agent harness a `try` subcommand drives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Harness {
    Opencode,
    Claude,
}

/// A `try` subcommand.
#[derive(Debug, Clone, PartialEq, Eq, Subcommand)]
pub enum TryCommand {
    /// Start a throwaway private server.
    ///
    /// Prints where the server is. With no command, waits for Ctrl-C, SIGTERM or SIGHUP and
    /// exits 0. With one, runs it with the sandbox's env set and exits with its status,
    /// 128 + the signal's number when signalled, or 127 when it cannot start. Teardown deletes
    /// the sandbox's sessions, stops the server and removes the temp root. Never touches the
    /// shared `OpenCode` service. `OpenCode` only.
    Sandbox {
        /// The command to run inside the sandbox; with none, wait for Ctrl-C
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<OsString>,
    },
    /// Run one cheap-model turn inside `try sandbox`.
    ///
    /// Runs opencode run against the sandbox's server, from its project dir, in this
    /// process's place; the turn's NDJSON is the only stdout. `OPENCODE_TURN_MODEL` picks
    /// another model than openai/gpt-6-luna-fast. `OpenCode` only.
    Turn {
        /// Arguments for opencode run, such as the prompt
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<OsString>,
    },
    /// Open an agent's TUI with this repo's plugin loaded.
    ///
    /// For opencode, refuses when the opencode CLI's version differs from the shared
    /// service's, builds the companion, then runs opencode in its place with the build first on
    /// PATH. With no `--server`, it attaches to the shared service.
    ///
    /// For claude, refuses outside Rex, builds the companion, then runs `claude --plugin-dir
    /// plugins/claude` in its place with the build first on PATH.
    Tui {
        /// Arguments for opencode or claude
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<OsString>,
    },
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::PathBuf;

    use clap::{CommandFactory, Parser, ValueEnum};

    use super::{Cli, Command, Harness, Target, TryCommand};

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn parses_docs_gate() {
        let cli = Cli::try_parse_from(["xtask", "docs-gate"]).unwrap();

        assert_eq!(cli.command, Command::DocsGate);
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
        assert_eq!(
            Cli::try_parse_from(["xtask", "test", "claude"])
                .unwrap()
                .command,
            Command::Test {
                targets: vec![Target::Claude]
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

    fn parse_try_target(args: &[&str]) -> (Harness, TryCommand) {
        let command_line = ["xtask", "try", "--dir", "/d"].iter().chain(args);
        match Cli::try_parse_from(command_line).unwrap().command {
            Command::Try {
                dir,
                target,
                command,
            } => {
                assert_eq!(dir, PathBuf::from("/d"));
                (target, command)
            }
            other => panic!("parsed as {other:?}"),
        }
    }

    fn parse_try(args: &[&str]) -> TryCommand {
        let (target, command) = parse_try_target(args);
        assert_eq!(target, Harness::Opencode);
        command
    }

    #[test]
    fn parses_try_tui_with_the_claude_target() {
        let tui = |args: &[&str]| {
            (
                Harness::Claude,
                TryCommand::Tui {
                    args: os_strings(args),
                },
            )
        };

        for flag in ["-t", "--target"] {
            assert_eq!(parse_try_target(&["tui", flag, "claude"]), tui(&[]));
            assert_eq!(
                parse_try_target(&["tui", flag, "claude", "--", "--resume", "s1"]),
                tui(&["--resume", "s1"])
            );
            assert_eq!(
                parse_try_target(&["tui", flag, "claude", "--resume", "s1"]),
                tui(&["--resume", "s1"])
            );
        }
    }

    fn os_strings(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    #[test]
    fn parses_try_tui_passing_its_arguments_to_opencode() {
        let tui = |args: &[&str]| TryCommand::Tui {
            args: os_strings(args),
        };

        assert_eq!(
            parse_try(&["tui", "--", "--server", "u"]),
            tui(&["--server", "u"])
        );
        assert_eq!(
            parse_try(&["tui", "--server", "u"]),
            tui(&["--server", "u"])
        );
        assert_eq!(parse_try(&["tui", "--version"]), tui(&["--version"]));
        assert_eq!(parse_try(&["tui"]), tui(&[]));
    }

    #[test]
    fn parses_try_turn_passing_its_arguments_to_opencode_run() {
        let turn = |args: &[&str]| TryCommand::Turn {
            args: os_strings(args),
        };

        assert_eq!(parse_try(&["turn", "--", "hi"]), turn(&["hi"]));
        assert_eq!(
            parse_try(&["turn", "--session", "s", "hi"]),
            turn(&["--session", "s", "hi"])
        );
        assert_eq!(
            parse_try(&["turn", "--title", "x", "hi"]),
            turn(&["--title", "x", "hi"])
        );
    }

    #[test]
    fn parses_try_sandbox_with_and_without_a_command() {
        let sandbox = |command: &[&str]| TryCommand::Sandbox {
            command: os_strings(command),
        };

        assert_eq!(parse_try(&["sandbox"]), sandbox(&[]));
        assert_eq!(
            parse_try(&["sandbox", "--", "sh", "-c", "x"]),
            sandbox(&["sh", "-c", "x"])
        );
        assert_eq!(
            parse_try(&["sandbox", "sh", "-c", "x"]),
            sandbox(&["sh", "-c", "x"])
        );
    }

    #[test]
    fn parses_the_target_before_the_pass_through_arguments() {
        for flag in ["-t", "--target"] {
            assert_eq!(
                parse_try(&["turn", flag, "opencode", "hi"]),
                TryCommand::Turn {
                    args: os_strings(&["hi"])
                }
            );
            assert_eq!(
                parse_try(&["tui", flag, "opencode", "--server", "u"]),
                TryCommand::Tui {
                    args: os_strings(&["--server", "u"]),
                }
            );
            assert_eq!(
                parse_try(&["sandbox", flag, "opencode", "--", "sh"]),
                TryCommand::Sandbox {
                    command: os_strings(&["sh"]),
                }
            );
        }
        assert!(
            Cli::try_parse_from(["xtask", "try", "--dir", "/d", "turn", "-t", "nope"]).is_err()
        );
    }

    #[test]
    fn parses_the_documented_sandboxed_tui_command() {
        assert_eq!(
            parse_try(&["tui", "--server", "http://x"]),
            TryCommand::Tui {
                args: os_strings(&["--server", "http://x"]),
            }
        );
        assert_eq!(
            parse_try(&[
                "sandbox",
                "--",
                "sh",
                "-c",
                "cd d && exec \"$0\" tui --server u",
                "/r/try"
            ]),
            TryCommand::Sandbox {
                command: os_strings(&["sh", "-c", "cd d && exec \"$0\" tui --server u", "/r/try"]),
            }
        );
    }

    #[test]
    fn try_needs_a_subcommand() {
        let err = Cli::try_parse_from(["xtask", "try", "--dir", "/d"]).unwrap_err();

        assert_eq!(err.kind(), clap::error::ErrorKind::MissingSubcommand);
    }

    #[test]
    fn parses_the_argumentless_tasks() {
        for (name, command) in [
            ("preflight", Command::Preflight),
            ("setup", Command::Setup),
            ("lint", Command::Lint),
            ("format", Command::Format),
            ("build", Command::Build),
        ] {
            assert_eq!(
                Cli::try_parse_from(["xtask", name]).unwrap().command,
                command
            );
            assert!(Cli::try_parse_from(["xtask", name, "extra"]).is_err());
        }
    }

    #[test]
    fn labels_name_the_task_in_error_messages() {
        let try_ = |command| Command::Try {
            dir: PathBuf::new(),
            target: Harness::Opencode,
            command,
        };
        for (command, label) in [
            (Command::DocsGate, "xtask"),
            (
                Command::Release {
                    tag: String::new(),
                    interval: 0,
                    limit: 0,
                },
                "release",
            ),
            (Command::ReleaseNotes { tag: None }, "release-notes"),
            (Command::OpencodeChecks, "test opencode"),
            (Command::Test { targets: vec![] }, "xtask"),
            (Command::Preflight, "preflight"),
            (Command::Setup, "setup"),
            (Command::Lint, "lint"),
            (Command::Format, "format"),
            (Command::Build, "build"),
            (try_(TryCommand::Sandbox { command: vec![] }), "try sandbox"),
            (try_(TryCommand::Turn { args: vec![] }), "try turn"),
            (try_(TryCommand::Tui { args: vec![] }), "try tui"),
        ] {
            assert_eq!(command.label(), label);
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
