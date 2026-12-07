//! Background scans: two worker threads total each file's or folder's bytes and lines.

use std::ffi::OsStr;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// The number of background threads that scan files and folders.
pub const SCAN_WORKERS: usize = 2;

/// Folder names never scanned or walked into.
pub(crate) const HEAVY_DIRS: [&str; 3] = [".git", "node_modules", "target"];

const CHUNK: usize = 64 * 1024;
const BINARY_SNIFF: usize = 8 * 1024;

/// Whether `name` is a folder never scanned or walked into.
pub(super) fn is_heavy(name: &OsStr) -> bool {
    HEAVY_DIRS.iter().any(|&heavy| name == heavy)
}

/// How long one scan attempt may run, and how many attempts a scan gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanLimits {
    pub timeout: Duration,
    pub tries: u32,
}

impl ScanLimits {
    /// 15 s per attempt, three attempts.
    pub const DEFAULT: ScanLimits = ScanLimits {
        timeout: Duration::from_secs(15),
        tries: 3,
    };
}

/// A shared flag that stops a scan.
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    #[must_use]
    pub fn new() -> CancelToken {
        CancelToken::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// A file's or folder's recursive size and line count.
///
/// `lines` skips files whose first 8 KiB holds a NUL byte; `bytes` counts every file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Totals {
    pub bytes: u64,
    pub lines: u64,
}

/// Where a file's or folder's background scan stands.
#[derive(Debug, Clone)]
pub enum ScanState {
    Unscanned,
    Scanning(CancelToken),
    Done(Totals),
    /// The scan gave up, or the folder is never scanned.
    Blank,
}

impl ScanState {
    /// Stops a running scan and forgets it, so the file or folder is requested again.
    pub(super) fn cancel(&mut self) {
        if let ScanState::Scanning(token) = self {
            token.cancel();
            *self = ScanState::Unscanned;
        }
    }
}

/// A request to scan one file or folder.
#[derive(Debug, Clone)]
pub struct ScanJob {
    pub path: PathBuf,
    pub cancel: CancelToken,
}

/// A finished scan. `totals` is `None` when the scan came back blank.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanDone {
    pub path: PathBuf,
    pub totals: Option<Totals>,
}

/// The job queue of the background scan workers.
#[derive(Debug)]
pub struct Scanner {
    jobs: Option<Sender<ScanJob>>,
    shutdown: CancelToken,
    workers: Vec<JoinHandle<()>>,
}

impl Scanner {
    /// Starts [`SCAN_WORKERS`] threads; their results arrive on the returned receiver.
    ///
    /// Dropping the `Scanner` stops and joins them.
    #[must_use]
    pub fn spawn(
        limits: ScanLimits,
        clock: impl Fn() -> Instant + Clone + Send + 'static,
    ) -> (Scanner, Receiver<ScanDone>) {
        let (jobs, queue) = mpsc::channel();
        let (results, done) = mpsc::channel();
        let queue = Arc::new(Mutex::new(queue));
        let shutdown = CancelToken::new();

        let workers = (0..SCAN_WORKERS)
            .map(|_| {
                let queue = Arc::clone(&queue);
                let results = results.clone();
                let shutdown = shutdown.clone();
                let clock = clock.clone();
                thread::spawn(move || {
                    run_worker(
                        &queue,
                        &results,
                        limits,
                        &|| shutdown.is_cancelled(),
                        &clock,
                    );
                })
            })
            .collect();

        let scanner = Scanner {
            jobs: Some(jobs),
            shutdown,
            workers,
        };

        (scanner, done)
    }

    /// Queues a file or folder scan; its result arrives on the receiver from [`Scanner::spawn`],
    /// unless the job is cancelled first.
    pub fn submit(&self, job: ScanJob) {
        if let Some(jobs) = &self.jobs {
            // Fails only after every worker panicked, when nothing would scan it.
            let _ = jobs.send(job);
        }
    }
}

