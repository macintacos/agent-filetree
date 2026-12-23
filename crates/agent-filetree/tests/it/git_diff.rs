use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use agent_filetree::commits;
use agent_filetree::git_diff::{
    self, Body, Change, DiffLine, DiffScope, FileDiff, RepoDiff, RepoPatch,
};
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

fn patch(path: &Path) -> (Vec<u8>, bool) {
    match git_diff::read_patch(ungrouped(path), isolated_git, &|| false)
        .unwrap()
        .unwrap()
    {
        RepoPatch::Patch { text, truncated } => (text, truncated),
        other => panic!("not a patch: {other:?}"),
    }
}

/// What `git diff` prints in `dir` for `args`, without the `index` lines a new file's patch
/// carries.
fn shown(dir: &Path, args: &[&str]) -> Vec<u8> {
    let stdout = git(dir, args).stdout;
    stdout
        .split_inclusive(|&b| b == b'\n')
        .filter(|line| !line.starts_with(b"index ") && !line.starts_with(b"\x1b[1mindex "))
        .flatten()
        .copied()
        .collect()
}

#[test]
fn a_patch_is_what_git_diff_shows() {
    let repo = fixture_repo();
    let dir = repo.path();
    ok(dir, &["config", "color.diff", "false"]);
    fs::write(dir.join("src/main.rs"), "fn main() {}\n// edited\n").unwrap();

    assert_eq!(
        patch(&dir.join("src/main.rs")).0,
        git(dir, &["diff", "HEAD", "--", "src/main.rs"]).stdout
    );
    assert_eq!(
        patch(&dir.join("new-name.txt")).0,
        git(dir, &["diff", "HEAD", "--", "new-name.txt", "old-name.txt"]).stdout
    );
}

#[test]
fn an_untracked_file_patches_as_git_diffs_a_new_file() {
    let repo = fixture_repo();
    let dir = repo.path();
    ok(dir, &["config", "color.diff", "false"]);

    assert_eq!(
        patch(&dir.join("untracked.txt")).0,
        shown(
            dir,
            &["diff", "--no-index", "--", "/dev/null", "untracked.txt"]
        )
    );
}

#[test]
fn a_patch_carries_gits_colours_when_color_diff_allows() {
    let repo = fixture_repo();
    let dir = repo.path();
    fs::write(dir.join("src/main.rs"), "fn main() {}\n// edited\n").unwrap();

    assert_eq!(
        patch(&dir.join("src/main.rs")).0,
        git(
            dir,
            &["diff", "--color=always", "HEAD", "--", "src/main.rs"]
        )
        .stdout
    );
    assert_eq!(
        patch(&dir.join("untracked.txt")).0,
        shown(
            dir,
            &[
                "diff",
                "--no-index",
                "--color=always",
                "--",
                "/dev/null",
                "untracked.txt"
            ]
        )
    );
}

#[test]
fn a_folder_patch_holds_each_change_in_path_order() {
    let repo = fixture_repo();
    let dir = repo.path();
    fs::write(dir.join("src/main.rs"), "fn main() {}\n// edited\n").unwrap();
    fs::write(dir.join("src/lib.rs"), "pub fn lib() {}\n").unwrap();

    let (text, _) = patch(&dir.join("src"));

    let text = String::from_utf8(text).unwrap();
    let lib = text.find("b/src/lib.rs").expect("the untracked file");
    let main = text.find("b/src/main.rs").expect("the edited file");
    assert!(lib < main, "{text}");
}

#[test]
fn reading_a_patch_leaves_the_index_untouched() {
    let repo = fixture_repo();
    let dir = repo.path();
    let index = fs::read(dir.join(".git/index")).unwrap();
    fs::File::options()
        .write(true)
        .open(dir.join("README.md"))
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(60))
        .unwrap();

    let (text, _) = patch(dir);

    assert!(fs::read(dir.join(".git/index")).unwrap() == index);
    assert!(!String::from_utf8_lossy(&text).contains("README.md"));
}

#[test]
fn a_patch_past_max_bytes_is_cut_at_a_line() {
    let repo = fixture_repo();
    let dir = repo.path();
    fs::write(dir.join("long.txt"), "line\n".repeat(MAX_BYTES / 4)).unwrap();

    let (text, truncated) = patch(&dir.join("long.txt"));

    assert!(truncated);
    assert!(text.len() <= MAX_BYTES);
    assert!(text.ends_with(b"line\x1b[m\n"));
}

#[test]
fn an_untracked_file_cut_inside_a_long_line_patches_as_truncated() {
    let repo = fixture_repo();
    let dir = repo.path();
    let bundle = format!("/* licence */\n{}\n", "x".repeat(MAX_BYTES * 2));
    fs::write(dir.join("bundle.js"), bundle).unwrap();

    let (text, truncated) = patch(&dir.join("bundle.js"));

    assert!(text.len() < MAX_BYTES);
    assert!(truncated);
}

#[test]
fn a_patch_names_a_path_outside_a_repo_or_before_a_commit() {
    let outside = tempfile::tempdir().unwrap();
    let unborn = tempfile::tempdir().unwrap();
    ok(unborn.path(), &["init", "-q", "."]);
    let read =
        |path: &Path| git_diff::read_patch(ungrouped(path), isolated_git, &|| false).unwrap();

    assert_eq!(read(outside.path()), Some(RepoPatch::NotARepo));
    assert_eq!(read(unborn.path()), Some(RepoPatch::NoCommits));
}

#[test]
fn a_stopped_patch_returns_none() {
    let repo = fixture_repo();

    assert_eq!(
        git_diff::read_patch(ungrouped(repo.path()), isolated_git, &|| true).unwrap(),
        None
    );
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

/// The files `read_patch`'s `diff --git` lines name for `scope`, in its order.
fn patch_order(scope: DiffScope<'_>) -> Vec<String> {
    let read = git_diff::read_patch(scope, isolated_git, &|| false).unwrap();
    let Some(RepoPatch::Patch { text, .. }) = read else {
        panic!("not a patch: {read:?}");
    };

    String::from_utf8(text)
        .unwrap()
        .lines()
        .filter(|line| line.starts_with("diff --git "))
        .map(|line| line.split_once(" b/").unwrap().1.to_owned())
        .collect()
}

#[test]
fn both_readers_put_tests_and_generated_files_last_by_kind() {
    let repo = fixture_repo();
    let dir = repo.path();
    ok(dir, &["config", "color.diff", "false"]);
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
    assert_eq!(patch_order(by_kind), grouped);

    let in_path_order = [
        "pkg/Cargo.lock",
        "pkg/main.rs",
        "pkg/tests/a.rs",
        "pkg/zebra.rs",
    ];
    assert_eq!(read_order(ungrouped(&pkg)), in_path_order);
    assert_eq!(patch_order(ungrouped(&pkg)), in_path_order);
}

#[test]
fn a_cut_drops_generated_files_first_by_kind() {
    let repo = fixture_repo();
    let dir = repo.path();
    ok(dir, &["config", "color.diff", "false"]);
    let pkg = dir.join("pkg");
    fs::create_dir(&pkg).unwrap();
    fs::write(pkg.join("Cargo.lock"), "line\n".repeat(MAX_BYTES / 4)).unwrap();
    fs::write(pkg.join("main.rs"), "x\n").unwrap();

    let by_kind = DiffScope {
        path: &pkg,
        groups: DiffGroups::Kind,
    };
    assert_eq!(read_order(by_kind), ["pkg/main.rs", "pkg/Cargo.lock"]);
    assert_eq!(patch_order(by_kind), ["pkg/main.rs", "pkg/Cargo.lock"]);
}
