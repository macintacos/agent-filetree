use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Background threads that scan folders.
pub const SCAN_WORKERS: usize = 2;

/// Folder names never scanned or walked into.
pub(super) const HEAVY_DIRS: [&str; 3] = [".git", "node_modules", "target"];

const CHUNK: usize = 64 * 1024;
const BINARY_SNIFF: usize = 8 * 1024;

/// How long one scan attempt may run, and how many attempts a scan gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanLimits {
    pub timeout: Duration,
    pub tries: u32,
}

impl ScanLimits {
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

/// A folder's recursive size and line count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Totals {
    pub bytes: u64,
    pub lines: u64,
}

/// Where a folder's background scan stands.
#[derive(Debug, Clone)]
pub enum ScanState {
    Unscanned,
    Scanning(CancelToken),
    Done(Totals),
    /// The scan gave up, or the folder is never scanned.
    Blank,
}

/// A request to scan one folder.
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
    jobs: Sender<ScanJob>,
}

impl Scanner {
    /// Starts [`SCAN_WORKERS`] threads; their results arrive on the returned receiver.
    #[must_use]
    pub fn spawn(limits: ScanLimits, clock: fn() -> Instant) -> (Scanner, Receiver<ScanDone>) {
        let (jobs, queue) = mpsc::channel();
        let (results, done) = mpsc::channel();
        let queue = Arc::new(Mutex::new(queue));

        for _ in 0..SCAN_WORKERS {
            let queue = Arc::clone(&queue);
            let results = results.clone();
            thread::spawn(move || work(&queue, &results, limits, clock));
        }

        (Scanner { jobs }, done)
    }

    pub fn submit(&self, job: ScanJob) {
        // Fails only once the result receiver is dropped, when nobody wants the result.
        let _ = self.jobs.send(job);
    }
}

fn work(
    queue: &Mutex<Receiver<ScanJob>>,
    results: &Sender<ScanDone>,
    limits: ScanLimits,
    clock: fn() -> Instant,
) {
    while let Some(job) = next_job(queue) {
        if job.cancel.is_cancelled() {
            continue;
        }

        let totals = match scan_with_retries(limits.tries, || attempt(&job, limits, clock)) {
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
    queue.lock().ok()?.recv().ok()
}

fn attempt(job: &ScanJob, limits: ScanLimits, clock: fn() -> Instant) -> Attempt {
    let deadline = clock() + limits.timeout;
    match scan_folder(&job.path, &|| {
        job.cancel.is_cancelled() || clock() >= deadline
    }) {
        Some(totals) => Attempt::Done(totals),
        None if job.cancel.is_cancelled() => Attempt::Cancelled,
        None => Attempt::TimedOut,
    }
}

enum Attempt {
    Done(Totals),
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
            Attempt::Cancelled => return Outcome::Cancelled,
            Attempt::TimedOut => {}
        }
    }
    Outcome::Blank
}

/// Totals for `dir`, honouring `.gitignore`. `None` when `stop` turned true first.
fn scan_folder(dir: &Path, stop: &dyn Fn() -> bool) -> Option<Totals> {
    let walk = ignore::WalkBuilder::new(dir)
        .hidden(false)
        .require_git(false)
        .filter_entry(|e| {
            !(e.file_type().is_some_and(|t| t.is_dir())
                && HEAVY_DIRS.iter().any(|&heavy| e.file_name() == heavy))
        })
        .build();

    let mut totals = Totals::default();
    for entry in walk {
        // ponytail: a blocking read outlasts the timeout; a per-read timeout or a
        // killable child process is the upgrade path if hung mounts matter.
        if stop() {
            return None;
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
        totals.lines += count_lines(&mut file, stop)?;
    }

    Some(totals)
}

/// The file's `\n` count, 0 for a binary file or a failed read, `None` when stopped.
fn count_lines(file: &mut File, stop: &dyn Fn() -> bool) -> Option<u64> {
    let mut buf = vec![0; CHUNK];
    let mut lines = 0;
    let mut first = true;

    loop {
        if stop() {
            return None;
        }
        let Ok(n) = file.read(&mut buf) else {
            return Some(0);
        };
        if n == 0 {
            return Some(lines);
        }
        let chunk = &buf[..n];
        if first && chunk[..n.min(BINARY_SNIFF)].contains(&0) {
            return Some(0);
        }
        first = false;
        lines += bytecount(chunk);
    }
}

fn bytecount(chunk: &[u8]) -> u64 {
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
}
