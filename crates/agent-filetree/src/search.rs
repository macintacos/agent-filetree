//! Name search: a smart-case matcher, and a background thread that walks a folder for the
//! files and folders whose names match.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use regex::{Regex, RegexBuilder};

use crate::tree::{self, CancelToken};

/// How a query's text is read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Syntax {
    #[default]
    Literal,
    Regex,
}

/// Tests names against a query.
#[derive(Clone, Debug)]
pub struct Matcher(Regex);

impl Matcher {
    /// Compiles `query`, escaped unless `syntax` is [`Syntax::Regex`]. Smart-case:
    /// ignores case unless `query` holds an uppercase letter, not counting a letter
    /// right after a backslash in a regex.
    ///
    /// # Errors
    ///
    /// When `syntax` is [`Syntax::Regex`] and `query` does not compile.
    pub fn new(query: &str, syntax: Syntax) -> Result<Matcher, regex::Error> {
        let pattern = match syntax {
            Syntax::Literal => regex::escape(query),
            Syntax::Regex => query.to_owned(),
        };

        RegexBuilder::new(&pattern)
            .case_insensitive(ignores_case(query, syntax))
            .build()
            .map(Matcher)
    }

    #[must_use]
    pub fn is_match(&self, name: &str) -> bool {
        self.0.is_match(name)
    }

    /// The byte ranges of `name` that match, leaving out empty matches.
    pub fn ranges<'a>(&'a self, name: &'a str) -> impl Iterator<Item = Range<usize>> + 'a {
        self.0
            .find_iter(name)
            .map(|m| m.range())
            .filter(|range| !range.is_empty())
    }
}

/// Smart-case: true unless `query` holds an uppercase letter, not counting a letter right
/// after a backslash in a regex.
#[must_use]
pub fn ignores_case(query: &str, syntax: Syntax) -> bool {
    let cased = match syntax {
        Syntax::Literal => query.to_owned(),
        Syntax::Regex => without_escaped_chars(query),
    };

    !cased.chars().any(char::is_uppercase)
}

/// `query` without each backslash and the character after it.
fn without_escaped_chars(query: &str) -> String {
    let mut chars = query.chars();
    let mut kept = String::with_capacity(query.len());
    while let Some(c) = chars.next() {
        if c == '\\' {
            chars.next();
        } else {
            kept.push(c);
        }
    }

    kept
}

/// A request to find the names under `root` that `matcher` matches.
#[derive(Clone, Debug)]
pub struct SearchJob {
    /// Tags every [`Found`] this job sends.
    pub generation: u64,
    pub root: PathBuf,
    pub matcher: Matcher,
    pub cancel: CancelToken,
}

/// A batch of matching paths from one job; the job's last batch has `done` set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub generation: u64,
    pub paths: Vec<PathBuf>,
    pub done: bool,
}

/// When a walk sends the matches it has gathered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SearchLimits {
    /// Send once this many paths are pending.
    pub batch: usize,
    /// Send pending paths once this long has passed since the last batch.
    pub flush: Duration,
}

impl SearchLimits {
    /// 512 paths, or 50 ms since the last batch, whichever comes first.
    pub const DEFAULT: SearchLimits = SearchLimits {
        batch: 512,
        flush: Duration::from_millis(50),
    };
}

/// One background thread that walks a folder per [`SearchJob`]. Dropping it stops and
/// joins the thread.
#[derive(Debug)]
pub struct Searcher {
    jobs: Option<Sender<SearchJob>>,
    shutdown: CancelToken,
    worker: Option<JoinHandle<()>>,
}

impl Searcher {
    /// Starts the thread; its batches arrive on the returned receiver.
    #[must_use]
    pub fn spawn(
        limits: SearchLimits,
        clock: impl Fn() -> Instant + Send + 'static,
    ) -> (Searcher, Receiver<Found>) {
        let (jobs, queue) = mpsc::channel::<SearchJob>();
        let (results, found) = mpsc::channel();
        let shutdown = CancelToken::new();

        let worker = {
            let shutdown = shutdown.clone();
            thread::spawn(move || {
                for job in queue {
                    if job.cancel.is_cancelled() || shutdown.is_cancelled() {
                        continue;
                    }
                    walk(
                        &job,
                        limits,
                        &|| shutdown.is_cancelled() || job.cancel.is_cancelled(),
                        &clock,
                        &mut |batch| results.send(batch).is_ok(),
                    );
                }
            })
        };

        let searcher = Searcher {
            jobs: Some(jobs),
            shutdown,
            worker: Some(worker),
        };

        (searcher, found)
    }

    /// Queues a walk; its batches arrive on the receiver from [`Searcher::spawn`], unless
    /// the job is cancelled first.
    pub fn submit(&self, job: SearchJob) {
        if let Some(jobs) = &self.jobs {
            // Fails only after the worker panicked, when nothing would walk it.
            let _ = jobs.send(job);
        }
    }
}

impl Drop for Searcher {
    fn drop(&mut self) {
        self.shutdown.cancel();
        self.jobs.take();
        if let Some(worker) = self.worker.take() {
            // A worker panic was already reported by the panic hook.
            let _ = worker.join();
        }
    }
}

