//! `xtask preflight` end to end. Every fixture here fails at docs-map or scrub: past them,
//! `preflight` spawns hk and `cargo test --workspace`, so a passing fixture would run them
//! from inside the test.

use std::process::Command;

use crate::support::{docs_fixture, write};

#[test]
fn stops_at_the_first_step_that_fails() {
    let repo = docs_fixture();
    write(repo.path(), "docs/stray.md", "# Stray\n");

    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("preflight")
        .current_dir(repo.path())
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "docs-map: docs/stray.md is missing from the landscape in docs/agents/documentation-rules.md\n"
    );
}

#[test]
fn exits_with_the_status_of_the_step_that_failed() {
    let repo = docs_fixture();

    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("preflight")
        .current_dir(repo.path())
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "scrub: found no fixtures under tests/fixtures/\n"
    );
}