impl Drop for Scanner {
    fn drop(&mut self) {
        self.shutdown.cancel();
        self.jobs.take();
        for worker in self.workers.drain(..) {
            // A worker panic was already reported by the panic hook.
            let _ = worker.join();
        }
    }
}

fn run_worker(
    queue: &Mutex<Receiver<ScanJob>>,
    results: &Sender<ScanDone>,
    limits: ScanLimits,
    shutdown: &dyn Fn() -> bool,
    clock: &dyn Fn() -> Instant,
) {
    while let Some(job) = next_job(queue) {
        if job.cancel.is_cancelled() || shutdown() {
            continue;
        }

        let totals =
            match scan_with_retries(limits.tries, || attempt(&job, limits, shutdown, clock)) {
                Outcome::Totals(totals) => Some(totals),
                Outcome::Blank => None,
                Outcome::Cancelled => continue,
            };

        if results
            .send(ScanDone {
                path: job.path,
                totals,
            })
            .is_err()
        {
            break;
        }
    }
}

/// The next job, or `None` once the queue closes. The lock is released on return,
/// so the other worker can take a job while this one scans.
fn next_job(queue: &Mutex<Receiver<ScanJob>>) -> Option<ScanJob> {
    queue
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .recv()
        .ok()
}

fn attempt(
    job: &ScanJob,
    limits: ScanLimits,
    shutdown: &dyn Fn() -> bool,
    clock: &dyn Fn() -> Instant,
) -> Attempt {
    let deadline = clock() + limits.timeout;
    let cancelled = || job.cancel.is_cancelled() || shutdown();

    match scan_path(&job.path, &|| cancelled() || clock() >= deadline) {
        Scan::Done(totals) => Attempt::Done(totals),
        Scan::Unreadable => Attempt::Unreadable,
        Scan::Stopped if cancelled() => Attempt::Cancelled,
        Scan::Stopped => Attempt::TimedOut,
    }
}

#[derive(Debug)]
enum Attempt {
    Done(Totals),
    Unreadable,
    TimedOut,
    Cancelled,
}

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Totals(Totals),
    Blank,
    Cancelled,
}

fn scan_with_retries(tries: u32, mut attempt: impl FnMut() -> Attempt) -> Outcome {
    for _ in 0..tries {
        match attempt() {
            Attempt::Done(totals) => return Outcome::Totals(totals),
            Attempt::Unreadable => return Outcome::Blank,
            Attempt::Cancelled => return Outcome::Cancelled,
            Attempt::TimedOut => {}
        }
    }
    Outcome::Blank
}

#[derive(Debug, PartialEq, Eq)]
enum Scan {
    Done(Totals),
    /// The file could not be opened, or the folder could not be listed.
    Unreadable,
    Stopped,
}

/// Totals for the file or folder at `path`, honouring a folder's `.gitignore` the way git
/// does.
fn scan_path(path: &Path, stop: &dyn Fn() -> bool) -> Scan {
    if path.is_file() {
        let Ok(mut file) = File::open(path) else {
            return Scan::Unreadable;
        };
        let bytes = file.metadata().map_or(0, |m| m.len());
        let mut buf = vec![0; CHUNK];
        return count_lines(&mut file, &mut buf, stop)
            .map_or(Scan::Stopped, |lines| Scan::Done(Totals { bytes, lines }));
    }
    if std::fs::read_dir(path).is_err() {
        return Scan::Unreadable;
    }

    let walk = walker(path);

    let mut buf = vec![0; CHUNK];
    let mut totals = Totals::default();
    for entry in walk {
        // ponytail: a blocking read or directory listing outlasts the timeout; a per-read
        // timeout or a killable child process is the upgrade path if hung mounts matter. It
        // also delays the companion's exit, since `Scanner::drop` joins its workers.
        if stop() {
            return Scan::Stopped;
        }
        let Ok(entry) = entry else { continue };
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let Ok(mut file) = File::open(entry.path()) else {
            continue;
        };
        let Ok(meta) = file.metadata() else { continue };

        totals.bytes += meta.len();
        let Some(lines) = count_lines(&mut file, &mut buf, stop) else {
            return Scan::Stopped;
        };
        totals.lines += lines;
    }

    Scan::Done(totals)
}

