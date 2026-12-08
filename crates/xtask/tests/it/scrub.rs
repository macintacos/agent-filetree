//! The scrub check. Cases about what matches call `scrub::check`; cases about the exit code
//! and stderr run `xtask preflight` on a docs fixture whose docs-map passes, so each fails
//! at scrub before preflight spawns hk.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use xtask::checks::scrub;

use crate::support::{self, docs_fixture, git, scrub_fixture, write};

const SECRETS: &[&str] = &[
    "zzplanthost",
    "zz.plant(host",
    "someone",
    "hunter2",
    "bearer",
    "example.com",
];

/// The hits `scrub::check` finds in `dir`, asserting none echoes a planted pattern or
/// matched text.
fn hits(dir: &Path) -> Vec<String> {
    let hits: Vec<String> = scrub::check(dir)
        .unwrap()
        .iter()
        .map(ToString::to_string)
        .collect();

    assert_no_secret(&hits.join("\n"));
    hits
}

/// Runs `xtask preflight` in `dir`, asserting it prints nothing to stdout and never echoes a
/// planted pattern or matched text.
fn preflight(dir: &Path) -> Output {
    let output = support::preflight(dir);

    assert!(output.stdout.is_empty(), "stdout: {output:?}");
    assert_no_secret(&String::from_utf8_lossy(&output.stderr));

    output
}

fn assert_no_secret(text: &str) {
    let text = text.to_lowercase();
    for secret in SECRETS {
        assert!(!text.contains(secret), "{secret} leaked: {text}");
    }
}

fn repo(temp: &tempfile::TempDir) -> PathBuf {
    temp.path().join("repo")
}

fn plant(dir: &Path, text: &str) {
    write(dir, "tests/fixtures/plant.txt", &format!("{text}\n"));
}

fn fails_on(text: &str, class: &str) {
    let temp = scrub_fixture();
    let dir = repo(&temp);
    plant(&dir, text);

    let hit = format!("tests/fixtures/plant.txt:1: {class}");
    let hits = hits(&dir);
    assert!(hits.contains(&hit), "{hit} missing from {hits:?}");
}

const HOME: &str = "tests/fixtures/plant.txt:1: home path";
const ENTRY: &str = "tests/fixtures/plant.txt:1: a .scrub-patterns entry";

#[test]
fn passes_a_clean_fixture() {
    let temp = scrub_fixture();

    assert_eq!(hits(&repo(&temp)), Vec::<String>::new());
}

#[test]
fn flags_a_users_path() {
    fails_on(r#"{"path":"/Users/someone/x"}"#, "home path");
}

#[test]
fn flags_a_home_path() {
    fails_on("/home/someone/x", "home path");
}

#[test]
fn flags_an_email_address() {
    fails_on("mail someone@example.com", "email address");
}

#[test]
fn flags_an_authorization_header() {
    fails_on("Authorization: Bearer abc", "Authorization header");
}

#[test]
fn flags_an_authorization_json_key() {
    fails_on(r#"{"Authorization":"Bearer abc"}"#, "Authorization header");
}

#[test]
fn flags_a_password_value() {
    fails_on(r#"{"password":"hunter2"}"#, "password value");
}

#[test]
fn flags_an_scp_git_remote() {
    fails_on("git@example.com:someone/repo.git", "git remote URL");
}

#[test]
fn flags_an_https_git_remote() {
    fails_on("https://example.com/someone/repo.git", "git remote URL");
}

#[test]
fn flags_a_tracked_plant() {
    let temp = scrub_fixture();
    let dir = repo(&temp);
    plant(&dir, r#"{"path":"/Users/someone/x"}"#);
    assert!(git(&dir, &["add", "-A"]).status.success());
    assert!(git(&dir, &["commit", "-q", "-m", "plant"]).status.success());

    assert_eq!(hits(&dir), [HOME]);
}

#[test]
fn ignores_files_outside_fixtures() {
    let temp = scrub_fixture();
    let dir = repo(&temp);
    write(&dir, "src/notes.txt", "/Users/someone/x");

    assert_eq!(hits(&dir), Vec::<String>::new());
}

#[test]
fn ignores_authorization_in_prose() {
    let temp = scrub_fixture();
    let dir = repo(&temp);
    plant(&dir, "Do not infer authorization for work");

    assert_eq!(hits(&dir), Vec::<String>::new());
}

fn fails_on_entry(patterns: &str, text: &str) {
    let temp = scrub_fixture();
    let dir = repo(&temp);
    write(&dir, ".scrub-patterns", patterns);
    plant(&dir, text);

    assert_eq!(hits(&dir), [ENTRY]);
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

    assert_eq!(hits(&dir), Vec::<String>::new());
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

    assert_eq!(hits(&linked), [ENTRY]);
}

#[test]
fn skips_a_tracked_symlink_to_a_directory() {
    let temp = scrub_fixture();
    let dir = repo(&temp);
    fs::create_dir(dir.join("target")).unwrap();
    std::os::unix::fs::symlink("../../target", dir.join("tests/fixtures/dirlink")).unwrap();
    assert!(git(&dir, &["add", "-A"]).status.success());
    assert!(git(&dir, &["commit", "-q", "-m", "link"]).status.success());

    assert_eq!(hits(&dir), Vec::<String>::new());
}

#[test]
fn skips_an_untracked_nested_repo() {
    let temp = scrub_fixture();
    let dir = repo(&temp);
    let nested = dir.join("tests/fixtures/nested");
    fs::create_dir(&nested).unwrap();
    assert!(git(&nested, &["init", "-q"]).status.success());

    assert_eq!(hits(&dir), Vec::<String>::new());
}

#[test]
fn skips_a_tracked_fixture_deleted_from_the_worktree() {
    let temp = scrub_fixture();
    let dir = repo(&temp);
    plant(&dir, r#"{"path":"/Users/someone/x"}"#);
    assert!(git(&dir, &["add", "-A"]).status.success());
    assert!(git(&dir, &["commit", "-q", "-m", "plant"]).status.success());
    fs::remove_file(dir.join("tests/fixtures/plant.txt")).unwrap();

    assert_eq!(hits(&dir), Vec::<String>::new());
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

    let err = scrub::check(&dir).unwrap_err();

    assert_eq!(err.to_string(), "found no fixtures under tests/fixtures/");
}

#[test]
fn errors_outside_a_repo() {
    let temp = tempfile::tempdir().unwrap();
    write(
        temp.path(),
        "tests/fixtures/clean.jsonl",
        r#"{"location":"/work/repo"}"#,
    );

    let err = scrub::check(temp.path()).unwrap_err();

    assert!(
        format!("{err:#}").starts_with("git ls-files ") && format!("{err:#}").contains(" failed ("),
        "{err:#}"
    );
}

#[test]
fn preflight_prints_one_line_per_hit_and_exits_1() {
    let repo = docs_fixture();
    plant(repo.path(), r#"{"path":"/Users/someone/x"}"#);

    let output = preflight(repo.path());

    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        format!("scrub: {HOME}\n")
    );
}

#[test]
fn preflight_reports_root_relative_paths_from_a_subdirectory() {
    let repo = docs_fixture();
    plant(repo.path(), r#"{"path":"/Users/someone/x"}"#);
    let sub = repo.path().join("crates");

    let output = preflight(&sub);

    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        format!("scrub: {HOME}\n")
    );
}
