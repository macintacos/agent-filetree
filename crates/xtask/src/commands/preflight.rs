//! `xtask preflight`: every step before a push, stopping at the first that fails.

use std::fmt;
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
    // docs-map and scrub first: tests/it fail preflight at them, so it never spawns hk or
    // `cargo nextest`.
    let checks: &[fn(&Path) -> anyhow::Result<ExitCode>] = &[
        |root| docs_map::check(root).map(|gaps| report("docs-map", &gaps)),
        |root| Ok(report_scrub(scrub::check(root))),
        format::run,
        lint::run,
        |root| test::run(root, &[]),
    ];
    step::first_failure(checks.iter().map(|check| check(root)))
}

/// Prints one `<label>: <finding>` line per finding, and exits 0 only when there are none.
fn report(label: &str, findings: &[impl fmt::Display]) -> ExitCode {
    for finding in findings {
        eprintln!("{label}: {finding}");
    }

    if findings.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Exits 0 when clean, 1 with one line per hit, and 2 on an error.
fn report_scrub(result: anyhow::Result<Vec<scrub::Hit>>) -> ExitCode {
    match result {
        Ok(hits) => report("scrub", &hits),
        Err(err) => {
            eprintln!("scrub: {err:#}");
            ExitCode::from(2)
        }
    }
}
