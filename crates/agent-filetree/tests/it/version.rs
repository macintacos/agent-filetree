use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use agent_filetree::version::Version;

use crate::support::{git, isolated_command};

#[test]
fn version_prints_without_touching_the_terminal() {
    // An exact stdout match also proves `ratatui::try_init` never ran: it writes the alternate-screen escape to stdout.
    let output = Command::new(env!("CARGO_BIN_EXE_agent-filetree"))
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .unwrap();

    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        format!("agent-filetree {}\n", Version::OWN.with_url()),
    );
}

#[test]
fn a_build_from_a_checkout_knows_its_commit() {
    let printed = |args: &[&str]| {
        let output = git(Path::new(env!("CARGO_MANIFEST_DIR")), args);
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };

    assert_eq!(
        Version::OWN.commit.unwrap(),
        printed(&["rev-parse", "HEAD"])
    );
    // Git prints no name in a clone without tags.
    assert_eq!(
        Version::OWN.described.unwrap_or_default(),
        printed(&["describe", "--tags", "--match", "v*"]),
    );
}

#[test]
fn an_archive_holds_the_commit_it_was_made_from() {
    const STAMP: &str = "crates/agent-filetree/commit.txt";
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let repo = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let output = git(repo.path(), args);
        assert!(output.status.success(), "git {args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    fs::create_dir_all(repo.path().join(STAMP).parent().unwrap()).unwrap();
    for file in [".gitattributes", STAMP] {
        fs::copy(root.join(file), repo.path().join(file)).unwrap();
    }
    run(&["init", "-q"]);
    run(&["add", "."]);
    run(&["commit", "-qm", "one"]);
    run(&["tag", "v0.1.0"]);

    run(&["archive", "-o", "archive.tar", "HEAD", STAMP]);
    let unpacked = isolated_command("tar", repo.path())
        .args(["-xOf", "archive.tar", STAMP])
        .output()
        .unwrap();

    assert_eq!(
        String::from_utf8(unpacked.stdout).unwrap(),
        format!("{}v0.1.0\n", run(&["rev-parse", "HEAD"])),
    );
}
