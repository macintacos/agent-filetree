use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use agent_filetree::commits::run_git;
use agent_filetree::git_status::{
    Attention, BranchStart, GitRead, GitReader, Head, LineCounts, MAX_COUNTED_FILES, Repo, read,
};
use agent_filetree::tree::GitStatus;

use crate::support::{fixture_repo, git};

#[track_caller]
fn ok(dir: &Path, args: &[&str]) {
    assert!(git(dir, args).status.success(), "git {args:?} failed");
}

fn read_repo(root: &Path) -> Repo {
    read(root, run_git, &mut BranchStart::default())
        .unwrap()
        .expect("root is in a work tree")
}

#[test]
fn reads_every_status_in_the_fixture_repo() {
    let repo = fixture_repo();
    let dir = repo.path();
    fs::write(dir.join("README.md"), "hello\nworld\n").unwrap();
    fs::write(dir.join("added.txt"), "added\n").unwrap();
    ok(dir, &["add", "added.txt"]);
    fs::remove_file(dir.join("large.txt")).unwrap();

    let repo = read_repo(dir);

    for (path, status) in [
        ("conflict.txt", GitStatus::Conflicted),
        ("new-name.txt", GitStatus::Renamed),
        ("untracked.txt", GitStatus::Untracked),
        ("ignored.log", GitStatus::Ignored),
        ("README.md", GitStatus::Modified),
        ("added.txt", GitStatus::Added),
        ("large.txt", GitStatus::Deleted),
    ] {
        assert_eq!(repo.statuses.get(Path::new(path)), Some(&status), "{path}");
    }
    assert_eq!(
        repo.line_counts.get(Path::new("README.md")),
        Some(&LineCounts {
            added: 1,
            deleted: 0
        })
    );
    assert_eq!(repo.branch.head, Head::Branch("main".into()));
    assert_eq!(repo.branch.ahead_behind, None);
}

fn counts_of(repo: &Repo, path: &str) -> Option<(u64, u64)> {
    let counts = repo.line_counts.get(Path::new(path))?;
    Some((counts.added, counts.deleted))
}

#[test]
fn an_untracked_file_counts_each_of_its_lines_as_added() {
    let repo = fixture_repo();
    let dir = repo.path();
    fs::create_dir_all(dir.join("src/new/deep")).unwrap();
    for (path, content) in [
        ("src/new/ended.rs", "a\nb\n"),
        ("src/new/deep/unended.rs", "a\nb\nc"),
        ("src/new/empty.rs", ""),
        ("src/new/binary.bin", "a\0b\n"),
        ("src/new/debug.log", "ignored\n"),
    ] {
        fs::write(dir.join(path), content).unwrap();
    }

    for (root, prefix) in [(dir.to_path_buf(), "src/"), (dir.join("src"), "")] {
        let repo = read_repo(&root);

        for (path, counts) in [
            ("new/ended.rs", Some((2, 0))),
            ("new/deep/unended.rs", Some((3, 0))),
            ("new/empty.rs", None),
            ("new/binary.bin", None),
            ("new/debug.log", None),
        ] {
            let path = format!("{prefix}{path}");
            assert_eq!(counts_of(&repo, &path), counts, "{path}");
        }
    }
}

#[test]
fn a_folder_counts_the_lines_of_every_file_below_it() {
    let repo = fixture_repo();
    let dir = repo.path();
    fs::write(dir.join("src/main.rs"), "fn main() { }\n").unwrap();
    fs::create_dir_all(dir.join("src/new/deep")).unwrap();
    fs::write(dir.join("src/new/a.rs"), "a\n").unwrap();
    fs::write(dir.join("src/new/deep/b.rs"), "a\nb\n").unwrap();

    let repo = read_repo(dir);

    for (folder, counts) in [
        ("src/new/deep", Some((2, 0))),
        ("src/new", Some((3, 0))),
        ("src", Some((4, 1))),
        ("", None),
    ] {
        assert_eq!(counts_of(&repo, folder), counts, "{folder:?}");
    }
}

