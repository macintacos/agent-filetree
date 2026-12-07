use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use agent_filetree::watch::{Backend, Changes, POLL_INTERVAL, WINDOW, Watcher, git_dir};

use crate::support::{fixture_repo, git};

const ARRIVAL: Duration = Duration::from_secs(5);
const POLLED: Duration = POLL_INTERVAL.saturating_mul(3).saturating_add(WINDOW);

fn canonical_tempdir() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = fs::canonicalize(dir.path()).unwrap();
    (dir, path)
}

fn watching(backend: Backend, root: &Path, folders: &[&Path]) -> (Watcher, Receiver<Changes>) {
    let (mut watcher, changes) = Watcher::spawn(backend, None, Instant::now);
    watcher.set_folders(root, set(folders));
    if backend == Backend::Native {
        wait_until_delivering(&changes, root);
    }
    (watcher, changes)
}

fn set(folders: &[&Path]) -> BTreeSet<PathBuf> {
    folders.iter().map(|folder| folder.to_path_buf()).collect()
}

/// Writes a probe file into `folder` until a batch names it, then drains until a quiet
/// `WINDOW * 2`, so a native stream that starts late cannot swallow the test's own write.
fn wait_until_delivering(changes: &Receiver<Changes>, folder: &Path) {
    let deadline = Instant::now() + ARRIVAL;
    let mut probe = 0;
    while !batch_where(changes, Duration::from_millis(50), |batch| {
        batch.folders.contains(folder)
    }) {
        assert!(
            Instant::now() < deadline,
            "no batch named {}",
            folder.display()
        );
        fs::write(folder.join(format!("probe-{probe}")), "").unwrap();
        probe += 1;
    }
    while changes.recv_timeout(WINDOW * 2).is_ok() {}
}

/// Waits up to `within` for a batch that is `wanted`.
fn batch_where(
    changes: &Receiver<Changes>,
    within: Duration,
    mut wanted: impl FnMut(&Changes) -> bool,
) -> bool {
    let deadline = Instant::now() + within;
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match changes.recv_timeout(left) {
            Ok(batch) if wanted(&batch) => return true,
            Ok(_) => {}
            Err(_) => return false,
        }
    }
    false
}

fn names_folder(changes: &Receiver<Changes>, folder: &Path, within: Duration) -> bool {
    batch_where(changes, within, |batch| batch.folders.contains(folder))
}

#[test]
fn a_created_file_names_its_folder() {
    let (_dir, root) = canonical_tempdir();
    let sub = root.join("sub");
    fs::create_dir(&sub).unwrap();
    let (_watcher, changes) = watching(Backend::Native, &root, &[&sub]);

    fs::write(sub.join("new.txt"), "x").unwrap();

    assert!(names_folder(&changes, &sub, ARRIVAL));
}

#[test]
fn deleting_and_renaming_name_the_folder() {
    let (_dir, root) = canonical_tempdir();
    let sub = root.join("sub");
    fs::create_dir(&sub).unwrap();
    fs::write(sub.join("a.txt"), "a").unwrap();
    fs::write(sub.join("b.txt"), "b").unwrap();
    let (_watcher, changes) = watching(Backend::Native, &root, &[&sub]);

    fs::remove_file(sub.join("a.txt")).unwrap();
    assert!(names_folder(&changes, &sub, ARRIVAL), "delete");
    while changes.recv_timeout(WINDOW * 2).is_ok() {}

    fs::rename(sub.join("b.txt"), sub.join("c.txt")).unwrap();
    assert!(names_folder(&changes, &sub, ARRIVAL), "rename");
}

#[test]
fn a_folder_made_again_is_still_watched_after_a_rewatch() {
    let (_dir, root) = canonical_tempdir();
    let sub = root.join("sub");
    fs::create_dir(&sub).unwrap();
    let (mut watcher, changes) = watching(Backend::Native, &root, &[&sub]);

    fs::remove_dir_all(&sub).unwrap();
    fs::create_dir(&sub).unwrap();
    let mut named = BTreeSet::new();
    assert!(batch_where(&changes, ARRIVAL, |batch| {
        named.clone_from(&batch.folders);
        batch.folders.contains(&root)
    }));
    watcher.rewatch(&named);
    while changes.recv_timeout(WINDOW * 2).is_ok() {}

    fs::write(sub.join("x"), "x").unwrap();

    assert!(names_folder(&changes, &sub, ARRIVAL));
}

