use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use agent_filetree::commits;
use agent_filetree::git_diff::{self, Body, Change, DiffLine, DiffScope, FileDiff, RepoDiff};
use agent_filetree::preview::{DiffGroups, MAX_BYTES};

use crate::support::{fixture_repo, git, isolated_git};

/// The changes at or under `path`, in path order.
fn ungrouped(path: &Path) -> DiffScope<'_> {
    DiffScope {
        path,
        groups: DiffGroups::Off,
    }
}

fn diff(path: &Path) -> RepoDiff {
    git_diff::read(ungrouped(path), commits::run_git, &|| false)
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
fn reads_a_deleted_file_whose_folder_is_gone() {
    let repo = fixture_repo();
    let dir = repo.path();
    fs::remove_dir_all(dir.join("src")).unwrap();

    assert_eq!(
        diff(&dir.join("src/main.rs")),
        RepoDiff::Files {
            files: vec![FileDiff {
                path: "src/main.rs".into(),
                change: Change::Deleted,
                body: Body::Lines(vec![
                    DiffLine::Hunk("@@ -1 +0,0 @@".into()),
                    DiffLine::Deleted("fn main() {}".into()),
                ]),
            }],
            truncated: false,
        }
    );
}

#[test]
fn reads_a_file_through_a_symlinked_folder() {
    let repo = fixture_repo();
    fs::write(repo.path().join("README.md"), "hello\nworld\n").unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let link = elsewhere.path().join("repo");
    std::os::unix::fs::symlink(repo.path(), &link).unwrap();

    assert_eq!(
        diff(&link.join("README.md")),
        RepoDiff::Files {
            files: vec![FileDiff {
                path: "README.md".into(),
                change: Change::Modified,
                body: Body::Lines(vec![
                    DiffLine::Hunk("@@ -1 +1,2 @@".into()),
                    DiffLine::Context("hello".into()),
                    DiffLine::Added("world".into()),
                ]),
            }],
            truncated: false,
        }
    );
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

    let shown = diff(dir);

    assert!(fs::read(dir.join(".git/index")).unwrap() == index);
    let RepoDiff::Files { files, .. } = shown else {
        panic!("not files");
    };
    assert!(files.iter().all(|file| file.path != Path::new("README.md")));
}

#[test]
fn a_stopped_read_returns_none() {
    let repo = fixture_repo();

    assert_eq!(
        git_diff::read(ungrouped(repo.path()), commits::run_git, &|| true).unwrap(),
        None
    );
}

#[test]
fn a_folder_matches_whole_path_components() {
    let repo = fixture_repo();
    let dir = repo.path();
    fs::create_dir(dir.join("src2")).unwrap();
    fs::write(dir.join("src2/x"), "x\n").unwrap();
    ok(dir, &["add", "src2/x"]);

    assert_eq!(
        diff(&dir.join("src")),
        RepoDiff::Files {
            files: vec![],
            truncated: false
        }
    );
}

#[test]
fn a_folder_shows_a_rename_out_of_it() {
    let repo = fixture_repo();
    let dir = repo.path();
    ok(dir, &["mv", "src/main.rs", "moved.rs"]);

    let RepoDiff::Files { files, .. } = diff(&dir.join("src")) else {
        panic!("not files");
    };
    assert_eq!(
        files.iter().map(|file| &file.path).collect::<Vec<_>>(),
        [Path::new("moved.rs")]
    );
}

#[test]
fn a_large_untracked_file_is_marked_truncated() {
    let repo = fixture_repo();
    let dir = repo.path();
    fs::copy(dir.join("large.txt"), dir.join("large-copy.txt")).unwrap();

    let RepoDiff::Files { truncated, .. } = diff(&dir.join("large-copy.txt")) else {
        panic!("not files");
    };
    assert!(truncated);
}

#[test]
fn reads_an_untracked_symlink_as_its_target() {
    let repo = fixture_repo();
    let dir = repo.path();
    std::os::unix::fs::symlink("README.md", dir.join("untracked-link")).unwrap();

    insta::assert_debug_snapshot!(diff(&dir.join("untracked-link")));
}

#[test]
fn a_symlinked_folder_is_diffed_as_the_link() {
    let repo = fixture_repo();
    let dir = repo.path();
    std::os::unix::fs::symlink("src", dir.join("src-link")).unwrap();
    fs::write(dir.join("src/main.rs"), "edited\n").unwrap();

    let RepoDiff::Files { files, .. } = diff(&dir.join("src-link")) else {
        panic!("not files");
    };
    assert_eq!(
        files.iter().map(|file| &file.path).collect::<Vec<_>>(),
        [Path::new("src-link")]
    );
}

#[test]
fn an_untracked_nested_repo_is_left_out() {
    let repo = fixture_repo();
    let dir = repo.path();
    fs::create_dir(dir.join("nested")).unwrap();
    ok(&dir.join("nested"), &["init", "-q", "."]);
    fs::write(dir.join("nested/x"), "x\n").unwrap();

    let RepoDiff::Files { files, .. } = diff(dir) else {
        panic!("not files");
    };
    assert!(files.iter().all(|file| file.path != Path::new("nested/")));
}

/// The files `read` lists for `scope`, in its order.
fn read_order(scope: DiffScope<'_>) -> Vec<String> {
    let read = git_diff::read(scope, isolated_git, &|| false).unwrap();
    let Some(RepoDiff::Files { files, .. }) = read else {
        panic!("not files: {read:?}");
    };

    files
        .iter()
        .map(|file| file.path.display().to_string())
        .collect()
}

#[test]
fn tests_and_generated_files_come_last_by_kind() {
    let repo = fixture_repo();
    let dir = repo.path();
    let pkg = dir.join("pkg");
    fs::create_dir_all(pkg.join("tests")).unwrap();
    for file in ["Cargo.lock", "main.rs", "tests/a.rs", "zebra.rs"] {
        fs::write(pkg.join(file), "x\n").unwrap();
    }

    let by_kind = DiffScope {
        path: &pkg,
        groups: DiffGroups::Kind,
    };
    let grouped = [
        "pkg/main.rs",
        "pkg/zebra.rs",
        "pkg/Cargo.lock",
        "pkg/tests/a.rs",
    ];
    assert_eq!(read_order(by_kind), grouped);

    let in_path_order = [
        "pkg/Cargo.lock",
        "pkg/main.rs",
        "pkg/tests/a.rs",
        "pkg/zebra.rs",
    ];
    assert_eq!(read_order(ungrouped(&pkg)), in_path_order);
}

#[test]
fn a_cut_drops_generated_files_first_by_kind() {
    let repo = fixture_repo();
    let dir = repo.path();
    let pkg = dir.join("pkg");
    fs::create_dir(&pkg).unwrap();
    fs::write(pkg.join("Cargo.lock"), "line\n".repeat(MAX_BYTES / 4)).unwrap();
    fs::write(pkg.join("main.rs"), "x\n").unwrap();

    let by_kind = DiffScope {
        path: &pkg,
        groups: DiffGroups::Kind,
    };
    assert_eq!(read_order(by_kind), ["pkg/main.rs", "pkg/Cargo.lock"]);
}