/// Walks `path` as scans do: honours `.gitignore`, keeps hidden files, never enters `.git`,
/// `node_modules` or `target`.
pub(crate) fn walker(path: &Path) -> ignore::Walk {
    ignore::WalkBuilder::new(path)
        .hidden(false)
        .ignore(false)
        .filter_entry(|e| !(e.file_type().is_some_and(|t| t.is_dir()) && is_heavy(e.file_name())))
        .build()
}

/// The `\n` count, 0 for binary content or a failed read, `None` when stopped.
fn count_lines(file: &mut impl Read, buf: &mut [u8], stop: &dyn Fn() -> bool) -> Option<u64> {
    let mut lines = 0;
    let mut first_chunk = true;

    loop {
        if stop() {
            return None;
        }
        let Ok(n) = file.read(buf) else {
            return Some(0);
        };
        if n == 0 {
            return Some(lines);
        }
        let chunk = &buf[..n];
        if first_chunk && looks_binary(chunk) {
            return Some(0);
        }
        first_chunk = false;
        lines += count_newlines(chunk);
    }
}

/// Whether a file starting with `start` is binary: a NUL within its first 8 KiB.
pub(crate) fn looks_binary(start: &[u8]) -> bool {
    start[..start.len().min(BINARY_SNIFF)].contains(&0)
}

fn count_newlines(chunk: &[u8]) -> u64 {
    chunk.iter().fold(0, |n, &b| n + u64::from(b == b'\n'))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOTALS: Totals = Totals { bytes: 5, lines: 1 };

    #[test]
    fn retries_timeouts_then_goes_blank() {
        let mut calls = 0;
        let outcome = scan_with_retries(3, || {
            calls += 1;
            Attempt::TimedOut
        });
        assert_eq!((calls, outcome), (3, Outcome::Blank));
    }

    #[test]
    fn stops_retrying_after_success() {
        let mut calls = 0;
        let outcome = scan_with_retries(3, || {
            calls += 1;
            if calls == 1 {
                Attempt::TimedOut
            } else {
                Attempt::Done(TOTALS)
            }
        });
        assert_eq!((calls, outcome), (2, Outcome::Totals(TOTALS)));
    }

    #[test]
    fn cancellation_ends_the_scan() {
        let mut calls = 0;
        let outcome = scan_with_retries(3, || {
            calls += 1;
            Attempt::Cancelled
        });
        assert_eq!((calls, outcome), (1, Outcome::Cancelled));
    }

    #[test]
    fn unreadable_folder_goes_blank_without_retrying() {
        let mut calls = 0;
        let outcome = scan_with_retries(3, || {
            calls += 1;
            Attempt::Unreadable
        });
        assert_eq!((calls, outcome), (1, Outcome::Blank));
    }

    #[test]
    fn counts_lines_across_chunks_with_a_small_buffer() {
        let mut buf = [0; 4];
        let lines = count_lines(&mut &b"a\nbb\nccc\n"[..], &mut buf, &|| false);
        assert_eq!(lines, Some(3));
    }

    #[test]
    fn cancelled_job_sends_nothing_and_the_next_still_runs() {
        let dir = tempfile::tempdir().unwrap();
        let (jobs, queue) = mpsc::channel();
        let (results, done) = mpsc::channel();
        let cancelled = ScanJob {
            path: dir.path().join("x"),
            cancel: CancelToken::new(),
        };
        cancelled.cancel.cancel();
        let live = ScanJob {
            path: dir.path().to_path_buf(),
            cancel: CancelToken::new(),
        };
        jobs.send(cancelled).unwrap();
        jobs.send(live).unwrap();
        drop(jobs);

        run_worker(
            &Mutex::new(queue),
            &results,
            ScanLimits::DEFAULT,
            &|| false,
            &Instant::now,
        );
        drop(results);

        let paths: Vec<PathBuf> = done.iter().map(|d| d.path).collect();
        assert_eq!(paths, [dir.path()]);
    }
}
