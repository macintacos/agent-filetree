use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use regex::Regex;

fn release_notes(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("release-notes")
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap()
}

fn workflow() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.github/workflows/release.yml");
    fs::read_to_string(path).unwrap()
}

/// The lines of the job `name`, up to the next job.
fn job<'a>(text: &'a str, name: &str) -> Vec<&'a str> {
    let header = format!("  {name}:");
    text.lines()
        .skip_while(|line| *line != header)
        .skip(1)
        .take_while(|line| line.trim().is_empty() || line.starts_with("   "))
        .collect()
}

#[test]
fn the_repo_has_notes_for_its_version() {
    let output = release_notes(&[]);

    assert!(output.status.success(), "{output:?}");
    assert!(!output.stdout.trim_ascii().is_empty(), "{output:?}");
}

#[test]
fn a_tag_for_another_version_exits_1_naming_both() {
    let output = release_notes(&["v9.9.9"]);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    assert!(stderr.contains("v9.9.9"), "{stderr}");
    assert!(stderr.contains(env!("CARGO_PKG_VERSION")), "{stderr}");
}

#[test]
fn the_workflow_pins_every_action_to_a_commit_sha() {
    let text = workflow();
    let pinned = Regex::new(r"uses: [^@\s]+@[0-9a-f]{40}(\s|$)").unwrap();

    let uses: Vec<_> = text.lines().filter(|line| line.contains("uses:")).collect();
    assert!(uses.len() > 1, "{uses:?}");
    for line in uses {
        assert!(pinned.is_match(line), "{line}");
    }
}

#[test]
fn no_checkout_leaves_its_token_behind() {
    let text = workflow();

    let checkouts = text.matches("actions/checkout@").count();
    assert!(checkouts >= 1);
    assert_eq!(
        text.matches("persist-credentials: false").count(),
        checkouts
    );
}

#[test]
fn only_the_publish_job_can_write_and_only_on_a_pushed_tag() {
    let text = workflow();
    let publish = job(&text, "publish");

    assert_eq!(text.matches("contents: write").count(), 1);
    assert!(publish.contains(&"      contents: write"), "{publish:?}");
    assert!(
        publish.contains(&"    if: github.event_name == 'push'"),
        "{publish:?}"
    );
}

/// A cache another run wrote could poison a released binary.
#[test]
fn the_workflow_uses_no_cache() {
    for line in workflow().lines() {
        assert!(!line.contains("cache"), "{line}");
    }
}
