use std::fs;
use std::path::Path;
use std::process::Command;

use xtask::docs_map;

use crate::support::{add_bullet, docs_fixture, git, write};

fn gaps(root: &Path) -> Vec<String> {
    docs_map::check(root)
        .unwrap()
        .iter()
        .map(ToString::to_string)
        .collect()
}

#[test]
fn clean_fixture_has_no_gaps() {
    let repo = docs_fixture();

    assert_eq!(gaps(repo.path()), Vec::<String>::new());
}

#[test]
fn reports_a_doc_missing_from_the_landscape() {
    let repo = docs_fixture();
    write(repo.path(), "docs/stray.md", "# Stray\n");

    assert_eq!(
        gaps(repo.path()),
        ["docs/stray.md is missing from the landscape in docs/agents/documentation-rules.md"]
    );
}

#[test]
fn reports_a_key_whose_pointer_file_is_gone() {
    let repo = docs_fixture();
    fs::remove_file(repo.path().join("docs/agents/references/readme.md")).unwrap();

    assert_eq!(
        gaps(repo.path()),
        ["README.md has no pointer file (docs/agents/references/readme.md)"]
    );
}

#[test]
fn reports_a_pointer_file_no_bullet_links() {
    let repo = docs_fixture();
    write(
        repo.path(),
        "docs/agents/references/orphan.md",
        "# Orphan\n",
    );

    assert_eq!(
        gaps(repo.path()),
        ["docs/agents/references/orphan.md has no doc in the landscape"]
    );
}

#[test]
fn reports_a_key_that_names_nothing() {
    let repo = docs_fixture();
    add_bullet(
        repo.path(),
        "- **`docs/gone.md`** — gone. See [pointer](references/readme.md).",
    );

    assert_eq!(
        gaps(repo.path()),
        ["the landscape names docs/gone.md, which does not exist"]
    );
}

#[test]
fn reports_a_crate_missing_from_architecture() {
    let repo = docs_fixture();
    write(repo.path(), "crates/extra/Cargo.toml", "[package]\n");

    assert_eq!(
        gaps(repo.path()),
        ["crates/extra is not named in docs/ARCHITECTURE.md"]
    );
}

#[test]
fn reports_a_plugin_missing_from_architecture() {
    let repo = docs_fixture();
    write(repo.path(), "plugins/opencode/extra/package.json", "{}\n");

    assert_eq!(
        gaps(repo.path()),
        ["plugins/opencode/extra is not named in docs/ARCHITECTURE.md"]
    );
}

#[test]
fn reports_a_bullet_with_no_pointer_link() {
    let repo = docs_fixture();
    add_bullet(repo.path(), "- **`README.md`** — no pointer link here.");

    assert_eq!(
        gaps(repo.path()),
        ["README.md has no pointer file (docs/agents/references/<name>.md)"]
    );
}

#[test]
fn reports_file_keys_under_a_directory_key() {
    let repo = docs_fixture();
    add_bullet(
        repo.path(),
        "- **`docs/`** — everything. See [pointer](references/architecture.md).",
    );

    assert_eq!(
        gaps(repo.path()),
        [
            "docs/ARCHITECTURE.md sits under directory key docs/, which claims every doc under it",
            "docs/agents/documentation-rules.md sits under directory key docs/, which claims every doc under it",
        ]
    );
}

#[test]
fn reports_a_bullet_with_no_backticked_key() {
    let repo = docs_fixture();
    add_bullet(
        repo.path(),
        "- **docs/foo.md**: no code span. See [pointer](references/readme.md).",
    );

    assert_eq!(
        gaps(repo.path()),
        ["a landscape bullet has no backticked path key (it links references/readme.md)"]
    );
}

#[test]
fn reports_a_non_ascii_doc_by_its_real_name() {
    let repo = docs_fixture();
    write(repo.path(), "docs/café.md", "# Café\n");

    assert_eq!(
        gaps(repo.path()),
        ["docs/café.md is missing from the landscape in docs/agents/documentation-rules.md"]
    );
}

#[test]
fn fails_outright_without_the_rules_file() {
    let repo = docs_fixture();
    fs::remove_file(repo.path().join("docs/agents/documentation-rules.md")).unwrap();

    assert_eq!(
        gaps(repo.path()),
        ["docs/agents/documentation-rules.md does not exist"]
    );
}