thread_local! {
    static CALLS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Runs git, noting each command and the paths it is asked about, or `everything`.
fn noting_git(dir: &Path, args: &[&str]) -> anyhow::Result<Vec<u8>> {
    let command = args
        .iter()
        .find(|arg| !arg.starts_with('-') && !arg.contains('='))
        .expect("git should be given a command");
    let paths: Vec<&str> = args
        .iter()
        .skip_while(|&&arg| arg != "--")
        .skip(1)
        .copied()
        .collect();
    let about = if paths.is_empty() {
        "everything".to_owned()
    } else {
        paths.join(" ").replace(":(top,literal)", "")
    };
    CALLS.with_borrow_mut(|calls| calls.push(format!("{command} {about}")));

    run_git(dir, args)
}

/// A repo with one commit, which holds `files`, each with its content.
fn committed(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    ok(dir.path(), &["init", "-q", "-b", "main"]);
    fs::create_dir(dir.path().join("src")).unwrap();
    for (name, content) in files {
        fs::write(dir.path().join(name), content).unwrap();
    }
    ok(dir.path(), &["add", "."]);
    ok(dir.path(), &["commit", "-q", "-m", "first"]);

    dir
}

/// What reading `root` again asks of git once it has found the repo and its status, and that no ref
/// moved since.
fn asked_after_status(root: &Path) -> Vec<String> {
    let mut start = BranchStart::default();
    read(root, run_git, &mut start).unwrap();
    CALLS.take();
    read(root, noting_git, &mut start).unwrap();

    let calls = CALLS.take();
    assert_eq!(calls[..2], ["rev-parse everything", "status everything"]);
    assert_eq!(calls.last().unwrap(), "for-each-ref everything");
    calls[2..calls.len() - 1].to_vec()
}

#[test]
fn a_read_asks_git_for_the_lines_of_the_changed_files_alone() {
    let dir = committed(&[("src/a.rs", "a\n"), ("moved.rs", "b\n"), ("same.rs", "c\n")]);
    let root = dir.path();
    assert_eq!(asked_after_status(root), [""; 0]);

    fs::write(root.join("new.txt"), "a\n").unwrap();
    assert_eq!(asked_after_status(root), [""; 0]);

    fs::write(root.join("src/a.rs"), "changed\n").unwrap();
    assert_eq!(asked_after_status(root), ["diff-index src/a.rs"]);

    ok(root, &["mv", "moved.rs", "src/moved.rs"]);
    fs::create_dir_all(root.join("src/new/deep")).unwrap();
    fs::write(root.join("src/new/deep/c.rs"), "a\n").unwrap();
    for root in [root, &root.join("src")] {
        assert_eq!(
            asked_after_status(root),
            [
                "diff-index src/a.rs src/moved.rs moved.rs",
                "ls-files src/new"
            ]
        );
    }
}

/// A branch off `main` that committed changes to some of its files, and changed some since.
fn branched() -> tempfile::TempDir {
    let long = "line\n".repeat(40);
    let dir = committed(&[
        ("same.rs", "a\n"),
        ("src/done.rs", "a\n"),
        ("src/going.rs", "a\n"),
        ("moved.rs", &long),
        ("undone.rs", "a\n"),
    ]);
    let root = dir.path();
    ok(root, &["switch", "-q", "-c", "feature"]);
    fs::write(root.join("src/done.rs"), "a\nb\n").unwrap();
    fs::write(root.join("src/going.rs"), "a\nb\n").unwrap();
    fs::write(root.join("undone.rs"), "b\n").unwrap();
    fs::write(root.join("data.bin"), b"\0a").unwrap();
    ok(root, &["mv", "moved.rs", "src/moved.rs"]);
    ok(root, &["add", "."]);
    ok(root, &["commit", "-q", "-m", "second"]);
    fs::write(root.join("src/going.rs"), "a\nb\nc\n").unwrap();
    fs::write(root.join("src/moved.rs"), format!("{long}more\n")).unwrap();
    fs::write(root.join("undone.rs"), "a\n").unwrap();
    fs::write(root.join("new.rs"), "a\n").unwrap();

    dir
}

/// The lines each file or folder below `root` changed since the branch started, by path.
fn since(root: &Path) -> Vec<(String, u64, u64)> {
    let since = read_repo(root).since.expect("the branch has a start");
    let mut counts: Vec<_> = since
        .line_counts
        .iter()
        .map(|(path, counts)| (path.display().to_string(), counts.added, counts.deleted))
        .collect();
    counts.sort();

    counts
}

#[test]
fn counts_what_a_branch_changed_since_it_started_committed_or_not() {
    let dir = branched();

    let counts = since(dir.path());

    let expected = [
        ("data.bin", 0, 0),
        ("new.rs", 1, 0),
        ("src", 4, 0),
        ("src/done.rs", 1, 0),
        ("src/going.rs", 2, 0),
        ("src/moved.rs", 1, 0),
    ];
    assert_eq!(
        counts,
        expected.map(|(path, added, deleted)| (path.to_owned(), added, deleted))
    );
}

#[test]
fn a_folder_counts_what_the_branch_changed_below_it() {
    let dir = branched();

    let paths = since(&dir.path().join("src"));

    let paths: Vec<_> = paths.iter().map(|(path, ..)| path.as_str()).collect();
    assert_eq!(paths, ["done.rs", "going.rs", "moved.rs"]);
}

#[test]
fn a_commit_is_counted_by_the_next_read() {
    let dir = branched();
    let root = dir.path();
    let mut start = BranchStart::default();
    read(root, run_git, &mut start).unwrap();
    fs::write(root.join("same.rs"), "a\nb\n").unwrap();
    ok(root, &["commit", "-q", "-m", "third", "same.rs"]);

    let repo = read(root, run_git, &mut start).unwrap().unwrap();

    let since = repo.since.unwrap();
    assert_eq!(since.base.name.as_deref(), Some("main"));
    assert!(since.line_counts.contains_key(Path::new("same.rs")));
}

#[test]
fn a_file_moved_into_the_root_counts_only_the_lines_that_changed() {
    let dir = committed(&[("long.txt", &"line\n".repeat(40))]);
    let root = dir.path();
    ok(root, &["mv", "long.txt", "src/long.txt"]);
    fs::write(root.join("src/long.txt"), "line\n".repeat(41)).unwrap();

    let repo = read_repo(&root.join("src"));

    assert_eq!(counts_of(&repo, "long.txt"), Some((1, 0)));
}

#[test]
fn many_changed_files_are_each_counted() {
    let names: Vec<String> = (0..300).map(|i| format!("{i}.txt")).collect();
    let files: Vec<_> = names.iter().map(|name| (name.as_str(), "a\n")).collect();
    let dir = committed(&files);
    let root = dir.path();
    for name in &names {
        fs::write(root.join(name), "a\nb\n").unwrap();
    }

    let repo = read_repo(root);

    for name in &names {
        assert_eq!(counts_of(&repo, name), Some((1, 0)), "{name}");
    }
}

#[test]
fn a_flood_of_untracked_files_is_left_uncounted() {
    let repo = fixture_repo();
    let dir = repo.path();
    fs::write(dir.join("README.md"), "hello\nworld\n").unwrap();
    fs::create_dir(dir.join("flood")).unwrap();
    for i in 0..MAX_COUNTED_FILES {
        fs::write(dir.join(format!("flood/{i}")), "a\n").unwrap();
    }

    let repo = read_repo(dir);

    assert_eq!(counts_of(&repo, "flood"), None);
    assert_eq!(counts_of(&repo, "README.md"), Some((1, 0)));
}

#[test]
fn an_untracked_symlink_has_no_line_count() {
    let repo = fixture_repo();
    let dir = repo.path();
    std::os::unix::fs::symlink("README.md", dir.join("link-new")).unwrap();

    assert_eq!(counts_of(&read_repo(dir), "link-new"), None);
}

#[test]
fn maps_paths_from_a_subfolder_root() {
    let repo = fixture_repo();
    let dir = repo.path();
    fs::write(dir.join("src/main.rs"), "fn main() { }\n").unwrap();

    let repo = read_repo(&dir.join("src"));

    assert_eq!(
        repo.statuses,
        HashMap::from([(PathBuf::from("main.rs"), GitStatus::Modified)])
    );
}

#[test]
fn reports_ahead_behind_and_a_detached_head() {
    let origin = fixture_repo();
    let parent = tempfile::tempdir().unwrap();
    let clone = parent.path().join("clone");
    ok(
        parent.path(),
        &["clone", "-q", origin.path().to_str().unwrap(), "clone"],
    );
    fs::write(clone.join("ahead.txt"), "ahead\n").unwrap();
    ok(&clone, &["add", "ahead.txt"]);
    ok(&clone, &["commit", "-q", "-m", "ahead"]);

    let branch = read_repo(&clone).branch;
    assert_eq!(branch.ahead_behind, Some((1, 0)));
    assert_eq!(branch.upstream.as_deref(), Some("origin/main"));

    ok(&clone, &["checkout", "-q", "--detach"]);
    let sha = String::from_utf8(git(&clone, &["rev-parse", "HEAD"]).stdout).unwrap();

    let branch = read_repo(&clone).branch;
    assert_eq!(branch.head, Head::Detached(sha[..7].to_owned()));
    assert_eq!(branch.upstream, None);
}

#[test]
fn a_folder_outside_any_repo_reads_as_none() {
    let dir = tempfile::tempdir().unwrap();

    assert_eq!(
        read(dir.path(), run_git, &mut BranchStart::default()).unwrap(),
        None
    );
}

#[test]
fn a_repo_with_no_commits_reads_its_branch_and_entries() {
    let dir = tempfile::tempdir().unwrap();
    ok(dir.path(), &["init", "-q", "-b", "main"]);
    fs::write(dir.path().join("a.txt"), "a\n").unwrap();

    let repo = read_repo(dir.path());

    assert_eq!(repo.branch.head, Head::Branch("main".into()));
    assert_eq!(
        repo.statuses.get(Path::new("a.txt")),
        Some(&GitStatus::Untracked)
    );
    assert_eq!(counts_of(&repo, "a.txt"), Some((1, 0)));
}

#[test]
fn a_folder_holding_only_ignored_files_marks_each_file() {
    let repo = fixture_repo();
    let dir = repo.path();
    fs::write(dir.join(".gitignore"), "*.log\n").unwrap();
    fs::create_dir(dir.join("logs")).unwrap();
    fs::write(dir.join("logs/a.log"), "a\n").unwrap();

    let repo = read_repo(dir);

    assert_eq!(
        repo.statuses.get(Path::new("logs/a.log")),
        Some(&GitStatus::Ignored)
    );
    assert_eq!(repo.statuses.get(Path::new("logs")), None);
}

#[test]
fn reading_leaves_the_index_untouched() {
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

    read_repo(dir);

    assert!(fs::read(dir.join(".git/index")).unwrap() == index);
}

fn status_of(read: &GitRead, path: &str) -> Option<GitStatus> {
    read.repo
        .as_ref()
        .unwrap()
        .statuses
        .get(Path::new(path))
        .copied()
}

#[test]
fn a_write_and_a_commit_show_within_a_second() {
    let repo = fixture_repo();
    let dir = repo.path();
    let second = Duration::from_secs(1);
    let (reader, reads) = GitReader::spawn(Duration::from_secs(60), run_git, Instant::now);
    reader.submit(dir.to_path_buf());
    reads.recv_timeout(second).unwrap();

    fs::write(dir.join("README.md"), "hello\nworld\n").unwrap();
    reader.submit(dir.to_path_buf());
    let read = reads.recv_timeout(second).unwrap();
    assert_eq!(read.root, dir);
    assert_eq!(status_of(&read, "README.md"), Some(GitStatus::Modified));

    ok(dir, &["add", "README.md", "conflict.txt"]);
    ok(dir, &["commit", "-q", "-m", "merged"]);
    reader.submit(dir.to_path_buf());
    assert_eq!(
        status_of(&reads.recv_timeout(second).unwrap(), "README.md"),
        None
    );
}

#[test]
fn the_poll_reads_again_without_a_request() {
    let repo = fixture_repo();
    let dir = repo.path();
    let (reader, reads) = GitReader::spawn(Duration::from_millis(100), run_git, Instant::now);
    reader.submit(dir.to_path_buf());
    reads.recv_timeout(Duration::from_secs(1)).unwrap();

    fs::write(dir.join("README.md"), "hello\nworld\n").unwrap();

    let read = reads.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(status_of(&read, "README.md"), Some(GitStatus::Modified));
}

/// Answers as git does in a repo with nothing changed, until `dir` holds a file `broken`; then
/// each `git status` fails and adds a byte to that file.
fn breakable_git(dir: &Path, args: &[&str]) -> anyhow::Result<Vec<u8>> {
    if args.contains(&"rev-parse") {
        return Ok(b"\n".to_vec());
    }
    if let Ok(mut broken) = fs::OpenOptions::new().append(true).open(dir.join("broken")) {
        broken.write_all(b"x")?;
        anyhow::bail!("broken");
    }

    Ok(Vec::new())
}

#[test]
fn polls_that_keep_failing_come_less_often() {
    let dir = tempfile::tempdir().unwrap();
    let poll = Duration::from_millis(10);
    let (mut reader, reads) = GitReader::spawn(poll, breakable_git, Instant::now);
    reader.attend(Attention {
        is_focused: false,
        is_watched: true,
    });
    reader.submit(dir.path().to_path_buf());
    reads.recv_timeout(Duration::from_secs(20)).unwrap();

    fs::write(dir.path().join("broken"), "").unwrap();

    assert!(reads.recv_timeout(Duration::from_secs(1)).is_err());
    let failed = fs::read(dir.path().join("broken")).unwrap().len();
    // Waits of 10, 20, 40, … ms fit 7 polls in a second; steady ones fit up to 100.
    assert!((1..=8).contains(&failed), "{failed}");
}

#[test]
fn an_unchanged_poll_sends_nothing() {
    let repo = fixture_repo();
    let (reader, reads) = GitReader::spawn(Duration::from_millis(100), run_git, Instant::now);
    reader.submit(repo.path().to_path_buf());
    reads.recv_timeout(Duration::from_secs(1)).unwrap();

    assert!(reads.recv_timeout(Duration::from_millis(500)).is_err());
}

/// Runs git, but fails to list the files it tracks in a folder that holds a file `broken`.
fn git_that_may_not_list(dir: &Path, args: &[&str]) -> anyhow::Result<Vec<u8>> {
    if args.contains(&"--cached") && dir.join("broken").exists() {
        anyhow::bail!("broken");
    }

    run_git(dir, args)
}

#[test]
fn a_read_outlives_a_failure_to_list_the_tracked_files_that_rules_ignore() {
    let dir = committed(&[(".gitignore", "*.log\n"), ("src/a.rs", "a\n")]);
    let root = dir.path();
    fs::write(root.join("src/kept.log"), "a\n").unwrap();
    ok(root, &["add", "-f", "src/kept.log"]);
    let (reader, reads) =
        GitReader::spawn(Duration::from_secs(60), git_that_may_not_list, Instant::now);
    let read = |root: &Path| {
        reader.submit(root.to_path_buf());
        reads.recv_timeout(Duration::from_secs(5)).unwrap()
    };
    let tracked_ignored_of = |read: GitRead| read.repo.unwrap().tracked_ignored;
    assert_eq!(
        tracked_ignored_of(read(root)),
        [PathBuf::from("src/kept.log")].into()
    );

    fs::write(root.join("broken"), "").unwrap();
    fs::write(root.join("src/broken"), "").unwrap();
    ok(root, &["add", "broken"]);

    let same_root = read(root);
    assert_eq!(status_of(&same_root, "broken"), Some(GitStatus::Added));
    assert_eq!(
        tracked_ignored_of(same_root),
        [PathBuf::from("src/kept.log")].into()
    );

    let other_root = read(&root.join("src"));
    assert_eq!(status_of(&other_root, "broken"), Some(GitStatus::Untracked));
    assert_eq!(tracked_ignored_of(other_root), [].into());
}

#[test]
fn a_file_added_in_spite_of_the_rules_is_named_from_the_next_read_on() {
    let dir = committed(&[(".gitignore", "*.log\n"), ("src/a.rs", "a\n")]);
    let root = dir.path();
    let second = Duration::from_secs(1);
    let (reader, reads) = GitReader::spawn(Duration::from_secs(60), run_git, Instant::now);
    let next_tracked_ignored = || {
        reader.submit(root.join("src"));
        let repo = reads.recv_timeout(second).unwrap().repo.unwrap();
        repo.tracked_ignored
    };
    fs::write(root.join("src/kept.log"), "a\n").unwrap();
    assert_eq!(next_tracked_ignored(), [].into());

    ok(root, &["add", "-f", "src/kept.log"]);

    assert_eq!(next_tracked_ignored(), [PathBuf::from("kept.log")].into());
}
