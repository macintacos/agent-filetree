use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::thread;
use std::time::{Duration, Instant};

use agent_filetree::watch::{self, Backend, Changes, POLL_INTERVAL, WINDOW, Watcher, git_dir};

use crate::support::{fixture_repo, git};

const ARRIVAL: Duration = Duration::from_secs(5);
const STREAM_START: Duration = Duration::from_millis(300);

fn canonical_tempdir() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = fs::canonicalize(dir.path()).unwrap();
    (dir, path)
}

fn watching(backend: Backend, root: &Path, folders: &[&Path]) -> (Watcher, Receiver<Changes>) {
    let (mut watcher, changes) = Watcher::spawn(backend, None, Instant::now);
    watcher.set_folders(root, &set(folders));
    thread::sleep(STREAM_START);
    (watcher, changes)
}

fn set(folders: &[&Path]) -> BTreeSet<PathBuf> {
    folders.iter().map(|folder| folder.to_path_buf()).collect()
}

/// Waits up to `within` for a batch naming `folder`.
fn names_folder(changes: &Receiver<Changes>, folder: &Path, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match changes.recv_timeout(left) {
            Ok(batch) if batch.folders.contains(folder) => return true,
            Ok(_) => {}
            Err(_) => return false,
        }
    }
    false
}

#[test]
fn a_created_file_names_its_folder() {
    let (_dir, root) = canonical_tempdir();
    let sub = root.join("sub");
    fs::create_dir(&sub).unwrap();
    let (_watcher, changes) = watching(Backend::Native, &root, &[&root, &sub]);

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
    let (_watcher, changes) = watching(Backend::Native, &root, &[&root, &sub]);

    fs::remove_file(sub.join("a.txt")).unwrap();
    assert!(names_folder(&changes, &sub, ARRIVAL), "delete");
    while changes.recv_timeout(WINDOW * 2).is_ok() {}

    fs::rename(sub.join("b.txt"), sub.join("c.txt")).unwrap();
    assert!(names_folder(&changes, &sub, ARRIVAL), "rename");
}

#[test]
fn a_thousand_writes_make_a_bounded_number_of_batches() {
    let (_dir, root) = canonical_tempdir();
    let sub = root.join("sub");
    fs::create_dir(&sub).unwrap();
    let (_watcher, changes) = watching(Backend::Native, &root, &[&root, &sub]);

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
    let bound = usize::try_from(writing.as_millis() / WINDOW.as_millis()).unwrap() + 1 + 3;
    assert!(
        batches.len() <= bound,
        "{} batches over {writing:?}",
        batches.len()
    );
}

#[test]
fn polling_sees_a_change_in_a_watched_folder() {
    let (_dir, root) = canonical_tempdir();
    let (_watcher, changes) = watching(Backend::Polling, &root, &[&root]);

    fs::write(root.join("new.txt"), "x").unwrap();

    assert!(names_folder(&changes, &root, POLL_INTERVAL * 3 + WINDOW));
}

#[test]
fn polling_stops_after_a_folder_is_released() {
    let (_dir, root) = canonical_tempdir();
    let sub = root.join("sub");
    fs::create_dir(&sub).unwrap();
    let (mut watcher, changes) = watching(Backend::Polling, &root, &[&root, &sub]);

    watcher.set_folders(&root, &set(&[&root]));
    fs::write(sub.join("new.txt"), "x").unwrap();

    assert!(!names_folder(&changes, &sub, POLL_INTERVAL * 3 + WINDOW));
}

#[test]
fn staging_a_file_asks_for_git() {
    let repo = fixture_repo();
    let root = fs::canonicalize(repo.path()).unwrap();
    let (mut watcher, changes) = Watcher::spawn(Backend::Native, git_dir(&root), Instant::now);
    watcher.set_folders(&root, &set(&[&root]));
    thread::sleep(STREAM_START);

    fs::write(root.join("staged.txt"), "x").unwrap();
    assert!(git(&root, &["add", "staged.txt"]).status.success());

    let deadline = Instant::now() + ARRIVAL;
    let mut asked = false;
    while let Some(left) = deadline.checked_duration_since(Instant::now())
        && let Ok(batch) = changes.recv_timeout(left)
    {
        asked |= batch.git;
        if asked {
            break;
        }
    }
    assert!(asked);
}

#[test]
fn git_dir_finds_dot_git_above_the_root() {
    let repo = fixture_repo();
    let root = fs::canonicalize(repo.path()).unwrap();
    let (_plain, plain) = canonical_tempdir();

    assert_eq!(watch::git_dir(&root.join("src")), Some(root.join(".git")));
    assert_eq!(watch::git_dir(&plain), None);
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

    assert_eq!(
        watch::git_dir(&worktree),
        Some(root.join(".git/worktrees/linked"))
    );
}
