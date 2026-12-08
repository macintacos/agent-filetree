//! The `xtask` command line.

use clap::{Parser, Subcommand};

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
}

#[cfg(test)]
mod tests {
    use clap::{CommandFactory, Parser};

    use super::{Cli, Command};

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn parses_docs_map() {
        let cli = Cli::try_parse_from(["xtask", "docs-map"]).unwrap();

        assert_eq!(cli.command, Command::DocsMap);
    }
}
