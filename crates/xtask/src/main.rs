//! xtask: parses the command line, runs the command, and maps its result to an exit code.

use std::process::ExitCode;

use clap::Parser;
use xtask::cli::Cli;
use xtask::commands;

fn main() -> ExitCode {
    let (task, result) = commands::run(Cli::parse().command);

    result.unwrap_or_else(|err| {
        eprintln!("{task}: {err:#}");
        ExitCode::FAILURE
    })
}
