//! The preview worker: one thread that takes the first job at once and of those that follow
//! within a pause only the last, reads and highlights its file (or decodes it when it is a
//! picture, or reads its git diff, never cached), and caches recent file results.

use std::collections::VecDeque;
use std::fs::{self, File, Metadata};
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, SystemTime};

use super::{Content, DiffConfig, Highlighter, PreviewKind, Start, load_diff, picture, read_start};
use crate::git_diff::{DiffScope, TreeBase};
use crate::tree::CancelToken;
use crate::worker::Worker;

/// How many recent previews the worker keeps.
const CACHE_SIZE: usize = 16;

/// Why a preview job reads its path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reading {
    /// The node opens anew.
    Open,
    /// The diff on screen is read again, so the job waits out the pause for a newer one.
    Refresh,
}

/// A request to preview one path.
#[derive(Debug, Clone)]
pub struct PreviewJob {
    pub path: PathBuf,
    pub kind: PreviewKind,
    /// As [`DiffScope::known`].
    pub base: Option<TreeBase>,
    pub reading: Reading,
    pub cancel: CancelToken,
}

/// What a job loaded for one path.
#[derive(Debug, Clone, PartialEq)]
pub struct PreviewDone {
    pub path: PathBuf,
    pub kind: PreviewKind,
    pub content: Arc<Content>,
}

/// The preview worker's job queue.
#[derive(Debug)]
pub struct Previewer {
    worker: Worker<PreviewJob>,
}

impl Previewer {
    /// Starts the worker, which loads the [`Highlighter`] first and sends each result on the
    /// returned receiver. A path that opens is read at once, unless another opened less than
    /// `pause` before. That one, or a refresh, is read when `pause` passes with no newer job.
    /// Diff jobs read with `diff_config`.
    ///
    /// Dropping the `Previewer` stops and joins it.
    #[must_use]
    pub fn spawn(pause: Duration, diff_config: DiffConfig) -> (Previewer, Receiver<PreviewDone>) {
        let (results, done) = mpsc::channel();

        let worker = Worker::spawn(move |queue, shutdown| {
            let jobs = Jobs {
                queue,
                pause,
                opened: None,
            };
            run_worker(jobs, &results, diff_config, &shutdown);
        });

        (Previewer { worker }, done)
    }

    /// Queues a preview; its result arrives on the receiver from [`Previewer::spawn`], unless
    /// a newer job or its cancellation comes first.
    pub fn submit(&self, job: PreviewJob) {
        self.worker.submit(job);
    }
}

fn run_worker(
    mut jobs: Jobs,
    results: &Sender<PreviewDone>,
    diff_config: DiffConfig,
    shutdown: &CancelToken,
) {
    let highlighter = Highlighter::load();
    let mut cache = Cache::default();

    while let Some(job) = jobs.next() {
        if job.cancel.is_cancelled() || shutdown.is_cancelled() {
            continue;
        }
        if job.reading == Reading::Open {
            jobs.opened = Some(job.path.clone());
        }

        let content = match job.kind {
            PreviewKind::File => preview(&job, &highlighter, &mut cache, shutdown),
            PreviewKind::Diff => diff(&job, diff_config, &highlighter, shutdown),
        };
        let Some(content) = content else {
            continue;
        };

        if results
            .send(PreviewDone {
                path: job.path,
                kind: job.kind,
                content,
            })
            .is_err()
        {
            break;
        }
    }
}

/// The jobs sent to the worker, and which of them run.
struct Jobs {
    queue: Receiver<PreviewJob>,
    pause: Duration,
    /// The path that opened last, until `pause` has passed since its read.
    opened: Option<PathBuf>,
}

impl Jobs {
    /// The next job to run, any older one dropped; `None` once the queue closes.
    fn next(&mut self) -> Option<PreviewJob> {
        let mut latest = None;
        loop {
            if latest.as_ref().is_some_and(|job| !self.waits(job)) {
                return latest;
            }

            match self.queue.recv_timeout(self.pause) {
                Ok(job) => latest = Some(job),
                Err(RecvTimeoutError::Disconnected) => return None,
                Err(RecvTimeoutError::Timeout) => {
                    self.opened = None;
                    if latest.is_some() {
                        return latest;
                    }
                    latest = Some(self.queue.recv().ok()?);
                }
            }
        }
    }