#[test]
fn a_thousand_writes_make_a_bounded_number_of_batches() {
    let (_dir, root) = canonical_tempdir();
    let sub = root.join("sub");
    fs::create_dir(&sub).unwrap();
    let (_watcher, changes) = watching(Backend::Native, &root, &[&sub]);

    let started = Instant::now();
    for i in 0..1_000 {
        fs::write(sub.join(format!("{i}.txt")), "x").unwrap();
    }
    let writing = started.elapsed();

    let batches: Vec<Changes> =
        std::iter::from_fn(|| changes.recv_timeout(Duration::from_secs(1)).ok()).collect();
    let allowed = set(&[&root, &sub]);
    assert_ne!(batches.len(), 0);
    for batch in &batches {
        assert!(batch.folders.is_subset(&allowed), "{batch:?}");
    }
    // One batch per window of writing, one for the window still open when writing
    // stopped, and three for scheduler jitter.
    let bound = usize::try_from(writing.as_millis() / WINDOW.as_millis()).unwrap() + 1 + 3;
    assert!(
        batches.len() <= bound,
        "{} batches over {writing:?}",
        batches.len()
    );
}

#[test]
fn polling_watches_the_root_unasked() {
    let (_dir, root) = canonical_tempdir();
    let (_watcher, changes) = watching(Backend::Polling, &root, &[]);

    fs::write(root.join("new.txt"), "x").unwrap();

    assert!(names_folder(&changes, &root, POLLED));
}

#[test]
fn polling_stops_after_a_folder_is_released() {
    let (_dir, root) = canonical_tempdir();
    let sub = root.join("sub");
    fs::create_dir(&sub).unwrap();
    let (mut watcher, changes) = watching(Backend::Polling, &root, &[&sub]);

    watcher.set_folders(&root, BTreeSet::new());
    fs::write(sub.join("new.txt"), "x").unwrap();

    assert!(!names_folder(&changes, &sub, POLLED));
}

fn re_rooting_moves_the_watch(backend: Backend, within: Duration) {
    let (_a, root_a) = canonical_tempdir();
    let (_b, root_b) = canonical_tempdir();
    let (mut watcher, changes) = watching(backend, &root_a, &[]);

    watcher.set_folders(&root_b, BTreeSet::new());
    if backend == Backend::Native {
        wait_until_delivering(&changes, &root_b);
    }
    fs::write(root_a.join("old.txt"), "x").unwrap();
    fs::write(root_b.join("new.txt"), "x").unwrap();

    let mut named = BTreeSet::new();
    let deadline = Instant::now() + within;
    while let Some(left) = deadline.checked_duration_since(Instant::now())
        && let Ok(batch) = changes.recv_timeout(left)
    {
        named.extend(batch.folders);
    }
    assert!(named.contains(&root_b), "{named:?}");
    assert!(!named.contains(&root_a), "{named:?}");
}

#[test]
fn re_rooting_moves_the_native_watch() {
    re_rooting_moves_the_watch(Backend::Native, Duration::from_secs(1));
}

#[test]
fn re_rooting_moves_the_polling_watch() {
    re_rooting_moves_the_watch(Backend::Polling, POLLED);
}

#[test]
fn staging_a_file_asks_for_git() {
    let repo = fixture_repo();
    let root = fs::canonicalize(repo.path()).unwrap();
    let (mut watcher, changes) = Watcher::spawn(Backend::Native, git_dir(&root), Instant::now);
    watcher.set_folders(&root, BTreeSet::new());
    wait_until_delivering(&changes, &root);

    fs::write(root.join("staged.txt"), "x").unwrap();
    assert!(git(&root, &["add", "staged.txt"]).status.success());

    assert!(batch_where(&changes, ARRIVAL, |batch| batch.git));
}

#[test]
fn git_dir_finds_dot_git_above_the_root() {
    let repo = fixture_repo();
    let root = fs::canonicalize(repo.path()).unwrap();
    let (_plain, plain) = canonical_tempdir();

    assert_eq!(git_dir(&root.join("src")), Some(root.join(".git")));
    assert_eq!(git_dir(&plain), None);
}

#[test]
fn git_dir_follows_a_linked_worktrees_gitdir_file() {
    let repo = fixture_repo();
    let root = fs::canonicalize(repo.path()).unwrap();
    let (_holder, holder) = canonical_tempdir();
    let worktree = holder.join("linked");
    let added = git(
        &root,
        &["worktree", "add", "-q", worktree.to_str().unwrap(), "HEAD"],
    );
    assert!(added.status.success(), "{added:?}");

    assert_eq!(git_dir(&worktree), Some(root.join(".git/worktrees/linked")));
}
