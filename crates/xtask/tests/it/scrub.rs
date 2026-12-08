use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::support::{git, scrub_fixture, write};

const SECRETS: &[&str] = &[
    "zzplanthost",
    "zz.plant(host",
    "someone",
    "hunter2",
    "bearer",
    "example.com",
];

/// Runs `xtask scrub` in `dir`, asserting it prints nothing to stdout and never echoes a
/// planted pattern or matched text.
fn scrub(dir: &Path) -> Output {
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("scrub")
        .current_dir(dir)
        .output()
        .unwrap();

    assert!(output.stdout.is_empty(), "stdout: {output:?}");
    for stream in [&output.stdout, &output.stderr] {
        let text = String::from_utf8_lossy(stream).to_lowercase();
        for secret in SECRETS {
            assert!(!text.contains(secret), "{secret} leaked: {text}");
        }
    }

    output
}

fn repo(temp: &tempfile::TempDir) -> PathBuf {
    temp.path().join("repo")
}

fn plant(dir: &Path, text: &str) {
    write(dir, "tests/fixtures/plant.txt", &format!("{text}\n"));
}

fn assert_pass(output: &Output) {
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
}

fn assert_fail(output: &Output, needle: &str) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(stderr.contains(needle), "{needle} missing from {stderr}");
}

fn assert_error(output: &Output, needle: &str) {
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        format!("{needle}\n")
    );
}

fn fails_on(text: &str, needle: &str) {
    let temp = scrub_fixture();
    let dir = repo(&temp);
    plant(&dir, text);

    assert_fail(&scrub(&dir), needle);
}

const HOME: &str = "scrub: tests/fixtures/plant.txt:1: home path";
const ENTRY: &str = "scrub: tests/fixtures/plant.txt:1: a .scrub-patterns entry";

#[test]
fn passes_a_clean_fixture() {
    let temp = scrub_fixture();

    assert_pass(&scrub(&repo(&temp)));
}