    /// Whether a newer job may still take `job`'s place.
    fn waits(&self, job: &PreviewJob) -> bool {
        let follows_another = self.opened.as_ref().is_some_and(|path| *path != job.path);

        job.reading == Reading::Refresh || follows_another
    }
}

/// The cached content when the file is unchanged, else freshly loaded and cached; `None` when
/// cancelled.
fn preview(
    job: &PreviewJob,
    highlighter: &Highlighter,
    cache: &mut Cache,
    shutdown: &CancelToken,
) -> Option<Arc<Content>> {
    let meta = fs::metadata(&job.path);
    let stamp = meta.as_ref().ok().and_then(|meta| {
        Some(Stamp {
            len: meta.len(),
            modified: meta.modified().ok()?,
        })
    });
    if let Some(stamp) = stamp
        && let Some(content) = cache.get(&job.path, stamp)
    {
        return Some(content);
    }

    let stop = || job.cancel.is_cancelled() || shutdown.is_cancelled();
    let content = Arc::new(load_with_metadata(&job.path, meta, highlighter, &stop)?);

    if let Some(stamp) = stamp
        && matches!(
            *content,
            Content::Text { .. }
                | Content::Binary { .. }
                | Content::Picture(_)
                | Content::TooLarge(_)
        )
    {
        cache.insert(job.path.clone(), stamp, Arc::clone(&content));
    }
    Some(content)
}

/// The diff of the job's path, read again for every job: it changes when the index or HEAD moves
/// without the file changing. `None` when cancelled.
fn diff(
    job: &PreviewJob,
    diff_config: DiffConfig,
    highlighter: &Highlighter,
    shutdown: &CancelToken,
) -> Option<Arc<Content>> {
    let stop = || job.cancel.is_cancelled() || shutdown.is_cancelled();

    let scope = DiffScope {
        path: &job.path,
        known: job.base.as_ref(),
        groups: diff_config.groups,
    };

    load_diff(scope, diff_config.git, highlighter, &stop).map(Arc::new)
}

/// Reads and highlights the file at `path`, or decodes it when it is a PNG or JPEG, opening
/// only a regular file; `None` once `stop` returns true while highlighting (a picture's
/// decode does not stop).
#[must_use]
pub fn load(path: &Path, highlighter: &Highlighter, stop: &dyn Fn() -> bool) -> Option<Content> {
    load_with_metadata(path, fs::metadata(path), highlighter, stop)
}

/// [`load`], given what `fs::metadata` (which follows symlinks) said of `path`.
fn load_with_metadata(
    path: &Path,
    meta: io::Result<Metadata>,
    highlighter: &Highlighter,
    stop: &dyn Fn() -> bool,
) -> Option<Content> {
    let meta = match meta {
        Ok(meta) => meta,
        Err(error) => return Some(Content::Unreadable(error.kind())),
    };
    if meta.is_dir() {
        return Some(Content::Unreadable(io::ErrorKind::IsADirectory));
    }
    if !meta.is_file() {
        return Some(Content::Special);
    }

    let len = meta.len();
    let mut file = match File::open(path) {
        Ok(file) => BufReader::new(file),
        Err(error) => return Some(Content::Unreadable(error.kind())),
    };

    let format = match file.fill_buf() {
        Ok(start) => picture::sniff(start),
        Err(error) => return Some(Content::Unreadable(error.kind())),
    };
    if let Some(format) = format {
        return Some(picture::load_picture(file, format, len));
    }

    match read_start(&mut file) {
        Err(error) => Some(Content::Unreadable(error.kind())),
        Ok(Start::Binary) => Some(Content::Binary { len }),
        Ok(Start::Text { text, truncated }) => {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            Some(Content::Text {
                lines: highlighter.highlight(&name, &text, stop)?,
                truncated: truncated.then_some(len),
            })
        }
    }
}

