use std::fs;
use std::path::Path;
use std::process::{Command, Output};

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