#[test]
fn fails_outright_on_an_empty_landscape() {
    let repo = docs_fixture();
    write(
        repo.path(),
        "docs/agents/documentation-rules.md",
        "# Documentation rules\n",
    );

    assert_eq!(
        gaps(repo.path()),
        ["docs/agents/documentation-rules.md has no bullets under ## The doc landscape"]
    );
}

#[test]
fn reports_every_module_when_architecture_is_missing() {
    let repo = docs_fixture();
    fs::remove_file(repo.path().join("docs/ARCHITECTURE.md")).unwrap();

    assert_eq!(
        gaps(repo.path()),
        [
            "the landscape names docs/ARCHITECTURE.md, which does not exist",
            "crates/core is not named in docs/ARCHITECTURE.md",
            "plugins/opencode/guards is not named in docs/ARCHITECTURE.md",
        ]
    );
}

#[test]
fn fails_when_architecture_cannot_be_read() {
    let repo = docs_fixture();
    fs::remove_file(repo.path().join("docs/ARCHITECTURE.md")).unwrap();
    fs::create_dir(repo.path().join("docs/ARCHITECTURE.md")).unwrap();

    let err = docs_map::check(repo.path()).unwrap_err();

    assert_eq!(err.to_string(), "reading docs/ARCHITECTURE.md");
}

#[test]
fn fails_when_a_module_directory_cannot_be_listed() {
    let repo = docs_fixture();
    fs::remove_dir_all(repo.path().join("plugins/opencode")).unwrap();
    write(repo.path(), "plugins/opencode", "not a directory\n");

    let err = docs_map::check(repo.path()).unwrap_err();

    assert_eq!(err.to_string(), "listing plugins/opencode");
}

#[test]
fn ignores_dot_entries_like_a_shell_glob() {
    let repo = docs_fixture();
    write(
        repo.path(),
        "docs/agents/references/.hidden.md",
        "# Hidden\n",
    );
    write(repo.path(), "crates/.hidden/Cargo.toml", "[package]\n");
    write(repo.path(), "plugins/opencode/.hidden/package.json", "{}\n");

    assert_eq!(gaps(repo.path()), Vec::<String>::new());
}

#[test]
fn skips_a_staged_doc_deleted_from_disk() {
    let repo = docs_fixture();
    write(repo.path(), "docs/gone.md", "# Gone\n");
    assert!(git(repo.path(), &["add", "docs/gone.md"]).status.success());
    fs::remove_file(repo.path().join("docs/gone.md")).unwrap();

    assert_eq!(gaps(repo.path()), Vec::<String>::new());
}

#[test]
fn check_ignores_an_inherited_git_dir() {
    let decoy = tempfile::tempdir().unwrap();
    let decoy_dir = decoy.path();
    assert!(
        git(decoy_dir, &["init", "-q", "-b", "main", "."])
            .status
            .success()
    );
    fs::write(decoy_dir.join("keep.txt"), "keep\n").unwrap();
    assert!(git(decoy_dir, &["add", "-A"]).status.success());
    assert!(
        git(decoy_dir, &["commit", "-q", "-m", "decoy"])
            .status
            .success()
    );
    let snapshot = |args: &[&str]| git(decoy_dir, args).stdout;
    let before = (
        snapshot(&["rev-parse", "HEAD"]),
        snapshot(&["status", "--porcelain"]),
    );

    let child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "docs_map::clean_fixture_has_no_gaps"])
        .env("GIT_DIR", decoy_dir.join(".git"))
        .env("GIT_WORK_TREE", decoy_dir)
        .output()
        .unwrap();

    let stdout = String::from_utf8_lossy(&child.stdout);
    assert!(
        child.status.success() && stdout.contains("1 passed"),
        "{stdout}"
    );
    let after = (
        snapshot(&["rev-parse", "HEAD"]),
        snapshot(&["status", "--porcelain"]),
    );
    assert_eq!(before, after);
}

#[test]
fn cli_checks_the_repo_mise_ran_from() {
    let repo = docs_fixture();
    write(repo.path(), "docs/stray.md", "# Stray\n");
    let elsewhere = tempfile::tempdir().unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("docs-map")
        .current_dir(elsewhere.path())
        .env("MISE_ORIGINAL_CWD", repo.path())
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(1));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "");
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "docs-map: docs/stray.md is missing from the landscape in docs/agents/documentation-rules.md\n"
    );
}

#[test]
fn cli_falls_back_to_its_working_directory() {
    let repo = docs_fixture();

    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("docs-map")
        .current_dir(repo.path())
        .env_remove("MISE_ORIGINAL_CWD")
        .output()
        .unwrap();

    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
    assert!(output.status.success());
}