/// Sends matches under `job.root` (never the root itself) in batches, then one `done`
/// batch; returns without `done` once `stop()` is true or `send` returns false.
fn walk(
    job: &SearchJob,
    limits: SearchLimits,
    stop: &dyn Fn() -> bool,
    clock: &dyn Fn() -> Instant,
    send: &mut dyn FnMut(Found) -> bool,
) {
    let batch = |paths, done| Found {
        generation: job.generation,
        paths,
        done,
    };
    let mut pending = Vec::new();
    let mut last_flush = clock();

    for entry in tree::walker(&job.root) {
        if stop() {
            return;
        }
        if let Ok(entry) = entry
            && entry.depth() > 0
            && job.matcher.is_match(&entry.file_name().to_string_lossy())
        {
            pending.push(entry.into_path());
        }
        if pending.is_empty() {
            continue;
        }

        let now = clock();
        if pending.len() >= limits.batch || now - last_flush >= limits.flush {
            if !send(batch(std::mem::take(&mut pending), false)) {
                return;
            }
            last_flush = now;
        }
    }

    if !stop() {
        send(batch(pending, true));
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::fs;

    use super::*;

    fn matcher(query: &str, syntax: Syntax) -> Matcher {
        Matcher::new(query, syntax).unwrap()
    }

    #[test]
    fn a_lowercase_query_ignores_case() {
        assert!(matcher("readme", Syntax::Literal).is_match("README.md"));
    }

    #[test]
    fn an_uppercase_query_matches_case() {
        let m = matcher("ReadMe", Syntax::Literal);
        assert!(m.is_match("ReadMe.md"));
        assert!(!m.is_match("README.md"));
    }

    #[test]
    fn an_escaped_letter_in_a_regex_does_not_make_it_match_case() {
        assert!(matcher("\\Sfoo", Syntax::Regex).is_match("aFOO"));
    }

    #[test]
    fn literal_text_escapes_regex_syntax() {
        let m = matcher("a.b", Syntax::Literal);
        assert!(m.is_match("a.b"));
        assert!(!m.is_match("axb"));
    }

    #[test]
    fn a_regex_query_matches_as_a_regex() {
        let m = matcher("^ma.n\\.rs$", Syntax::Regex);
        assert!(m.is_match("main.rs"));
        assert!(!m.is_match("domain.rs"));
    }

    #[test]
    fn an_invalid_regex_is_an_error() {
        assert!(Matcher::new("(", Syntax::Regex).is_err());
    }

    #[test]
    fn ranges_leave_out_empty_matches() {
        let m = matcher("x*", Syntax::Regex);
        let ranges: Vec<Range<usize>> = m.ranges("axxb").collect();
        assert_eq!(ranges, [Range { start: 1, end: 3 }]);
    }

    fn job(root: PathBuf, query: &str) -> SearchJob {
        SearchJob {
            generation: 7,
            root,
            matcher: matcher(query, Syntax::Literal),
            cancel: CancelToken::new(),
        }
    }

    #[test]
    fn walk_flushes_a_batch_once_the_clock_passes_flush() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.txt", "b.txt", "c.txt"] {
            fs::write(dir.path().join(name), "").unwrap();
        }
        let start = Instant::now();
        let ticks = Cell::new(0);
        let clock = || {
            ticks.set(ticks.get() + 1);
            start + Duration::from_millis(20) * ticks.get()
        };
        let limits = SearchLimits {
            batch: 100,
            flush: Duration::from_millis(10),
        };
        let mut sent = Vec::new();

        walk(
            &job(dir.path().to_path_buf(), "txt"),
            limits,
            &|| false,
            &clock,
            &mut |found| {
                sent.push(found);
                true
            },
        );

        let (last, batches) = sent.split_last().unwrap();
        assert!(last.done);
        assert!(batches.len() > 1, "{sent:?}");
        assert_eq!(sent.iter().map(|f| f.paths.len()).sum::<usize>(), 3);
    }

    #[test]
    fn walk_flushes_a_pending_match_while_later_entries_do_not_match() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("needle")).unwrap();
        for i in 0..50 {
            fs::write(dir.path().join(format!("needle/hay{i}")), "").unwrap();
        }
        let start = Instant::now();
        let reads = Cell::new(0);
        let clock = || {
            reads.set(reads.get() + 1);
            if reads.get() <= 2 {
                start
            } else {
                start + Duration::from_secs(3600)
            }
        };
        let mut sent = Vec::new();

        walk(
            &job(dir.path().to_path_buf(), "needle"),
            SearchLimits::DEFAULT,
            &|| false,
            &clock,
            &mut |found| {
                sent.push(found);
                true
            },
        );

        let early = sent.iter().find(|found| !found.done);
        assert_eq!(
            early.map(|found| found.paths.clone()),
            Some(vec![dir.path().join("needle")]),
            "{sent:?}"
        );
    }

    #[test]
    fn walk_stops_without_done_when_told() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "").unwrap();
        let mut sends = 0;

        walk(
            &job(dir.path().to_path_buf(), "txt"),
            SearchLimits::DEFAULT,
            &|| true,
            &Instant::now,
            &mut |_| {
                sends += 1;
                true
            },
        );

        assert_eq!(sends, 0);
    }
}
