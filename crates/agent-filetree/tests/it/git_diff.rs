use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use agent_filetree::commits;
use agent_filetree::git_diff::{self, RepoDiff};

use crate::support::{fixture_repo, git};

fn diff(path: &Path) -> RepoDiff {
    git_diff::read(path, commits::run_git, &|| false)
        .unwrap()
        .unwrap()
}

#[track_caller]
fn ok(dir: &Path, args: &[&str]) {
    assert!(git(dir, args).status.success(), "git {args:?} failed");
}

#[test]
fn reads_a_modified_file() {
    let repo = fixture_repo();
    let dir = repo.path();
    fs::write(dir.join("src/main.rs"), "fn main() {}\n// staged\n").unwrap();
    ok(dir, &["add", "src/main.rs"]);
    fs::write(
        dir.join("src/main.rs"),
        "fn main() {}\n// staged\n// unstaged\n",
    )
    .unwrap();

    insta::assert_debug_snapshot!(diff(&dir.join("src/main.rs")));
}

#[test]
fn reads_an_untracked_file() {
    let repo = fixture_repo();

    insta::assert_debug_snapshot!(diff(&repo.path().join("untracked.txt")));
}

#[test]
fn reads_a_deleted_file() {
    let repo = fixture_repo();
    let dir = repo.path();
    fs::remove_file(dir.join("README.md")).unwrap();

    insta::assert_debug_snapshot!(diff(&dir.join("README.md")));
}

#[test]
fn reads_a_renamed_file() {
    let repo = fixture_repo();

    insta::assert_debug_snapshot!(diff(&repo.path().join("new-name.txt")));
}

#[test]
fn reads_a_binary_file() {
    let repo = fixture_repo();
    let dir = repo.path();
    fs::write(dir.join("binary.bin"), b"a\0c").unwrap();

    insta::assert_debug_snapshot!(diff(&dir.join("binary.bin")));
}

#[test]
fn reads_a_folder() {
    let repo = fixture_repo();
    let dir = repo.path();
    fs::write(dir.join("src/main.rs"), "fn main() {}\n// edited\n").unwrap();
    fs::write(dir.join("src/new.rs"), "pub fn new() {}\n").unwrap();

    insta::assert_debug_snapshot!(diff(&dir.join("src")));
}

#[test]
fn reads_a_clean_file_as_no_changes() {
    let repo = fixture_repo();

    assert_eq!(
        diff(&repo.path().join(".gitignore")),
        RepoDiff::Files {
            files: vec![],
            truncated: false
        }
    );
}

#[test]
fn reads_a_path_outside_a_repo() {
    let dir = tempfile::tempdir().unwrap();

    assert_eq!(diff(dir.path()), RepoDiff::NotARepo);
}

#[test]
fn reads_a_repo_with_no_commits() {
    let dir = tempfile::tempdir().unwrap();
    ok(dir.path(), &["init", "-q", "."]);

    assert_eq!(diff(dir.path()), RepoDiff::NoCommits);
}

#[test]
fn reading_a_diff_leaves_the_index_untouched() {
    let repo = fixture_repo();
    let dir = repo.path();
    let index = fs::read(dir.join(".git/index")).unwrap();
    let readme = fs::read(dir.join("README.md")).unwrap();
    fs::write(dir.join("README.md"), &readme).unwrap();
    // A stat change git must notice; written in the index's own second, it might not.
    fs::File::options()
        .write(true)
        .open(dir.join("README.md"))
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(60))
        .unwrap();

    diff(dir);

    assert!(fs::read(dir.join(".git/index")).unwrap() == index);
}

#[test]
fn a_stopped_read_returns_none() {
    let repo = fixture_repo();

    assert_eq!(
        git_diff::read(repo.path(), commits::run_git, &|| true).unwrap(),
        None
    );
}
