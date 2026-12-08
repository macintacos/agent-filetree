use std::env;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Parser;
use xtask::cli::{Cli, Command};
use xtask::{docs_map, git};

fn main() -> ExitCode {
    let cli = Cli::parse();

    let result = match cli.command {
        Command::DocsMap => caller_dir().and_then(|dir| run_docs_map(&dir)),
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
        None => Ok(env::current_dir()?),
    }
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
