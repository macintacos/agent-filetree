//! The `xtask` command line.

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
    DocsMap,
    /// Run the test suites: every target when none is given.
    Test { targets: Vec<Target> },
}

#[cfg(test)]
mod tests {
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
    fn parses_test_with_and_without_targets() {
        let bare = Cli::try_parse_from(["xtask", "test"]).unwrap();
        let some = Cli::try_parse_from(["xtask", "test", "rust", "try"]).unwrap();

        assert_eq!(bare.command, Command::Test { targets: vec![] });
        assert_eq!(
            some.command,
            Command::Test {
                targets: vec![Target::Rust, Target::Try]
            }
        );
        assert!(Cli::try_parse_from(["xtask", "test", "nope"]).is_err());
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
