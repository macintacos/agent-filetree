use std::path::Path;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use std::{fs, io, thread};

use agent_filetree::preview::{
    Content, Highlighter, MAX_BYTES, PreviewDone, PreviewJob, Previewer, load,
};
use agent_filetree::tree::CancelToken;

use crate::support::fixture_repo;

const WAIT: Duration = Duration::from_secs(10);

static HIGHLIGHTER: LazyLock<Highlighter> = LazyLock::new(Highlighter::load);

fn load_at(path: &Path) -> Content {
    load(path, &HIGHLIGHTER, &|| false).unwrap()
}

fn job(path: &Path) -> PreviewJob {
    PreviewJob {
        path: path.to_path_buf(),
        cancel: CancelToken::new(),
    }
}

fn next(done: &Receiver<PreviewDone>) -> PreviewDone {
    done.recv_timeout(WAIT).unwrap()
}

#[test]
fn a_file_over_1_mib_is_cut_with_its_length() {
    let repo = fixture_repo();

    let Content::Text { lines, truncated } = load_at(&repo.path().join("large.txt")) else {
        panic!("not text");
    };

    assert_eq!(truncated, Some(1_100_000));
    let bytes: usize = lines
        .iter()
        .flat_map(|line| &line.spans)
        .map(|span| span.content.len())
        .sum();
    assert_eq!(bytes, MAX_BYTES);
}

#[test]
fn a_binary_shows_its_length() {
    let repo = fixture_repo();
    assert_eq!(
        load_at(&repo.path().join("binary.bin")),
        Content::Binary { len: 3 }
    );
}

#[test]
fn a_small_file_is_highlighted_whole() {
    let repo = fixture_repo();

    let Content::Text { lines, truncated } = load_at(&repo.path().join("README.md")) else {
        panic!("not text");
    };

    let text: Vec<String> = lines.iter().map(ToString::to_string).collect();
    assert_eq!((text, truncated), (vec!["hello".to_owned()], None));
}

#[test]
fn a_broken_symlink_or_a_folder_cannot_be_read() {
    let repo = fixture_repo();
    let unreadable = |name: &str| match load_at(&repo.path().join(name)) {
        Content::Unreadable(kind) => kind,
        other => panic!("{name}: {other:?}"),
    };

    assert_eq!(unreadable("link-broken"), io::ErrorKind::NotFound);
    assert_eq!(unreadable("src"), io::ErrorKind::IsADirectory);
}

#[test]
fn a_fifo_is_special_and_never_opened() {
    let dir = tempfile::tempdir().unwrap();
    let fifo = dir.path().join("pipe");
    nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRWXU).unwrap();

    let (sent, loaded) = mpsc::channel();
    thread::spawn(move || sent.send(load_at(&fifo)));

    assert_eq!(loaded.recv_timeout(WAIT).unwrap(), Content::Special);
}

#[test]
fn an_empty_file_has_no_lines() {
    let dir = tempfile::tempdir().unwrap();
    let empty = dir.path().join("empty.txt");
    fs::write(&empty, "").unwrap();

    assert_eq!(
        load_at(&empty),
        Content::Text {
            lines: Vec::new(),
            truncated: None
        }
    );
}

#[test]
fn the_worker_previews_the_last_of_quick_jobs() {
    let repo = fixture_repo();
    let (previewer, done) = Previewer::spawn(Duration::from_millis(50));

    previewer.submit(job(&repo.path().join("README.md")));
    previewer.submit(job(&repo.path().join("src/main.rs")));

    assert_eq!(next(&done).path, repo.path().join("src/main.rs"));
    assert!(done.recv_timeout(Duration::from_secs(1)).is_err());
}

#[test]
fn the_worker_reuses_an_unchanged_file() {
    let repo = fixture_repo();
    let readme = repo.path().join("README.md");
    let (previewer, done) = Previewer::spawn(Duration::from_millis(1));

    previewer.submit(job(&readme));
    let first = next(&done).content;
    previewer.submit(job(&readme));
    let second = next(&done).content;

    assert!(Arc::ptr_eq(&first, &second));
}

#[test]
fn a_cancelled_job_sends_nothing_and_the_next_still_runs() {
    let repo = fixture_repo();
    let (previewer, done) = Previewer::spawn(Duration::from_millis(1));
    // A binary, which never polls the job's cancel while loading.
    let cancelled = job(&repo.path().join("binary.bin"));
    cancelled.cancel.cancel();

    previewer.submit(cancelled);
    assert!(done.recv_timeout(Duration::from_secs(2)).is_err());

    previewer.submit(job(&repo.path().join("src/main.rs")));
    assert_eq!(next(&done).path, repo.path().join("src/main.rs"));
}
