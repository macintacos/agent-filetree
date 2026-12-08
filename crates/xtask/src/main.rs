//! xtask: parses the command line, runs the command, and maps its result to an exit code.

use std::process::ExitCode;

use clap::Parser;
use xtask::cli::Cli;
use xtask::commands;

fn main() -> ExitCode {
    let command = Cli::parse().command;
    let label = command.label();

    commands::run(command).unwrap_or_else(|err| {
        eprintln!("{label}: {err:#}");
        ExitCode::FAILURE
    })
}