#[test]
fn flags_a_users_path() {
    fails_on(r#"{"path":"/Users/someone/x"}"#, HOME);
}

#[test]
fn flags_a_home_path() {
    fails_on("/home/someone/x", HOME);
}

#[test]
fn flags_an_email_address() {
    fails_on(
        "mail someone@example.com",
        "scrub: tests/fixtures/plant.txt:1: email address",
    );
}

#[test]
fn flags_an_authorization_header() {
    fails_on(
        "Authorization: Bearer abc",
        "scrub: tests/fixtures/plant.txt:1: Authorization header",
    );
}

#[test]
fn flags_an_authorization_json_key() {
    fails_on(
        r#"{"Authorization":"Bearer abc"}"#,
        "scrub: tests/fixtures/plant.txt:1: Authorization header",
    );
}

#[test]
fn flags_a_password_value() {
    fails_on(
        r#"{"password":"hunter2"}"#,
        "scrub: tests/fixtures/plant.txt:1: password value",
    );
}

#[test]
fn flags_an_scp_git_remote() {
    fails_on(
        "git@example.com:someone/repo.git",
        "scrub: tests/fixtures/plant.txt:1: git remote URL",
    );
}

#[test]
fn flags_an_https_git_remote() {
    fails_on(
        "https://example.com/someone/repo.git",
        "scrub: tests/fixtures/plant.txt:1: git remote URL",
    );
}

#[test]
fn flags_a_tracked_plant() {
    let temp = scrub_fixture();
    let dir = repo(&temp);
    plant(&dir, r#"{"path":"/Users/someone/x"}"#);
    assert!(git(&dir, &["add", "-A"]).status.success());
    assert!(git(&dir, &["commit", "-q", "-m", "plant"]).status.success());

    assert_fail(&scrub(&dir), HOME);
}

#[test]
fn ignores_files_outside_fixtures() {
    let temp = scrub_fixture();
    let dir = repo(&temp);
    write(&dir, "src/notes.txt", "/Users/someone/x");

    assert_pass(&scrub(&dir));
}

#[test]
fn ignores_authorization_in_prose() {
    let temp = scrub_fixture();
    let dir = repo(&temp);
    plant(&dir, "Do not infer authorization for work");

    assert_pass(&scrub(&dir));
}

fn fails_on_entry(patterns: &str, text: &str) {
    let temp = scrub_fixture();
    let dir = repo(&temp);
    write(&dir, ".scrub-patterns", patterns);
    plant(&dir, text);

    assert_fail(&scrub(&dir), ENTRY);
}

#[test]
fn flags_a_scrub_patterns_entry_case_insensitively() {
    fails_on_entry("zzplanthost\n", "ZZPLANTHOST.local");
}

#[test]
fn flags_a_scrub_patterns_entry_with_regex_metacharacters() {
    fails_on_entry("zz.plant(host\n", "ZZ.PLANT(HOST");
}

#[test]
fn skips_blank_scrub_patterns_lines() {
    let temp = scrub_fixture();
    let dir = repo(&temp);
    write(&dir, ".scrub-patterns", "zzplanthost\n\n   ");

    assert_pass(&scrub(&dir));
}

#[test]
fn trims_trailing_space_from_a_scrub_patterns_entry() {
    fails_on_entry("zzplanthost \n", "zzplanthost/");
}

#[test]
fn trims_crlf_from_a_scrub_patterns_entry() {
    fails_on_entry("zzplanthost\r\n", "\"zzplanthost\"");
}

#[test]
fn reads_scrub_patterns_from_the_main_checkout_in_a_linked_worktree() {
    let temp = scrub_fixture();
    let dir = repo(&temp);
    write(&dir, ".scrub-patterns", "zzplanthost\n");
    assert!(
        git(&dir, &["worktree", "add", "-q", "../linked"])
            .status
            .success()
    );
    let linked = temp.path().join("linked");
    plant(&linked, "zzplanthost");

    assert_fail(&scrub(&linked), ENTRY);
}

#[test]
fn reports_root_relative_paths_from_a_subdirectory() {
    let temp = scrub_fixture();
    let dir = repo(&temp);
    plant(&dir, r#"{"path":"/Users/someone/x"}"#);
    fs::create_dir(dir.join("src")).unwrap();

    assert_fail(&scrub(&dir.join("src")), HOME);
}

#[test]
fn skips_a_tracked_symlink_to_a_directory() {
    let temp = scrub_fixture();
    let dir = repo(&temp);
    fs::create_dir(dir.join("target")).unwrap();
    std::os::unix::fs::symlink("../../target", dir.join("tests/fixtures/dirlink")).unwrap();
    assert!(git(&dir, &["add", "-A"]).status.success());
    assert!(git(&dir, &["commit", "-q", "-m", "link"]).status.success());

    assert_pass(&scrub(&dir));
}

#[test]
fn skips_an_untracked_nested_repo() {
    let temp = scrub_fixture();
    let dir = repo(&temp);
    let nested = dir.join("tests/fixtures/nested");
    fs::create_dir(&nested).unwrap();
    assert!(git(&nested, &["init", "-q"]).status.success());

    assert_pass(&scrub(&dir));
}

#[test]
fn skips_a_tracked_fixture_deleted_from_the_worktree() {
    let temp = scrub_fixture();
    let dir = repo(&temp);
    plant(&dir, r#"{"path":"/Users/someone/x"}"#);
    assert!(git(&dir, &["add", "-A"]).status.success());
    assert!(git(&dir, &["commit", "-q", "-m", "plant"]).status.success());
    fs::remove_file(dir.join("tests/fixtures/plant.txt")).unwrap();

    assert_pass(&scrub(&dir));
}

#[test]
fn ignores_the_callers_directory() {
    let temp = scrub_fixture();
    let elsewhere = tempfile::tempdir().unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("scrub")
        .current_dir(repo(&temp))
        .env("MISE_ORIGINAL_CWD", elsewhere.path())
        .output()
        .unwrap();

    assert_pass(&output);
}

#[test]
fn errors_with_no_fixtures() {
    let temp = scrub_fixture();
    let dir = repo(&temp);
    assert!(
        git(&dir, &["rm", "-q", "tests/fixtures/clean.jsonl"])
            .status
            .success()
    );
    assert!(git(&dir, &["commit", "-q", "-m", "empty"]).status.success());

    assert_error(
        &scrub(&dir),
        "scrub: found no fixtures under tests/fixtures/",
    );
}

#[test]
fn errors_outside_a_repo() {
    let temp = tempfile::tempdir().unwrap();
    write(
        temp.path(),
        "tests/fixtures/clean.jsonl",
        r#"{"location":"/work/repo"}"#,
    );

    let output = scrub(temp.path());

    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).starts_with("scrub: not inside a git repo"),
        "{output:?}"
    );
}
