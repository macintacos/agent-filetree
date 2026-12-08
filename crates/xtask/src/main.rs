//! xtask: parses the command line, resolves the repository each subcommand acts on, runs
//! preflight's steps in order, and maps the result to an exit code.

use std::env;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::Context;
use clap::Parser;
use xtask::checks::{docs_map, scrub};
use xtask::cli::{Cli, Command, Harness, TryCommand};
use xtask::commands::{docs_gate, format, install, lint, setup, test};
use xtask::harness::opencode::{
    live_test as opencode_test, sandbox as opencode_sandbox, tui as r#try, turn as opencode_turn,
};
use xtask::{git, step};

fn main() -> ExitCode {
    let cli = Cli::parse();

    let (task, result) = match cli.command {
        Command::DocsGate => ("xtask", run_docs_gate()),
        Command::Format => ("format", current_root().and_then(|root| format::run(&root))),
        Command::Install => (
            "install",
            current_root().and_then(|root| install::run(&root)),
        ),
        Command::Lint => ("lint", current_root().and_then(|root| lint::run(&root))),
        Command::OpencodeChecks => (
            "test opencode",
            current_root().and_then(|root| opencode_test::run_checks(&root)),
        ),
        Command::Preflight => (
            "preflight",
            current_root().and_then(|root| run_preflight(&root)),
        ),
        Command::Setup => ("setup", current_root().and_then(|root| setup::run(&root))),
        Command::Test { targets } => (
            "xtask",
            current_root().and_then(|root| test::run(&root, &targets)),
        ),
        Command::Try {
            dir,
            target,
            command,
        } => run_try(&dir, target, command),
    };

    result.unwrap_or_else(|err| {
        eprintln!("{task}: {err:#}");
        ExitCode::FAILURE
    })
}

fn run_try(
    dir: &Path,
    target: Harness,
    command: TryCommand,
) -> (&'static str, anyhow::Result<ExitCode>) {
    match (target, command) {
        (Harness::Opencode, TryCommand::Sandbox { command }) => (
            "try sandbox",
            current_root().and_then(|root| opencode_sandbox::run(&root, &command)),
        ),
        (Harness::Opencode, TryCommand::Turn { args }) => ("try turn", opencode_turn::run(&args)),
        (Harness::Opencode, TryCommand::Tui { args }) => (
            "try tui",
            current_root().and_then(|root| r#try::run(&root, dir, &args)),
        ),
    }
}

/// The root of the git repository containing the directory cargo ran in, wherever in it
/// that was.
fn current_root() -> anyhow::Result<PathBuf> {
    let dir = env::current_dir().context("reading the working directory")?;
    git::toplevel(&dir)
}

fn run_docs_map(root: &Path) -> anyhow::Result<ExitCode> {
    let gaps = docs_map::check(root)?;
    for gap in &gaps {
        eprintln!("docs-map: {gap}");
    }

    Ok(if gaps.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// Runs docs-map, scrub, format, lint and test on `root` in that order, stopping at the
/// first that fails and returning its exit code.
fn run_preflight(root: &Path) -> anyhow::Result<ExitCode> {
    let checks: &[fn(&Path) -> anyhow::Result<ExitCode>] = &[
        run_docs_map,
        |root| Ok(report_scrub(scrub::check(root))),
        format::run,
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
