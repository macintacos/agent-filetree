//! `xtask release-notes` against this repo's own changelog and version.

use std::process::{Command, Output};

fn release_notes(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("release-notes")
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap()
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
