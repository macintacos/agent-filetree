use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use agent_filetree::search::{Found, Matcher, SearchJob, SearchLimits, Searcher, Syntax};
use agent_filetree::tree::CancelToken;

use crate::support::fixture_repo;

const WAIT: Duration = Duration::from_secs(10);

fn job(generation: u64, root: &Path, query: &str) -> SearchJob {
    SearchJob {
        generation,
        root: root.to_path_buf(),
        matcher: Matcher::new(query, Syntax::Literal).unwrap(),
        cancel: CancelToken::new(),
    }
}

/// Every batch up to and including the `done` one.
fn batches(found: &Receiver<Found>) -> Vec<Found> {
    let mut batches = Vec::new();
    loop {
        let batch = found.recv_timeout(WAIT).unwrap();
        let done = batch.done;
        batches.push(batch);
        if done {
            return batches;
        }
    }
}

fn search(limits: SearchLimits, root: &Path, query: &str) -> Vec<Found> {
    let (searcher, found) = Searcher::spawn(limits, Instant::now);
    searcher.submit(job(1, root, query));
    batches(&found)
}

fn paths(batches: Vec<Found>) -> Vec<PathBuf> {
    batches.into_iter().flat_map(|b| b.paths).collect()
}

#[test]
fn finds_a_match_in_a_never_opened_folder() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("a/b/c")).unwrap();
    fs::write(dir.path().join("a/b/c/needle.txt"), "").unwrap();

    let found = paths(search(SearchLimits::DEFAULT, dir.path(), "needle"));

    assert_eq!(found, [dir.path().join("a/b/c/needle.txt")]);
}

#[test]
fn honours_gitignore_and_skips_heavy_folders() {
    let repo = fixture_repo();
    let root = repo.path();
    fs::create_dir_all(root.join("nested/deeper")).unwrap();
    fs::create_dir_all(root.join("node_modules")).unwrap();
    for file in [
        "nested/deeper/needle.txt",
        "node_modules/needle.txt",
        "needle.log",
    ] {
        fs::write(root.join(file), "").unwrap();
    }

    let needles = paths(search(SearchLimits::DEFAULT, root, "needle"));
    let heads = paths(search(SearchLimits::DEFAULT, root, "HEAD"));

    assert_eq!(needles, [root.join("nested/deeper/needle.txt")]);
    assert_eq!(heads, Vec::<PathBuf>::new());
}

#[test]
fn a_20000_file_walk_streams_in_batches() {
    let dir = tempfile::tempdir().unwrap();
    for folder in 0..200 {
        let folder_path = dir.path().join(format!("dir-{folder:03}"));
        fs::create_dir(&folder_path).unwrap();
        for file in 0..100 {
            fs::write(
                folder_path.join(format!("file-{:05}", folder * 100 + file)),
                "",
            )
            .unwrap();
        }
    }
    let limits = SearchLimits {
        batch: 512,
        flush: Duration::from_secs(3600),
    };

    let batches = search(limits, dir.path(), "file");

    assert!(batches.len() > 2, "{} batches", batches.len());
    assert_eq!(paths(batches).len(), 20_000);
}

#[test]
fn a_search_cancelled_before_it_starts_sends_nothing() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("needle.txt"), "").unwrap();
    let (searcher, found) = Searcher::spawn(SearchLimits::DEFAULT, Instant::now);
    let stale = job(1, dir.path(), "needle");
    stale.cancel.cancel();

    searcher.submit(stale);
    searcher.submit(job(2, dir.path(), "needle"));

    let generations: Vec<u64> = batches(&found).iter().map(|b| b.generation).collect();
    assert!(generations.iter().all(|&g| g == 2), "{generations:?}");
}
