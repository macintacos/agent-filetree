//! `xtask preflight`: every step before a push, stopping at the first that fails.

use std::path::Path;
use std::process::ExitCode;

use crate::checks::{docs_map, scrub};
use crate::commands::{format, lint, test};
use crate::step;

/// Runs docs-map, scrub, format, lint and test on `root` in that order, stopping at the
/// first that fails and returning its exit code.
///
/// # Errors
///
/// Fails when docs-map fails or a step cannot start.
pub fn run(root: &Path) -> anyhow::Result<ExitCode> {
    let checks: &[fn(&Path) -> anyhow::Result<ExitCode>] = &[
        run_docs_map,
        |root| Ok(report_scrub(scrub::check(root))),
        format::run,
        lint::run,
        |root| test::run(root, &[]),
    ];
    step::first_failure(checks.iter().map(|check| check(root)))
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