/// What marks a file as unchanged since it was cached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: SystemTime,
}

#[derive(Debug)]
struct Entry {
    path: PathBuf,
    stamp: Stamp,
    content: Arc<Content>,
}

/// The most recent previews, newest first, keyed by path and [`Stamp`].
// ponytail: bounded by entry count, not bytes: an entry holds up to 1 MiB of text or a
// picture of at most 1024×1024 pixels (up to 8 MiB for a 16-bit PNG); bound by bytes if
// that ever shows in memory.
#[derive(Debug, Default)]
struct Cache(VecDeque<Entry>);

impl Cache {
    /// The entry for an unchanged file, moved to the front.
    fn get(&mut self, path: &Path, stamp: Stamp) -> Option<Arc<Content>> {
        let at = self
            .0
            .iter()
            .position(|entry| entry.path == path && entry.stamp == stamp)?;
        let entry = self.0.remove(at)?;
        let content = Arc::clone(&entry.content);
        self.0.push_front(entry);
        Some(content)
    }

    fn insert(&mut self, path: PathBuf, stamp: Stamp, content: Arc<Content>) {
        self.0.retain(|entry| entry.path != path);
        self.0.push_front(Entry {
            path,
            stamp,
            content,
        });
        self.0.truncate(CACHE_SIZE);
    }
}

#[cfg(test)]
mod tests {
    use std::assert_matches;
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    const T0: SystemTime = SystemTime::UNIX_EPOCH;

    fn stamp(len: u64, modified: SystemTime) -> Stamp {
        Stamp { len, modified }
    }

    fn path(n: usize) -> PathBuf {
        PathBuf::from(format!("f{n}"))
    }

    fn content() -> Arc<Content> {
        Arc::new(Content::Binary { len: 0 })
    }

    #[test]
    fn the_cache_keeps_the_newest_sixteen() {
        let mut cache = Cache::default();
        for n in 0..=CACHE_SIZE {
            cache.insert(path(n), stamp(0, T0), content());
        }

        assert!(cache.get(&path(0), stamp(0, T0)).is_none());
        for n in 1..=CACHE_SIZE {
            assert!(cache.get(&path(n), stamp(0, T0)).is_some(), "f{n}");
        }
    }

    #[test]
    fn a_cache_hit_moves_to_the_front() {
        let mut cache = Cache::default();
        for n in 0..CACHE_SIZE {
            cache.insert(path(n), stamp(0, T0), content());
        }

        assert!(cache.get(&path(0), stamp(0, T0)).is_some());
        cache.insert(path(CACHE_SIZE), stamp(0, T0), content());

        assert!(cache.get(&path(0), stamp(0, T0)).is_some());
        assert!(cache.get(&path(1), stamp(0, T0)).is_none());
    }

    #[test]
    fn a_changed_length_or_time_misses() {
        let mut cache = Cache::default();
        cache.insert(path(0), stamp(1, T0), content());

        assert!(cache.get(&path(0), stamp(2, T0)).is_none());
        assert!(
            cache
                .get(&path(0), stamp(1, T0 + Duration::from_secs(1)))
                .is_none()
        );
        assert!(cache.get(&path(0), stamp(1, T0)).is_some());
    }

    #[test]
    fn an_unreadable_file_reads_once_it_becomes_readable() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("secret");
        fs::write(&file, "hi\n").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
        let highlighter = Highlighter::load();
        let mut cache = Cache::default();
        let job = PreviewJob {
            path: file.clone(),
            kind: PreviewKind::File,
            base: None,
            reading: Reading::Open,
            cancel: CancelToken::new(),
        };
        let mut preview = || preview(&job, &highlighter, &mut cache, &CancelToken::new()).unwrap();

        assert_eq!(
            *preview(),
            Content::Unreadable(io::ErrorKind::PermissionDenied)
        );

        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        assert_matches!(&*preview(), Content::Text { lines, .. } if lines.len() == 1);
    }
}
