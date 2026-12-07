use std::assert_matches;
use std::cell::Cell;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::sync::mpsc::{self, TryRecvError};
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

use agent_filetree::tree::{
    CancelToken, RealFs, ScanDone, ScanJob, ScanLimits, ScanState, Scanner, SortOrder, Totals, Tree,
};

use crate::support::git;

const WAIT: Duration = Duration::from_secs(10);

fn job(path: &Path) -> ScanJob {
    ScanJob {
        path: path.to_path_buf(),
        cancel: CancelToken::new(),
    }
}

fn mkdirs(root: &Path, dirs: &[&str]) {
    for dir in dirs {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
}

fn state(tree: &Tree, path: &str) -> ScanState {
    tree.node(tree.find(Path::new(path)).unwrap())
        .scan()
        .clone()
}

fn job_names(jobs: &[ScanJob]) -> Vec<String> {
    let mut names: Vec<String> = jobs
        .iter()
        .map(|j| j.path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn scan_totals_honour_gitignore_and_skip_heavy_dirs() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    assert!(git(root, &["init", "-q"]).status.success());
    mkdirs(root, &["sub/node_modules", "sub/target"]);
    fs::write(root.join(".gitignore"), "*.log\n").unwrap();
    fs::write(root.join("sub/a.txt"), "one\ntwo\n").unwrap();
    fs::write(root.join("sub/b.log"), "x\n").unwrap();
    fs::write(root.join("sub/data.bin"), [0, 1, 2, b'\n']).unwrap();
    fs::write(root.join("sub/.hidden"), "h\n").unwrap();
    fs::write(root.join("sub/node_modules/x.js"), "x\n").unwrap();
    fs::write(root.join("sub/target/y.rs"), "y\n").unwrap();

    let (scanner, done) = Scanner::spawn(ScanLimits::DEFAULT, Instant::now);
    scanner.submit(job(&root.join("sub")));

    let totals = done.recv_timeout(WAIT).unwrap().totals;
    assert_eq!(
        totals,
        Some(Totals {
            bytes: 14,
            lines: 3
        })
    );
}

#[test]
fn a_file_job_counts_that_files_bytes_and_lines() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("f.txt");
    fs::write(&file, "one\ntwo\n").unwrap();

    let (scanner, done) = Scanner::spawn(ScanLimits::DEFAULT, Instant::now);
    scanner.submit(job(&file));

    let totals = done.recv_timeout(WAIT).unwrap().totals;
    assert_eq!(totals, Some(Totals { bytes: 8, lines: 2 }));
}

#[test]
fn an_unreadable_file_comes_back_blank() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("f.txt");
    fs::write(&file, "one\n").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();

    let (scanner, done) = Scanner::spawn(ScanLimits::DEFAULT, Instant::now);
    scanner.submit(job(&file));

    assert_eq!(done.recv_timeout(WAIT).unwrap().totals, None);
}

#[test]
fn scan_that_always_times_out_comes_back_blank() {
    let dir = tempfile::tempdir().unwrap();
    let limits = ScanLimits {
        timeout: Duration::ZERO,
        tries: 3,
    };

    let (scanner, done) = Scanner::spawn(limits, Instant::now);
    scanner.submit(job(dir.path()));

    assert_eq!(done.recv_timeout(WAIT).unwrap().totals, None);
}

#[test]
fn missing_folder_comes_back_blank() {
    let dir = tempfile::tempdir().unwrap();

    let (scanner, done) = Scanner::spawn(ScanLimits::DEFAULT, Instant::now);
    scanner.submit(job(&dir.path().join("gone")));

    assert_eq!(done.recv_timeout(WAIT).unwrap().totals, None);
}

#[test]
fn dropping_the_scanner_mid_scan_returns_and_closes_results() {
    let dir = tempfile::tempdir().unwrap();
    let (started, scanning) = mpsc::channel();
    let clock = move || {
        let _ = started.send(());
        Instant::now()
    };

    let (scanner, done) = Scanner::spawn(ScanLimits::DEFAULT, clock);
    scanner.submit(job(dir.path()));
    scanning.recv_timeout(WAIT).unwrap();
    drop(scanner);

    let closed = std::iter::repeat_with(|| done.try_recv()).find(Result::is_err);
    assert_eq!(closed, Some(Err(TryRecvError::Disconnected)));
}

