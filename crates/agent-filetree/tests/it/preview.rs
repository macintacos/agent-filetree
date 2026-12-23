use std::assert_matches;
use std::cell::Cell;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU16;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};
use std::{fs, io, thread};

use agent_filetree::preview::{
    Content, DiffConfig, DiffGroups, DiffReader, DiffRequest, Highlighter, MAX_BYTES,
    MAX_PICTURE_BYTES, Outcome, Oversize, Patch, PreviewDone, PreviewJob, PreviewKind, Previewer,
    Reading, Watch, load,
};
use agent_filetree::tree::CancelToken;
use image::{DynamicImage, ImageFormat};
use ratatui::style::Modifier;

use crate::support::{fixture_repo, git, isolated_git};

const WAIT: Duration = Duration::from_secs(10);
/// A worker's pause that no test sits out, so whatever arrives never waited for it.
const NEVER_OVER: Duration = Duration::from_mins(10);

/// Diffs with no user config, drawn through `git_pager` on a clock that never advances, so
/// a slow draw is never named and a hung pager never times out.
fn config(git_pager: Option<&str>) -> DiffConfig {
    DiffConfig {
        git: isolated_git,
        git_pager: git_pager.map(str::to_owned),
        timeout: WAIT,
        now: frozen,
        groups: DiffGroups::Off,
    }
}

/// Reads diffs with no user config, drawn through `git_pager`.
fn reader(git_pager: Option<&str>) -> DiffReader {
    DiffReader::new(config(git_pager))
}

/// Reads diffs with no user config and no pager.
fn built_in() -> DiffReader {
    reader(Some("cat"))
}

static HIGHLIGHTER: LazyLock<Highlighter> = LazyLock::new(Highlighter::load);

fn load_at(path: &Path) -> Content {
    load(path, &HIGHLIGHTER, &|| false).unwrap()
}

fn job(path: &Path) -> PreviewJob {
    PreviewJob {
        path: path.to_path_buf(),
        kind: PreviewKind::File,
        width: Arc::new(AtomicU16::new(72)),
        reading: Reading::Open,
        cancel: CancelToken::new(),
    }
}

fn next(done: &Receiver<PreviewDone>) -> PreviewDone {
    done.recv_timeout(WAIT).unwrap()
}

