//! The preview worker: one thread that debounces jobs, reads and highlights the last, and
//! caches recent results.

use std::collections::VecDeque;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime};

use super::{Content, Highlighter, Start, read_start};
use crate::tree::CancelToken;

/// How many recent previews the worker keeps.
pub const CACHE_SIZE: usize = 16;

/// A request to preview one file.
#[derive(Debug, Clone)]
pub struct PreviewJob {
    pub path: PathBuf,
    pub cancel: CancelToken,
}

/// A finished preview.
#[derive(Debug, Clone, PartialEq)]
pub struct PreviewDone {
    pub path: PathBuf,
    pub content: Arc<Content>,
}

/// The preview worker's job queue.
#[derive(Debug)]
pub struct Previewer {
    jobs: Option<Sender<PreviewJob>>,
    shutdown: CancelToken,
    worker: Option<JoinHandle<()>>,
}

impl Previewer {
    /// Starts the worker, which loads the [`Highlighter`] first, takes jobs until `debounce`
    /// passes with no newer one, and sends each result on the returned receiver.
    ///
    /// Dropping the `Previewer` stops and joins it.
    #[must_use]
    pub fn spawn(debounce: Duration) -> (Previewer, Receiver<PreviewDone>) {
        let (jobs, queue) = mpsc::channel();
        let (results, done) = mpsc::channel();
        let shutdown = CancelToken::new();

        let worker = {
            let shutdown = shutdown.clone();
            thread::spawn(move || run_worker(&queue, &results, debounce, &shutdown))
        };

        let previewer = Previewer {
            jobs: Some(jobs),
            shutdown,
            worker: Some(worker),
        };

        (previewer, done)
    }

    /// Queues a preview; its result arrives on the receiver from [`Previewer::spawn`], unless
    /// a newer job or its cancellation comes first.
    pub fn submit(&self, job: PreviewJob) {
        if let Some(jobs) = &self.jobs {
            // Fails only after the worker panicked, when nothing would preview it.
            let _ = jobs.send(job);
        }
    }
}

impl Drop for Previewer {
    fn drop(&mut self) {
        self.shutdown.cancel();
        self.jobs.take();
        if let Some(worker) = self.worker.take() {
            // A worker panic was already reported by the panic hook.
            let _ = worker.join();
        }
    }
}

fn run_worker(
    queue: &Receiver<PreviewJob>,
    results: &Sender<PreviewDone>,
    debounce: Duration,
    shutdown: &CancelToken,
) {
    let highlighter = Highlighter::load();
    let mut cache = Cache::default();

    while let Some(job) = next_settled(queue, debounce) {
        if job.cancel.is_cancelled() || shutdown.is_cancelled() {
            continue;
        }

        let Some(content) = preview(&job, &highlighter, &mut cache, shutdown) else {
            continue;
        };

        if results
            .send(PreviewDone {
                path: job.path,
                content,
            })
            .is_err()
        {
            break;
        }
    }
}

/// The last job sent before `debounce` passed with none newer; `None` once the queue closes.
fn next_settled(queue: &Receiver<PreviewJob>, debounce: Duration) -> Option<PreviewJob> {
    let mut job = queue.recv().ok()?;
    loop {
        match queue.recv_timeout(debounce) {
            Ok(newer) => job = newer,
            Err(RecvTimeoutError::Timeout) => return Some(job),
            Err(RecvTimeoutError::Disconnected) => return None,
        }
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
    let stamp = fs::metadata(&job.path)
        .ok()
        .and_then(|meta| Some((meta.len(), meta.modified().ok()?)));
    if let Some((len, modified)) = stamp
        && let Some(content) = cache.get(&job.path, len, modified)
    {
        return Some(content);
    }

    let stop = || job.cancel.is_cancelled() || shutdown.is_cancelled();
    let content = Arc::new(load(&job.path, highlighter, &stop)?);

    if let Some((len, modified)) = stamp {
        cache.insert(job.path.clone(), len, modified, Arc::clone(&content));
    }
    Some(content)
}

/// Reads and highlights the file at `path`; `None` once `stop` returns true.
#[must_use]
pub fn load(path: &Path, highlighter: &Highlighter, stop: &dyn Fn() -> bool) -> Option<Content> {
    let unreadable = |error: std::io::Error| Content::Unreadable(error.kind().to_string());

    let opened = File::open(path).and_then(|file| Ok((file.metadata()?.len(), file)));
    let (len, mut file) = match opened {
        Ok(opened) => opened,
        Err(error) => return Some(unreadable(error)),
    };

    match read_start(&mut file) {
        Err(error) => Some(unreadable(error)),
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

/// The most recent previews, newest first, keyed by path, length and modified time.
// ponytail: bounded by entry count, not bytes; bound by bytes if many 1 MiB previews ever
// show in memory.
#[derive(Debug, Default)]
struct Cache(VecDeque<(PathBuf, u64, SystemTime, Arc<Content>)>);

impl Cache {
    /// The entry for an unchanged file, moved to the front.
    fn get(&mut self, path: &Path, len: u64, modified: SystemTime) -> Option<Arc<Content>> {
        let at = self
            .0
            .iter()
            .position(|(p, l, m, _)| p == path && *l == len && *m == modified)?;
        let entry = self.0.remove(at)?;
        let content = Arc::clone(&entry.3);
        self.0.push_front(entry);
        Some(content)
    }

    fn insert(&mut self, path: PathBuf, len: u64, modified: SystemTime, content: Arc<Content>) {
        self.0.retain(|(p, ..)| *p != path);
        self.0.push_front((path, len, modified, content));
        self.0.truncate(CACHE_SIZE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: SystemTime = SystemTime::UNIX_EPOCH;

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
            cache.insert(path(n), 0, T0, content());
        }

        assert!(cache.get(&path(0), 0, T0).is_none());
        for n in 1..=CACHE_SIZE {
            assert!(cache.get(&path(n), 0, T0).is_some(), "f{n}");
        }
    }

    #[test]
    fn a_cache_hit_moves_to_the_front() {
        let mut cache = Cache::default();
        for n in 0..CACHE_SIZE {
            cache.insert(path(n), 0, T0, content());
        }

        assert!(cache.get(&path(0), 0, T0).is_some());
        cache.insert(path(CACHE_SIZE), 0, T0, content());

        assert!(cache.get(&path(0), 0, T0).is_some());
        assert!(cache.get(&path(1), 0, T0).is_none());
    }

    #[test]
    fn a_changed_length_or_time_misses() {
        let mut cache = Cache::default();
        cache.insert(path(0), 1, T0, content());

        assert!(cache.get(&path(0), 2, T0).is_none());
        assert!(
            cache
                .get(&path(0), 1, T0 + Duration::from_secs(1))
                .is_none()
        );
        assert!(cache.get(&path(0), 1, T0).is_some());
    }
}
