use std::fs::{self, Permissions};
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use std::time::{Duration, SystemTime};

use agent_filetree::git_diff::{self, Body, Change, DiffLine, FileDiff};
use agent_filetree::git_status::GitRunner;
use agent_filetree::preview::MAX_BYTES;
use agent_filetree::review::{
    Base, CommentKind, Notes, Remark, ReviewError, ReviewNews, ReviewOf, Reviewer, Snapshot, Stage,
    Suggestion, find_base,
};

use crate::support::{git, isolated_git};

#[track_caller]
fn ok(dir: &Path, args: &[&str]) {
    let output = git(dir, args);
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Writes `file`, adds it and commits it with its name as the message.
#[track_caller]
fn commit(dir: &Path, file: &str) -> String {
    fs::write(dir.join(file), format!("{file}\n")).unwrap();
    ok(dir, &["add", file]);
    ok(dir, &["commit", "--quiet", "--message", file]);

    hash(dir, "HEAD")
}

fn hash(dir: &Path, rev: &str) -> String {
    let output = git(dir, &["rev-parse", rev]);
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// A repo on `main` with one commit, `one`.
fn repo() -> tempfile::TempDir {
    let repo = tempfile::tempdir().unwrap();
    ok(repo.path(), &["init", "--quiet", "--initial-branch=main"]);
    commit(repo.path(), "one");

    repo
}

fn forks_from(name: &str, commit: String) -> Base {
    Base {
        commit,
        name: Some(name.into()),
    }
}

fn base(dir: &Path, branch: &str) -> Option<Base> {
    find_base(dir, Some(branch), isolated_git)
}

#[test]
fn a_branch_starts_where_it_left_the_default_branch() {
    let repo = repo();
    let dir = repo.path();
    let fork = hash(dir, "HEAD");
    ok(dir, &["switch", "--quiet", "--create", "feature"]);
    commit(dir, "two");
    ok(dir, &["switch", "--quiet", "main"]);
    commit(dir, "three");
    ok(dir, &["switch", "--quiet", "feature"]);

    assert_eq!(base(dir, "feature"), Some(forks_from("main", fork)));
}

#[test]
fn a_stacked_branch_starts_at_the_branch_it_was_created_from() {
    let repo = repo();
    let dir = repo.path();
    ok(dir, &["switch", "--quiet", "--create", "lower"]);
    let fork = commit(dir, "two");
    ok(dir, &["switch", "--quiet", "--create", "upper"]);
    commit(dir, "three");

    assert_eq!(base(dir, "upper"), Some(forks_from("lower", fork)));
}

#[test]
fn a_branch_created_by_name_starts_at_that_branch() {
    let repo = repo();
    let dir = repo.path();
    ok(dir, &["switch", "--quiet", "--create", "lower"]);
    let fork = commit(dir, "two");
    ok(dir, &["switch", "--quiet", "main"]);
    ok(dir, &["switch", "--quiet", "--create", "upper", "lower"]);

    assert_eq!(base(dir, "upper"), Some(forks_from("lower", fork)));
}

#[test]
fn a_branch_rebased_off_a_merged_one_starts_at_the_default_branch() {
    let repo = repo();
    let dir = repo.path();
    ok(dir, &["switch", "--quiet", "--create", "lower"]);
    commit(dir, "two");
    ok(dir, &["switch", "--quiet", "--create", "upper"]);
    commit(dir, "three");
    ok(dir, &["switch", "--quiet", "main"]);
    ok(
        dir,
        &["merge", "--quiet", "--no-ff", "--message", "merge", "lower"],
    );
    let fork = hash(dir, "HEAD");
    ok(dir, &["switch", "--quiet", "upper"]);
    ok(dir, &["rebase", "--quiet", "main"]);

    assert_eq!(base(dir, "upper"), Some(forks_from("main", fork)));
}

#[test]
fn the_default_branch_starts_at_what_its_remote_has() {
    let origin = repo();
    let clone = tempfile::tempdir().unwrap();
    let dir = clone.path();
    let url = origin.path().to_str().unwrap();
    ok(dir, &["clone", "--quiet", url, "."]);
    let pushed = hash(dir, "HEAD");
    commit(dir, "two");

    assert_eq!(base(dir, "main"), Some(forks_from("origin/main", pushed)));
}

#[test]
fn with_nothing_to_fork_from_it_starts_at_the_last_commit() {
    let repo = repo();
    let dir = repo.path();
    let last = Some(Base {
        commit: hash(dir, "HEAD"),
        name: None,
    });

    assert_eq!(base(dir, "main"), last);

    ok(dir, &["branch", "--move", "feature"]);
    assert_eq!(base(dir, "feature"), last);
}

#[test]
fn a_detached_head_starts_at_the_default_branch() {
    let repo = repo();
    let dir = repo.path();
    let fork = hash(dir, "HEAD");
    ok(dir, &["switch", "--quiet", "--detach"]);
    commit(dir, "two");

    assert_eq!(
        find_base(dir, None, isolated_git),
        Some(forks_from("main", fork))
    );
}

#[test]
fn a_repo_with_no_commit_has_no_base() {
    let repo = tempfile::tempdir().unwrap();
    ok(repo.path(), &["init", "--quiet", "--initial-branch=main"]);

    assert_eq!(base(repo.path(), "main"), None);
}

fn modified(path: &str, hunk: &str, lines: &[DiffLine]) -> FileDiff {
    let hunk = DiffLine::Hunk(hunk.into());

    FileDiff {
        path: path.into(),
        change: Change::Modified,
        body: Body::Lines(std::iter::once(hunk).chain(lines.to_vec()).collect()),
    }
}

/// What changed in `dir` since the commit `base`.
#[track_caller]
fn changed_since(dir: &Path, base: &str, git: GitRunner) -> Vec<FileDiff> {
    let files = git_diff::read_since(dir, base, git, &|| false).unwrap();
    files.unwrap().into_iter().map(|file| file.diff).collect()
}

#[test]
fn a_file_taken_from_the_index_and_written_again_shows_what_changed_in_it() {
    let repo = repo();
    let dir = repo.path();
    commit(dir, "same");
    let base = hash(dir, "HEAD");
    ok(dir, &["rm", "--quiet", "one", "same"]);
    ok(dir, &["commit", "--quiet", "--message", "gone"]);
    fs::write(dir.join("one"), "one\ntwo\n").unwrap();
    fs::write(dir.join("same"), "same\n").unwrap();
    ok(dir, &["config", "diff.noprefix", "true"]);
    ok(dir, &["config", "diff.external", "false"]);
    ok(dir, &["config", "diff.context", "0"]);
    ok(dir, &["config", "color.ui", "always"]);

    assert_eq!(
        changed_since(dir, &base, isolated_git),
        [modified(
            "one",
            "@@ -1 +1,2 @@",
            &[
                DiffLine::Context("one".into()),
                DiffLine::Added("two".into())
            ]
        )]
    );
}

#[test]
fn a_file_written_again_that_git_cannot_read_is_listed_once() {
    let repo = repo();
    let dir = repo.path();
    let base = hash(dir, "HEAD");
    ok(dir, &["rm", "--quiet", "--cached", "one"]);
    fs::set_permissions(dir.join("one"), Permissions::from_mode(0o000)).unwrap();

    assert_eq!(
        changed_since(dir, &base, isolated_git),
        [FileDiff {
            path: "one".into(),
            change: Change::Untracked,
            body: Body::Unreadable(ErrorKind::PermissionDenied),
        }]
    );
}

#[test]
fn every_kind_of_change_keeps_its_own_lines() {
    let repo = repo();
    let dir = repo.path();
    let quoted = "a \"quoted\"\nname";
    for file in ["blank", "moved", "run", "touched", "typed", quoted] {
        fs::write(dir.join(file), format!("{file}\n")).unwrap();
    }
    ok(dir, &["add", "."]);
    ok(dir, &["commit", "--quiet", "--message", "files"]);
    let base = hash(dir, "HEAD");
    fs::write(dir.join("blank"), "").unwrap();
    ok(dir, &["mv", "moved", "new place"]);
    fs::set_permissions(dir.join("run"), Permissions::from_mode(0o755)).unwrap();
    fs::File::options()
        .write(true)
        .open(dir.join("touched"))
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(60))
        .unwrap();
    fs::remove_file(dir.join("typed")).unwrap();
    std::os::unix::fs::symlink("one", dir.join("typed")).unwrap();
    fs::write(dir.join(quoted), "diff --git a/one b/one\n").unwrap();

    let files = changed_since(dir, &base, isolated_git);

    let hunk = |text: &str| DiffLine::Hunk(text.into());
    let added = |text: &str| DiffLine::Added(text.into());
    let deleted = |text: &str| DiffLine::Deleted(text.into());
    let note = |text: &str| DiffLine::Note(text.into());
    let expected = [
        (
            quoted,
            vec![
                hunk("@@ -1,2 +1 @@"),
                deleted("a \"quoted\""),
                deleted("name"),
                added("diff --git a/one b/one"),
            ],
        ),
        ("blank", vec![hunk("@@ -1 +0,0 @@"), deleted("blank")]),
        ("new place", vec![]),
        (
            "run",
            vec![note("old mode 100644"), note("new mode 100755")],
        ),
        (
            "typed",
            vec![
                hunk("@@ -1 +0,0 @@"),
                deleted("typed"),
                hunk("@@ -0,0 +1 @@"),
                added("one"),
                note("\\ No newline at end of file"),
            ],
        ),
    ];
    let expected = expected.map(|(path, lines)| (PathBuf::from(path), Body::Lines(lines)));
    let read: Vec<_> = files
        .into_iter()
        .map(|file| (file.path, file.body))
        .collect();
    assert_eq!(read, expected);
}

static GIT_CALLS: AtomicUsize = AtomicUsize::new(0);

#[test]
fn takes_no_more_git_calls_for_more_files() {
    fn counted_git(dir: &Path, args: &[&str]) -> anyhow::Result<Vec<u8>> {
        GIT_CALLS.fetch_add(1, Ordering::Relaxed);
        isolated_git(dir, args)
    }
    let repo = repo();
    let dir = repo.path();
    for file in ["two", "three", "four", "five"] {
        commit(dir, file);
    }
    let base = hash(dir, "HEAD");
    for file in ["one", "two", "three", "four", "five"] {
        fs::write(dir.join(file), "changed\n").unwrap();
    }

    assert_eq!(changed_since(dir, &base, counted_git).len(), 5);

    // The tracked files, then the untracked ones.
    assert_eq!(GIT_CALLS.load(Ordering::Relaxed), 2);
}

#[test]
fn reads_what_changed_since_a_commit_committed_or_not() {
    let repo = repo();
    let dir = repo.path();
    commit(dir, "gone");
    commit(dir, "same");
    let base = hash(dir, "HEAD");
    fs::write(dir.join("one"), "one\ntwo\n").unwrap();
    ok(dir, &["rm", "--quiet", "gone"]);
    ok(dir, &["commit", "--quiet", "--all", "--message", "change"]);
    fs::write(dir.join("one"), "one\ntwo\nthree\n").unwrap();
    fs::write(dir.join("new"), "new\n").unwrap();

    let files = changed_since(dir, &base, isolated_git);

    let added = |text: &str| DiffLine::Added(text.into());
    let hunk = |text: &str| DiffLine::Hunk(text.into());
    assert_eq!(
        files,
        [
            FileDiff {
                path: "gone".into(),
                change: Change::Deleted,
                body: Body::Lines(vec![
                    hunk("@@ -1 +0,0 @@"),
                    DiffLine::Deleted("gone".into())
                ]),
            },
            FileDiff {
                path: "new".into(),
                change: Change::Untracked,
                body: Body::Lines(vec![hunk("@@ -0,0 +1 @@"), added("new")]),
            },
            modified(
                "one",
                "@@ -1 +1,3 @@",
                &[
                    DiffLine::Context("one".into()),
                    added("two"),
                    added("three")
                ]
            ),
        ]
    );
}

#[test]
fn a_file_too_long_to_read_whole_says_so_and_takes_no_other_files_room() {
    let repo = repo();
    let dir = repo.path();
    let base = hash(dir, "HEAD");
    fs::write(dir.join("a-long"), "x\n".repeat(MAX_BYTES)).unwrap();
    fs::write(dir.join("b-short"), "new\n").unwrap();

    let files = changed_since(dir, &base, isolated_git);

    let [long, short] = &files[..] else {
        panic!("{} files", files.len());
    };
    let Body::Lines(lines) = &long.body else {
        panic!("no lines");
    };
    assert_eq!(
        lines.last(),
        Some(&DiffLine::Note("the rest is over 1 MiB".into()))
    );
    assert_eq!(
        short.body,
        Body::Lines(vec![
            DiffLine::Hunk("@@ -0,0 +1 @@".into()),
            DiffLine::Added("new".into())
        ])
    );
}

#[test]
fn stops_reading_when_told_to() {
    let repo = repo();
    let dir = repo.path();
    let base = hash(dir, "HEAD");
    fs::write(dir.join("one"), "two\n").unwrap();

    let files = git_diff::read_since(dir, &base, isolated_git, &|| true).unwrap();

    assert_eq!(files, None);
}

/// A worker that keeps its notes under `notes`, and its news.
fn reviewer(notes: &Path) -> (Reviewer, Receiver<ReviewNews>) {
    Reviewer::spawn(isolated_git, notes.to_path_buf())
}

#[track_caller]
fn next(news: &Receiver<ReviewNews>) -> ReviewNews {
    news.recv_timeout(Duration::from_secs(20)).unwrap()
}

#[track_caller]
fn read(news: &Receiver<ReviewNews>) -> Snapshot {
    match next(news) {
        ReviewNews::Read(snapshot) => snapshot,
        other => panic!("not a snapshot: {other:?}"),
    }
}

/// A repo on `feature`, with a changed test, a changed lockfile and a changed source file.
fn changed_repo() -> tempfile::TempDir {
    let repo = repo();
    let dir = repo.path();
    ok(dir, &["switch", "--quiet", "--create", "feature"]);
    fs::create_dir(dir.join("tests")).unwrap();
    commit(dir, "tests/a.rs");
    commit(dir, "Cargo.lock");
    fs::write(dir.join("main.rs"), "fn main() {}\n").unwrap();

    repo
}

#[test]
fn reads_a_branch_by_section_plain_first_then_coloured() {
    let repo = changed_repo();
    let notes = tempfile::tempdir().unwrap();
    let (worker, news) = reviewer(notes.path());

    worker.read(repo.path().join("tests"), None);

    let snapshot = read(&news);
    let paths: Vec<_> = snapshot.files.iter().map(|file| &*file.path).collect();
    assert_eq!(paths, ["main.rs", "tests/a.rs", "Cargo.lock"]);
    assert_eq!(snapshot.of.root, repo.path().canonicalize().unwrap());
    assert_eq!(snapshot.of.branch.as_deref(), Some("feature"));
    assert_eq!(snapshot.base.name.as_deref(), Some("main"));
    assert_eq!(snapshot.notes, Some(Notes::default()));
    let main = &snapshot.files[0];
    assert_eq!((main.added, main.removed), (1, 0));

    for file in &snapshot.files {
        let ReviewNews::Coloured {
            path,
            digest,
            patch,
        } = next(&news)
        else {
            panic!("not colours");
        };
        assert_eq!((&path, digest), (&file.path, file.digest));
        assert_eq!(patch.lines.len(), file.patch.lines.len());
    }
}

#[test]
fn a_file_that_did_not_change_since_keeps_its_colours() {
    let repo = changed_repo();
    let notes = tempfile::tempdir().unwrap();
    let (worker, news) = reviewer(notes.path());
    worker.read(repo.path().to_path_buf(), None);
    let first = read(&news);
    let mut coloured = Vec::new();
    for _ in &first.files {
        let ReviewNews::Coloured { patch, .. } = next(&news) else {
            panic!("not colours");
        };
        coloured.push(patch);
    }
    fs::write(repo.path().join("main.rs"), "fn main() { run() }\n").unwrap();

    worker.read(repo.path().to_path_buf(), None);

    let second = read(&news);
    assert_ne!(second.files[0].digest, first.files[0].digest);
    assert_ne!(second.files[0].patch, coloured[0]);
    assert_eq!(second.files[1].patch, coloured[1]);
    assert!(matches!(next(&news), ReviewNews::Coloured { path, .. } if path == "main.rs"));
}

/// The digest of the only file changed in `repo`, read afresh.
#[track_caller]
fn digest(repo: &Path) -> u64 {
    let notes = tempfile::tempdir().unwrap();
    let (worker, news) = reviewer(notes.path());
    worker.read(repo.to_path_buf(), None);

    let snapshot = read(&news);
    assert_eq!(snapshot.files.len(), 1, "{:?}", snapshot.files);
    snapshot.files[0].digest
}

#[test]
fn a_binary_file_has_another_digest_once_it_changes() {
    let repo = repo();
    let dir = repo.path();
    let image = dir.join("image");

    fs::write(&image, b"a\0b").unwrap();
    let untracked = digest(dir);
    assert_eq!(digest(dir), untracked);
    fs::write(&image, b"a\0bc").unwrap();
    assert_ne!(digest(dir), untracked);

    ok(dir, &["add", "image"]);
    ok(dir, &["commit", "--quiet", "--message", "image"]);
    fs::write(&image, b"a\0c").unwrap();
    let tracked = digest(dir);
    assert_eq!(digest(dir), tracked);
    fs::write(&image, b"a\0d").unwrap();
    assert_ne!(digest(dir), tracked);
}

#[test]
fn a_file_moved_from_elsewhere_has_another_digest() {
    let repo = repo();
    let dir = repo.path();
    commit(dir, "two");
    ok(dir, &["mv", "one", "new"]);
    let from_one = digest(dir);

    ok(dir, &["mv", "new", "one"]);
    ok(dir, &["mv", "two", "new"]);

    assert_ne!(digest(dir), from_one);
}

#[test]
fn notes_come_back_unless_the_reader_already_has_them() {
    let repo = changed_repo();
    let kept = tempfile::tempdir().unwrap();
    let held = ReviewOf {
        root: repo.path().canonicalize().unwrap(),
        branch: Some("feature".into()),
    };
    let mut notes = Notes::default();
    let remark = Remark {
        kind: CommentKind::Question,
        body: "Why?".into(),
        suggestion: Some(Suggestion::Delete),
    };
    notes.add("main.rs".into(), None, remark, Stage::Draft);
    let (worker, _) = reviewer(kept.path());
    worker.keep(held.clone(), notes.clone());
    drop(worker);

    let (worker, news) = reviewer(kept.path());
    worker.read(repo.path().to_path_buf(), None);
    assert_eq!(read(&news).notes, Some(notes));

    drop((worker, news));
    let (worker, news) = reviewer(kept.path());
    worker.read(repo.path().to_path_buf(), Some(held));
    assert_eq!(read(&news).notes, None);
}

#[test]
fn says_why_there_is_nothing_to_review() {
    let folder = tempfile::tempdir().unwrap();
    let notes = tempfile::tempdir().unwrap();
    let (worker, news) = reviewer(notes.path());

    worker.read(folder.path().to_path_buf(), None);
    assert_eq!(next(&news), ReviewNews::Failed(ReviewError::NotARepo));

    ok(folder.path(), &["init", "--quiet"]);
    worker.read(folder.path().to_path_buf(), None);
    assert_eq!(next(&news), ReviewNews::Failed(ReviewError::NoCommits));
}