/// The next preview the worker loaded.
fn loaded(done: &Receiver<PreviewDone>) -> Arc<Content> {
    match next(done).outcome {
        Outcome::Loaded(content) => content,
        drawing @ Outcome::Drawing { .. } => panic!("not loaded: {drawing:?}"),
    }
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
fn the_worker_previews_the_first_and_the_last_of_quick_jobs_after_every_pause() {
    let repo = fixture_repo();
    let paths = ["README.md", "binary.bin", "image.png", "src/main.rs"];
    let paths = paths.map(|name| repo.path().join(name));
    let (previewer, done) = Previewer::spawn(Duration::from_millis(100), built_in());

    for _ in 0..2 {
        for path in &paths {
            previewer.submit(job(path));
        }

        assert_eq!(
            [next(&done).path, next(&done).path],
            [paths[0].as_path(), paths[3].as_path()]
        );
        assert!(done.recv_timeout(Duration::from_secs(1)).is_err());
    }
}

#[test]
fn another_view_of_the_file_just_read_never_waits() {
    let (_repo, readme) = edited_repo();
    let (previewer, done) = Previewer::spawn(NEVER_OVER, built_in());

    previewer.submit(diff_job(&readme, Reading::Open));
    assert_eq!(next(&done).kind, PreviewKind::Diff);
    previewer.submit(job(&readme));

    assert_eq!(next(&done).kind, PreviewKind::File);
}

#[test]
fn a_file_that_opens_never_waits_for_a_refresh() {
    let (repo, readme) = edited_repo();
    let main = repo.path().join("src/main.rs");
    let (previewer, done) = Previewer::spawn(NEVER_OVER, built_in());

    previewer.submit(diff_job(&readme, Reading::Refresh));
    previewer.submit(job(&main));

    assert_eq!(next(&done).path, main);
}

#[test]
fn a_refresh_holds_up_no_file_that_opens_after_it() {
    let (repo, readme) = edited_repo();
    let [binary, main] = ["binary.bin", "src/main.rs"].map(|name| repo.path().join(name));
    let (previewer, done) = Previewer::spawn(Duration::from_millis(100), built_in());
    previewer.submit(diff_job(&readme, Reading::Refresh));
    loaded(&done);

    previewer.submit(job(&binary));
    previewer.submit(job(&main));

    assert_eq!([next(&done).path, next(&done).path], [binary, main]);
}

#[test]
fn quick_refreshes_read_once() {
    let (_repo, readme) = edited_repo();
    let (previewer, done) = Previewer::spawn(Duration::from_millis(100), built_in());

    for _ in 0..3 {
        previewer.submit(diff_job(&readme, Reading::Refresh));
    }

    assert_matches!(&*loaded(&done), Content::Diff { .. });
    assert!(done.recv_timeout(Duration::from_secs(1)).is_err());
}

#[test]
fn the_worker_reuses_an_unchanged_file() {
    let repo = fixture_repo();
    let readme = repo.path().join("README.md");
    let (previewer, done) = Previewer::spawn(Duration::from_millis(1), built_in());

    previewer.submit(job(&readme));
    let first = loaded(&done);
    previewer.submit(job(&readme));
    let second = loaded(&done);

    assert!(Arc::ptr_eq(&first, &second));
}

#[test]
fn a_diff_job_reads_again_after_an_edit() {
    let repo = fixture_repo();
    let readme = repo.path().join("README.md");
    let (previewer, done) = Previewer::spawn(Duration::from_millis(1), built_in());
    let diff_text = |done: &Receiver<PreviewDone>| diff_lines(&loaded(done)).join("\n");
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
fn a_cancelled_job_sends_nothing_and_the_next_runs_at_once() {
    let repo = fixture_repo();
    let (previewer, done) = Previewer::spawn(NEVER_OVER, built_in());
    // A binary, which never polls the job's cancel while loading.
    let cancelled = job(&repo.path().join("binary.bin"));
    cancelled.cancel.cancel();

    previewer.submit(cancelled);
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
    let (previewer, done) = Previewer::spawn(Duration::from_millis(50), built_in());

    previewer.submit(job(&huge_png(repo.path())));
    assert_eq!(
        *loaded(&done),
        Content::TooLarge(Oversize::Bytes(MAX_PICTURE_BYTES + 1))
    );

    previewer.submit(job(&repo.path().join("README.md")));
    assert_matches!(*loaded(&done), Content::Text { .. });
}

/// A watch that never stops a read and ignores a slow pager.
const QUIET: Watch = Watch {
    stop: &|| false,
    slow: &|_| {},
};

/// `path`'s diff through `reader`, for a preview `width` columns wide.
fn read_at(reader: &mut DiffReader, path: &Path, width: u16, reading: Reading) -> Arc<Content> {
    let request = DiffRequest {
        path,
        width,
        reading,
    };
    reader
        .read(request, &HIGHLIGHTER, &QUIET)
        .expect("never stopped")
}

/// `path`'s diff through `reader`, opened in a view 72 columns wide.
fn read_diff(reader: &mut DiffReader, path: &Path) -> Arc<Content> {
    read_at(reader, path, 72, Reading::Open)
}

fn diff_lines(content: &Content) -> Vec<String> {
    let Content::Diff { patch, paged, .. } = content else {
        panic!("not a diff: {content:?}");
    };
    match paged {
        Some(lines) => lines.iter().map(ToString::to_string).collect(),
        None => patch
            .lines
            .iter()
            .map(|line| line.text.to_string())
            .collect(),
    }
}

#[test]
fn a_changed_binarys_diff_is_its_length() {
    let repo = fixture_repo();
    let data = repo.path().join("data.bin");
    fs::write(&data, b"a\0b").unwrap();

    for width in [34, 72] {
        let content = read_at(&mut built_in(), &data, width, Reading::Open);
        assert_eq!(*content, Content::Binary { len: 3 }, "{width}");
    }

    let folder = read_at(&mut built_in(), repo.path(), 34, Reading::Open);
    assert_matches!(*folder, Content::Diff { .. });
}

/// The fixture repo with `README.md` edited.
fn edited_repo() -> (tempfile::TempDir, PathBuf) {
    let repo = fixture_repo();
    let readme = repo.path().join("README.md");
    fs::write(&readme, "hello\nworld\n").unwrap();
    (repo, readme)
}

#[test]
fn a_diff_draws_through_the_users_pager_at_the_preview_width() {
    let (_repo, readme) = edited_repo();

    let content = read_diff(&mut reader(Some("sed \"s/^/$COLUMNS|/\"")), &readme);

    let Content::Diff {
        paged: Some(lines),
        truncated: false,
        pager_failed: None,
        ..
    } = &*content
    else {
        panic!("not a pager's diff: {content:?}");
    };
    assert_eq!(
        lines[0].to_string(),
        "72|diff --git a/README.md b/README.md"
    );
    assert!(
        lines[0]
            .spans
            .iter()
            .any(|span| span.style.add_modifier.contains(Modifier::BOLD)),
        "git's colours reach the pager and come back as styles: {lines:?}"
    );
}

#[test]
fn a_view_too_narrow_for_a_pager_never_runs_it() {
    let (_repo, readme, runs, command) = counted_pager("cat");
    let mut reader = reader(Some(&command));

    for (width, count) in [(0, 0), (59, 0), (60, 1)] {
        let content = read_at(&mut reader, &readme, width, Reading::Open);

        let Content::Diff { patch, paged, .. } = &*content else {
            panic!("not a diff: {content:?}");
        };
        assert_eq!(run_count(&runs), count, "{width}");
        assert_eq!(paged.is_some(), count > 0, "{width}");
        assert_eq!(patch.lines[0].text.to_string(), "M README.md", "{width}");
    }
}

#[test]
fn a_folders_diff_groups_the_same_whoever_draws_it() {
    let repo = fixture_repo();
    let pkg = repo.path().join("pkg");
    fs::create_dir(&pkg).unwrap();
    fs::write(pkg.join("Cargo.lock"), "x\n").unwrap();
    fs::write(pkg.join("main.rs"), "x\n").unwrap();
    let headers = |git_pager: &str, header: &str| -> Vec<String> {
        let mut reader = DiffReader::new(DiffConfig {
            groups: DiffGroups::Kind,
            ..config(Some(git_pager))
        });
        diff_lines(&read_at(&mut reader, &pkg, 80, Reading::Open))
            .into_iter()
            .filter(|line| line.starts_with(header))
            .collect()
    };

    assert_eq!(
        headers("sed s/^//", "diff --git "),
        [
            "diff --git a/pkg/main.rs b/pkg/main.rs",
            "diff --git a/pkg/Cargo.lock b/pkg/Cargo.lock",
        ]
    );
    assert_eq!(headers("cat", "? "), ["? pkg/main.rs", "? pkg/Cargo.lock"]);
}

#[test]
fn a_failing_pager_leaves_the_built_in_diff_naming_it() {
    let (_repo, readme) = edited_repo();

    let content = read_diff(&mut reader(Some("false")), &readme);

    assert_matches!(
        &*content,
        Content::Diff { pager_failed: Some(failure), .. } if failure == "false exited 1"
    );
    assert_eq!(diff_lines(&content)[0], "M README.md");
}

#[test]
fn a_file_with_no_changes_never_runs_its_pager() {
    let repo = fixture_repo();

    assert_eq!(
        *read_diff(&mut reader(Some("false")), &repo.path().join(".gitignore")),
        Content::Diff {
            patch: Patch::default(),
            paged: None,
            truncated: false,
            pager_failed: None
        }
    );
}

#[test]
fn the_pager_comes_from_the_repos_git_config() {
    let (repo, readme) = edited_repo();
    assert!(
        git(repo.path(), &["config", "pager.diff", "sed s/^/cfg:/"])
            .status
            .success()
    );

    let content = read_diff(&mut reader(None), &readme);

    assert!(diff_lines(&content)[0].starts_with("cfg:"), "{content:?}");
}

#[test]
fn pager_diff_false_turns_off_the_git_pager_too() {
    let (repo, readme) = edited_repo();
    assert!(
        git(repo.path(), &["config", "pager.diff", "false"])
            .status
            .success()
    );

    let content = read_diff(&mut reader(Some("sed s/^/x/")), &readme);

    assert_eq!(diff_lines(&content)[0], "M README.md");
}

#[test]
fn a_valueless_pager_diff_pages_through_the_core_pager() {
    let (repo, readme) = edited_repo();
    assert!(
        git(repo.path(), &["config", "core.pager", "sed s/^/core:/"])
            .status
            .success()
    );
    let config = repo.path().join(".git/config");
    let mut text = fs::read_to_string(&config).unwrap();
    text.push_str("[pager]\n\tdiff\n");
    fs::write(&config, text).unwrap();

    let content = read_diff(&mut reader(None), &readme);

    assert!(diff_lines(&content)[0].starts_with("core:"), "{content:?}");
}

#[test]
fn an_empty_pager_diff_turns_off_the_git_pager_too() {
    let (repo, readme) = edited_repo();
    assert!(
        git(repo.path(), &["config", "pager.diff", ""])
            .status
            .success()
    );

    let content = read_diff(&mut reader(Some("sed s/^/x/")), &readme);

    assert_eq!(diff_lines(&content)[0], "M README.md");
}

/// The fixture repo with `README.md` edited, and a pager that logs each run to a file in
/// `.git` before running `then`.
fn counted_pager(then: &str) -> (tempfile::TempDir, PathBuf, PathBuf, String) {
    let (repo, readme) = edited_repo();
    let runs = repo.path().join(".git/pager-runs");
    let command = format!("echo run >> '{}'; {then}", runs.display());
    (repo, readme, runs, command)
}

fn run_count(runs: &Path) -> usize {
    fs::read_to_string(runs).map_or(0, |log| log.lines().count())
}

#[test]
fn a_pager_that_timed_out_is_not_run_again() {
    let (_repo, readme, runs, command) = counted_pager("sleep 30; :");
    let mut reader = DiffReader::new(DiffConfig {
        timeout: Duration::from_millis(200),
        now: Instant::now,
        ..config(Some(&command))
    });

    for _ in 0..2 {
        let content = read_diff(&mut reader, &readme);
        assert_matches!(
            &*content,
            Content::Diff { pager_failed: Some(failure), .. } if failure == "echo timed out"
        );
    }

    assert_eq!(run_count(&runs), 1);
}

#[test]
fn a_pager_that_timed_out_on_one_path_still_draws_another() {
    let (repo, readme, runs, command) = counted_pager("sleep 30; :");
    let main = repo.path().join("src/main.rs");
    fs::write(&main, "fn main() {}\n// edited\n").unwrap();
    let mut reader = DiffReader::new(DiffConfig {
        timeout: Duration::from_millis(200),
        now: Instant::now,
        ..config(Some(&command))
    });

    read_diff(&mut reader, &readme);
    read_diff(&mut reader, &main);

    assert_eq!(run_count(&runs), 2);
}

#[test]
fn quick_diff_jobs_run_the_pager_on_the_first_and_the_last() {
    let (repo, readme, runs, command) = counted_pager("cat");
    let [main, new] = ["src/main.rs", "new.rs"].map(|name| repo.path().join(name));
    fs::write(&main, "fn main() {}\n// edited\n").unwrap();
    fs::write(&new, "new\n").unwrap();
    let (previewer, done) = Previewer::spawn(Duration::from_millis(100), reader(Some(&command)));

    for path in [&readme, &new, &main] {
        previewer.submit(diff_job(path, Reading::Open));
    }

    assert_eq!([next(&done).path, next(&done).path], [readme, main]);
    assert!(done.recv_timeout(Duration::from_secs(1)).is_err());
    assert_eq!(run_count(&runs), 2);
}

/// The fixture repo with `README.md` edited, a pager that starts each line with the word in
/// `.git/flag`, and that file, holding `dark`.
fn flag_pager() -> (tempfile::TempDir, PathBuf, PathBuf, String) {
    let (repo, readme) = edited_repo();
    let flag = repo.path().join(".git/flag");
    fs::write(&flag, "dark").unwrap();
    let command = format!("sed \"s/^/$(cat '{}'):/\"", flag.display());
    (repo, readme, flag, command)
}

fn diff_job(path: &Path, reading: Reading) -> PreviewJob {
    PreviewJob {
        kind: PreviewKind::Diff,
        reading,
        ..job(path)
    }
}

#[test]
fn opening_a_diff_again_runs_its_pager_again() {
    let (_repo, readme, flag, command) = flag_pager();
    let (previewer, done) = Previewer::spawn(Duration::from_millis(1), reader(Some(&command)));
    previewer.submit(diff_job(&readme, Reading::Open));
    loaded(&done);

    fs::write(&flag, "light").unwrap();
    previewer.submit(diff_job(&readme, Reading::Open));

    let reopened = loaded(&done);
    assert!(
        diff_lines(&reopened)[0].starts_with("light:"),
        "{reopened:?}"
    );
}

#[test]
fn a_refresh_of_an_unchanged_diff_reuses_its_last_draw() {
    let (_repo, readme, flag, command) = flag_pager();
    let (previewer, done) = Previewer::spawn(Duration::from_millis(1), reader(Some(&command)));
    previewer.submit(diff_job(&readme, Reading::Open));
    let opened = loaded(&done);

    fs::write(&flag, "light").unwrap();
    previewer.submit(diff_job(&readme, Reading::Refresh));

    assert!(Arc::ptr_eq(&loaded(&done), &opened));
}

#[test]
fn a_refresh_at_a_new_width_or_after_an_edit_draws_again() {
    let (_repo, readme, runs, command) = counted_pager("sed s/^/x/");
    let mut reader = reader(Some(&command));

    read_at(&mut reader, &readme, 72, Reading::Open);
    read_at(&mut reader, &readme, 80, Reading::Refresh);
    assert_eq!(run_count(&runs), 2);

    fs::write(&readme, "hello\nagain\n").unwrap();
    read_at(&mut reader, &readme, 80, Reading::Refresh);
    assert_eq!(run_count(&runs), 3);
}

#[test]
fn a_failed_pager_runs_again_only_when_its_diff_opens_again() {
    let (_repo, readme, runs, command) = counted_pager("exit 1");
    let mut reader = reader(Some(&command));

    read_at(&mut reader, &readme, 72, Reading::Open);
    let refreshed = read_at(&mut reader, &readme, 72, Reading::Refresh);
    assert_eq!(run_count(&runs), 1);
    assert_matches!(
        &*refreshed,
        Content::Diff { pager_failed: Some(failure), .. } if failure == "echo exited 1"
    );

    read_at(&mut reader, &readme, 72, Reading::Open);
    assert_eq!(run_count(&runs), 2);
}

/// A clock that never advances.
fn frozen() -> Instant {
    static AT: LazyLock<Instant> = LazyLock::new(Instant::now);
    *AT
}

/// A clock that reads a second later on every call after its first.
fn jumps_a_second() -> Instant {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    match CALLS.fetch_add(1, Ordering::Relaxed) {
        0 => *START,
        _ => *START + Duration::from_secs(1),
    }
}

#[test]
fn a_slow_pager_is_named_while_it_draws() {
    let (_repo, readme) = edited_repo();
    let slow = DiffReader::new(DiffConfig {
        now: jumps_a_second,
        ..config(Some("sed s/^//"))
    });
    let (previewer, done) = Previewer::spawn(Duration::from_millis(1), slow);

    previewer.submit(PreviewJob {
        kind: PreviewKind::Diff,
        ..job(&readme)
    });

    assert_eq!(
        next(&done).outcome,
        Outcome::Drawing {
            pager: "sed".to_owned()
        }
    );
    assert_matches!(
        &*loaded(&done),
        Content::Diff {
            pager_failed: None,
            ..
        }
    );
}

#[test]
fn a_quick_pager_is_never_named() {
    let (_repo, readme) = edited_repo();
    let named = Cell::new(None);
    let watch = Watch {
        stop: &|| false,
        slow: &|pager| named.set(Some(pager.to_owned())),
    };

    let request = DiffRequest {
        path: &readme,
        width: 72,
        reading: Reading::Open,
    };
    let mut quick = reader(Some("sed s/^//"));
    quick.read(request, &HIGHLIGHTER, &watch);

    assert_eq!(named.take(), None);
}