#[test]
fn round_trip_records_a_folders_totals() {
    let dir = tempfile::tempdir().unwrap();
    mkdirs(dir.path(), &["a"]);
    fs::write(dir.path().join("a/f.txt"), "one\ntwo\n").unwrap();
    let mut tree = Tree::new(dir.path(), SortOrder::Name, &RealFs).unwrap();
    let (scanner, done) = Scanner::spawn(ScanLimits::DEFAULT, Instant::now);

    for job in tree.take_scan_requests() {
        scanner.submit(job);
    }
    tree.apply_scan(done.recv_timeout(WAIT).unwrap());

    let totals = Totals { bytes: 8, lines: 2 };
    assert_matches!(state(&tree, "a"), ScanState::Done(t) if t == totals);
}

#[test]
fn two_scans_run_at_once() {
    let dir = tempfile::tempdir().unwrap();
    mkdirs(dir.path(), &["a", "b"]);
    let barrier = Arc::new(Barrier::new(2));
    let waited = Cell::new(false);
    let clock = move || {
        if !waited.replace(true) {
            barrier.wait();
        }
        Instant::now()
    };

    let (scanner, done) = Scanner::spawn(ScanLimits::DEFAULT, clock);
    scanner.submit(job(&dir.path().join("a")));
    scanner.submit(job(&dir.path().join("b")));

    done.recv_timeout(WAIT).unwrap();
    done.recv_timeout(WAIT).unwrap();
}

#[test]
fn visible_files_and_folders_are_requested_once() {
    let dir = tempfile::tempdir().unwrap();
    mkdirs(dir.path(), &["a", "b", "node_modules", ".git"]);
    fs::write(dir.path().join("f.txt"), "").unwrap();
    symlink("f.txt", dir.path().join("link")).unwrap();
    let mut tree = Tree::new(dir.path(), SortOrder::Name, &RealFs).unwrap();

    let jobs = tree.take_scan_requests();

    assert_eq!(job_names(&jobs), ["a", "b", "f.txt"]);
    assert_matches!(state(&tree, "node_modules"), ScanState::Blank);
    assert_matches!(state(&tree, ".git"), ScanState::Blank);
    assert!(tree.take_scan_requests().is_empty());
}

#[test]
fn collapsing_a_folder_cancels_its_childrens_scans() {
    let dir = tempfile::tempdir().unwrap();
    mkdirs(dir.path(), &["p/q"]);
    let mut tree = Tree::new(dir.path(), SortOrder::Name, &RealFs).unwrap();
    let p = tree.find(Path::new("p")).unwrap();
    tree.expand(p, &RealFs).unwrap();
    let jobs = tree.take_scan_requests();
    let token = |name: &str| {
        jobs.iter()
            .find(|j| j.path.ends_with(name))
            .unwrap()
            .cancel
            .clone()
    };

    tree.collapse(p);

    assert!(token("p/q").is_cancelled());
    assert!(!token("p").is_cancelled());
    assert_matches!(state(&tree, "p/q"), ScanState::Unscanned);
    tree.expand(p, &RealFs).unwrap();
    assert_eq!(job_names(&tree.take_scan_requests()), ["q"]);
}

#[test]
fn dropping_the_tree_cancels_outstanding_scans() {
    let dir = tempfile::tempdir().unwrap();
    mkdirs(dir.path(), &["a", "b"]);
    let mut tree = Tree::new(dir.path(), SortOrder::Name, &RealFs).unwrap();
    let jobs = tree.take_scan_requests();

    drop(tree);

    assert!(jobs.iter().all(|j| j.cancel.is_cancelled()));
}

#[test]
fn apply_scan_records_totals() {
    let dir = tempfile::tempdir().unwrap();
    mkdirs(dir.path(), &["a", "b", "p/q"]);
    let mut tree = Tree::new(dir.path(), SortOrder::Name, &RealFs).unwrap();
    let p = tree.find(Path::new("p")).unwrap();
    tree.expand(p, &RealFs).unwrap();
    tree.take_scan_requests();
    tree.collapse(p);
    let totals = Totals { bytes: 3, lines: 1 };
    let done = |path: &str, totals| ScanDone {
        path: dir.path().join(path),
        totals,
    };

    tree.apply_scan(done("a", Some(totals)));
    tree.apply_scan(done("b", None));
    tree.apply_scan(done("p/q", Some(totals)));

    assert_matches!(state(&tree, "a"), ScanState::Done(t) if t == totals);
    assert_matches!(state(&tree, "b"), ScanState::Blank);
    assert_matches!(state(&tree, "p/q"), ScanState::Unscanned);
}
