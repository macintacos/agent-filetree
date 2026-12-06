use std::cell::Cell;
use std::fs;
use std::path::Path;
use std::sync::Barrier;
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use agent_filetree::tree::{
    CancelToken, RealFs, ScanDone, ScanJob, ScanLimits, ScanState, Scanner, SortOrder, Totals, Tree,
};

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
    mkdirs(root, &["sub/node_modules", "sub/target", "sub/.git"]);
    fs::write(root.join(".gitignore"), "*.log\n").unwrap();
    fs::write(root.join("sub/a.txt"), "one\ntwo\n").unwrap();
    fs::write(root.join("sub/b.log"), "x\n").unwrap();
    fs::write(root.join("sub/data.bin"), [0, 1, 2, b'\n']).unwrap();
    fs::write(root.join("sub/.hidden"), "h\n").unwrap();
    fs::write(root.join("sub/node_modules/x.js"), "x\n").unwrap();
    fs::write(root.join("sub/target/y.rs"), "y\n").unwrap();
    fs::write(root.join("sub/.git/HEAD"), "ref\n").unwrap();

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
fn cancelled_scan_sends_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let job = job(dir.path());
    job.cancel.cancel();

    let (scanner, done) = Scanner::spawn(ScanLimits::DEFAULT, Instant::now);
    scanner.submit(job);

    assert_eq!(
        done.recv_timeout(Duration::from_millis(500)),
        Err(RecvTimeoutError::Timeout)
    );
}

static START: Barrier = Barrier::new(2);

thread_local! {
    static WAITED: Cell<bool> = const { Cell::new(false) };
}

fn meeting_clock() -> Instant {
    if !WAITED.replace(true) {
        START.wait();
    }
    Instant::now()
}

#[test]
fn two_scans_run_at_once() {
    let dir = tempfile::tempdir().unwrap();
    mkdirs(dir.path(), &["a", "b"]);

    let (scanner, done) = Scanner::spawn(ScanLimits::DEFAULT, meeting_clock);
    scanner.submit(job(&dir.path().join("a")));
    scanner.submit(job(&dir.path().join("b")));

    done.recv_timeout(WAIT).unwrap();
    done.recv_timeout(WAIT).unwrap();
}

#[test]
fn visible_folders_are_requested_once() {
    let dir = tempfile::tempdir().unwrap();
    mkdirs(dir.path(), &["a", "b", "node_modules", ".git"]);
    fs::write(dir.path().join("f.txt"), "").unwrap();
    let mut tree = Tree::new(dir.path(), SortOrder::Name, &RealFs).unwrap();

    let jobs = tree.take_scan_requests();

    assert_eq!(job_names(&jobs), ["a", "b"]);
    assert!(matches!(state(&tree, "node_modules"), ScanState::Blank));
    assert!(matches!(state(&tree, ".git"), ScanState::Blank));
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
    assert!(matches!(state(&tree, "p/q"), ScanState::Unscanned));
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

    assert!(matches!(state(&tree, "a"), ScanState::Done(t) if t == totals));
    assert!(matches!(state(&tree, "b"), ScanState::Blank));
    assert!(matches!(state(&tree, "p/q"), ScanState::Unscanned));
}
