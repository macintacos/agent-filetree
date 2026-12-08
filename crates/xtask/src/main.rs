//! xtask: parses the command line, resolves the directory each subcommand acts on, and maps
//! its result to an exit code.

use std::env;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::Context;
use clap::Parser;
use xtask::cli::{Cli, Command};
use xtask::{docs_map, git, scrub, test};

fn main() -> ExitCode {
    let cli = Cli::parse();

    let result = match cli.command {
        Command::DocsMap => caller_dir().and_then(|dir| run_docs_map(&dir)),
        Command::Scrub => Ok(run_scrub()),
        Command::Test { targets } => current_root().and_then(|root| test::run(&root, &targets)),
    };

    result.unwrap_or_else(|err| {
        eprintln!("xtask: {err:#}");
        ExitCode::FAILURE
    })
}

/// The directory the user ran the task from: mise runs a task from the repo root and passes
/// the caller's directory in `MISE_ORIGINAL_CWD`.
fn caller_dir() -> anyhow::Result<PathBuf> {
    match env::var_os("MISE_ORIGINAL_CWD") {
        Some(dir) => Ok(PathBuf::from(dir)),
        None => working_dir(),
    }
}

/// The repository cargo ran in, which the task forwarder makes the repo root.
fn current_root() -> anyhow::Result<PathBuf> {
    git::toplevel(&working_dir()?)
}

fn working_dir() -> anyhow::Result<PathBuf> {
    env::current_dir().context("reading the working directory")
}

fn run_docs_map(dir: &Path) -> anyhow::Result<ExitCode> {
    let root = git::toplevel(dir)?;
    let gaps = docs_map::check(&root)?;
    for gap in &gaps {
        eprintln!("docs-map: {gap}");
    }

    Ok(if gaps.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// Exits 0 when clean, 1 with one line per hit, and 2 on an error.
fn run_scrub() -> ExitCode {
    match caller_dir().and_then(|dir| scrub::check(&dir)) {
        Ok(hits) => {
            for hit in &hits {
                eprintln!("scrub: {hit}");
            }

            if hits.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(err) => {
            eprintln!("scrub: {err:#}");
            ExitCode::from(2)
        }
    }
}
