//! xtask: parses the command line, resolves the directory each subcommand acts on, runs
//! check's subcommands in order, and maps the result to an exit code.

use std::env;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::Context;
use clap::Parser;
use xtask::cli::{Cli, Command};
use xtask::{
    docs_gate, docs_map, format, git, install, lint, opencode_sandbox, opencode_test,
    opencode_turn, scrub, setup, step, test, r#try,
};

fn main() -> ExitCode {
    let cli = Cli::parse();

    let (task, result) = match cli.command {
        Command::Check => ("check", current_root().and_then(|root| run_check(&root))),
        Command::DocsGate => ("xtask", run_docs_gate()),
        Command::DocsMap => ("xtask", caller_dir().and_then(|dir| run_docs_map(&dir))),
        Command::Format => ("format", current_root().and_then(|root| format::run(&root))),
        Command::Install => (
            "install",
            current_root().and_then(|root| install::run(&root)),
        ),
        Command::Lint => ("lint", current_root().and_then(|root| lint::run(&root))),
        Command::OpencodeSandbox { command } => (
            "opencode-sandbox",
            current_root().and_then(|root| opencode_sandbox::run(&root, &command)),
        ),
        Command::OpencodeChecks => (
            "test opencode",
            current_root().and_then(|root| opencode_test::run_checks(&root)),
        ),
        Command::OpencodeTurn { args } => ("opencode-turn", opencode_turn::run(&args)),
        Command::Scrub => {
            return report_scrub(
                current_root()
                    .context("not inside a git repo")
                    .and_then(|root| scrub::check(&root)),
            );
        }
        Command::Setup => ("setup", current_root().and_then(|root| setup::run(&root))),
        Command::Test { targets } => (
            "xtask",
            current_root().and_then(|root| test::run(&root, &targets)),
        ),
        Command::Try { dir, args } => (
            "try",
            current_root().and_then(|root| r#try::run(&root, &dir, &args)),
        ),
    };

    result.unwrap_or_else(|err| {
        eprintln!("{task}: {err:#}");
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

/// The root of the git repository containing the directory cargo ran in, wherever in it
/// that was.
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

/// Runs docs-map, scrub, lint and test on `root` in that order, stopping at the first that
/// fails and returning its exit code.
fn run_check(root: &Path) -> anyhow::Result<ExitCode> {
    let checks: &[fn(&Path) -> anyhow::Result<ExitCode>] = &[
        run_docs_map,
        |root| Ok(report_scrub(scrub::check(root))),
        lint::run,
        |root| test::run(root, &[]),
    ];
    step::first_failure(checks.iter().map(|check| check(root)))
}

fn run_docs_gate() -> anyhow::Result<ExitCode> {
    let stdin = io::read_to_string(io::stdin()).context("reading the changed paths from stdin")?;

    let raw_labels = match env::var("PR_LABELS") {
        Ok(raw) => Some(raw),
        Err(env::VarError::NotPresent) => None,
        Err(err) => return Err(err).context("reading PR_LABELS"),
    };
    let labels = docs_gate::labels(raw_labels.as_deref())?;
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();

    let changed: Vec<&str> = stdin
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();

    Ok(match docs_gate::report(&changed, &labels) {
        Some(report) => {
            println!("::error::docs gate: {report}");
            ExitCode::FAILURE
        }
        None => ExitCode::SUCCESS,
    })
}

/// Exits 0 when clean, 1 with one line per hit, and 2 on an error.
fn report_scrub(result: anyhow::Result<Vec<scrub::Hit>>) -> ExitCode {
    match result {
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
