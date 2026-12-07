use std::assert_matches;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use std::{fs, io, thread};

use agent_filetree::commits::run_git;
use agent_filetree::preview::{
    Content, Highlighter, MAX_BYTES, MAX_PICTURE_BYTES, Oversize, PreviewDone, PreviewJob,
    PreviewKind, Previewer, load,
};
use agent_filetree::tree::CancelToken;
use image::{DynamicImage, ImageFormat};

use crate::support::fixture_repo;

const WAIT: Duration = Duration::from_secs(10);

static HIGHLIGHTER: LazyLock<Highlighter> = LazyLock::new(Highlighter::load);

fn load_at(path: &Path) -> Content {
    load(path, &HIGHLIGHTER, &|| false).unwrap()
}

fn job(path: &Path) -> PreviewJob {
    PreviewJob {
        path: path.to_path_buf(),
        kind: PreviewKind::File,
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
    let (previewer, done) = Previewer::spawn(Duration::from_millis(50), run_git);

    previewer.submit(job(&repo.path().join("README.md")));
    previewer.submit(job(&repo.path().join("src/main.rs")));

    assert_eq!(next(&done).path, repo.path().join("src/main.rs"));
    assert!(done.recv_timeout(Duration::from_secs(1)).is_err());
}

#[test]
fn the_worker_reuses_an_unchanged_file() {
    let repo = fixture_repo();
    let readme = repo.path().join("README.md");
    let (previewer, done) = Previewer::spawn(Duration::from_millis(1), run_git);

    previewer.submit(job(&readme));
    let first = next(&done).content;
    previewer.submit(job(&readme));
    let second = next(&done).content;

    assert!(Arc::ptr_eq(&first, &second));
}

#[test]
fn a_diff_job_reads_again_after_an_edit() {
    let repo = fixture_repo();
    let readme = repo.path().join("README.md");
    let (previewer, done) = Previewer::spawn(Duration::from_millis(1), run_git);
    let diff_text = |done: &Receiver<PreviewDone>| {
        let Content::Diff { lines, .. } = &*next(done).content else {
            panic!("not a diff");
        };
        lines
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    };
    let diff_job = || PreviewJob {
        kind: PreviewKind::Diff,
        ..job(&readme)
    };

    fs::write(&readme, "hello\nworld\n").unwrap();
    previewer.submit(diff_job());
    assert!(diff_text(&done).contains("world"));

    fs::write(&readme, "hello\nworld\nagain\n").unwrap();
    previewer.submit(diff_job());
    assert!(diff_text(&done).contains("again"));
}

#[test]
fn a_cancelled_job_sends_nothing_and_the_next_still_runs() {
    let repo = fixture_repo();
    let (previewer, done) = Previewer::spawn(Duration::from_millis(1), run_git);
    // A binary, which never polls the job's cancel while loading.
    let cancelled = job(&repo.path().join("binary.bin"));
    cancelled.cancel.cancel();

    previewer.submit(cancelled);
    assert!(done.recv_timeout(Duration::from_secs(2)).is_err());

    previewer.submit(job(&repo.path().join("src/main.rs")));
    assert_eq!(next(&done).path, repo.path().join("src/main.rs"));
}

/// `image.png` copied to `huge.png` and grown, sparse, past [`MAX_PICTURE_BYTES`].
fn huge_png(repo: &Path) -> PathBuf {
    let huge = repo.join("huge.png");
    fs::copy(repo.join("image.png"), &huge).unwrap();
    File::options()
        .write(true)
        .open(&huge)
        .unwrap()
        .set_len(MAX_PICTURE_BYTES + 1)
        .unwrap();
    huge
}

#[track_caller]
fn assert_picture(content: Content, width: u32, height: u32) {
    let Content::Picture(picture) = content else {
        panic!("not a picture: {content:?}");
    };
    assert_eq!((picture.width, picture.height), (width, height));
}

#[test]
fn a_png_loads_as_a_picture() {
    let repo = fixture_repo();

    assert_picture(load_at(&repo.path().join("image.png")), 1, 1);
}

#[test]
fn a_jpeg_loads_as_a_picture() {
    let repo = fixture_repo();
    let photo = repo.path().join("photo.jpg");
    DynamicImage::new_rgb8(16, 16)
        .save_with_format(&photo, ImageFormat::Jpeg)
        .unwrap();

    assert_picture(load_at(&photo), 16, 16);
}

#[test]
fn a_picture_over_50_mib_is_refused_unread() {
    let repo = fixture_repo();

    assert_eq!(
        load_at(&huge_png(repo.path())),
        Content::TooLarge(Oversize::Bytes(MAX_PICTURE_BYTES + 1))
    );
}

#[test]
fn the_worker_refuses_an_oversized_picture_and_previews_the_next() {
    let repo = fixture_repo();
    let (previewer, done) = Previewer::spawn(Duration::from_millis(50), run_git);

    previewer.submit(job(&huge_png(repo.path())));
    assert_eq!(
        *next(&done).content,
        Content::TooLarge(Oversize::Bytes(MAX_PICTURE_BYTES + 1))
    );

    previewer.submit(job(&repo.path().join("README.md")));
    assert_matches!(*next(&done).content, Content::Text { .. });
}
