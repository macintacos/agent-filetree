//! Outside changes: watches the folders whose listings show, and the git dir's `HEAD` and
//! `index`, and batches what changed.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use notify::{EventKind, RecursiveMode, Watcher as _};

use crate::tree::Fs;

/// How long a batch collects events after its first.
pub const WINDOW: Duration = Duration::from_millis(200);
/// How often the polling fallback looks.
pub const POLL_INTERVAL: Duration = Duration::from_secs(1);
/// How often a watcher on `FSEvents` asks for a rescan, because `FSEvents` can lose an event
/// on a busy Mac without saying so.
// ponytail: each rescan lists every shown folder on the UI loop; list them on a worker thread
// if many open folders or a slow disk ever stall it.
pub const RESCAN_INTERVAL: Duration = Duration::from_secs(10);

type RawEvent = notify::Result<notify::Event>;

/// What changed in one window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changes {
    /// Each changed path outside the git dir.
    pub paths: BTreeSet<PathBuf>,
    /// The git dir's `HEAD` or `index` changed, or events are known to be lost. A periodic
    /// rescan alone leaves it unset.
    pub git: bool,
    /// Any watched folder may have changed: events were lost, or a periodic rescan came due.
    pub rescan: bool,
}

impl Changes {
    /// The folder holding each changed path.
    #[must_use]
    pub fn folders(&self) -> BTreeSet<PathBuf> {
        let folders = self.paths.iter().filter_map(|path| path.parent());
        folders.map(Path::to_path_buf).collect()
    }

    fn is_empty(&self) -> bool {
        self.paths.is_empty() && !self.git && !self.rescan
    }
}

/// Which notify backend a watcher starts on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    /// `FSEvents` on macOS, inotify on Linux; polls when it cannot start.
    Native,
    /// Polls each watched folder every [`POLL_INTERVAL`].
    Polling,
}

/// inotify has run out of watches.
#[derive(Debug)]
struct Exhausted;

#[derive(Debug)]
enum Source {
    Native(notify::RecommendedWatcher),
    Polling(notify::PollWatcher),
}

impl Source {
    fn start(backend: Backend, raw: Sender<RawEvent>) -> Source {
        let config = notify::Config::default().with_event_kinds(notify::EventKindMask::CORE);
        if backend == Backend::Native {
            match notify::RecommendedWatcher::new(raw.clone(), config) {
                Ok(watcher) => return Source::Native(watcher),
                Err(error) => {
                    tracing::warn!(%error, "file watcher failed to start; polling instead");
                }
            }
        }

        Source::polling(raw)
    }

    fn polling(raw: Sender<RawEvent>) -> Source {
        let config = notify::Config::default()
            .with_event_kinds(notify::EventKindMask::CORE)
            .with_poll_interval(POLL_INTERVAL);

        Source::Polling(
            notify::PollWatcher::new(raw, config)
                .expect("a poll watcher fails only when its thread cannot spawn"),
        )
    }

    fn watcher(&mut self) -> &mut dyn notify::Watcher {
        match self {
            Source::Native(watcher) => watcher,
            Source::Polling(watcher) => watcher,
        }
    }

    fn recursive(&self) -> bool {
        matches!(self, Source::Native(_))
            && notify::RecommendedWatcher::kind() == notify::WatcherKind::Fsevent
    }
}

#[derive(Debug)]
struct Running {
    source: Source,
    raw: Sender<RawEvent>,
}

/// Watches the shown folders and the git dir, batching their events on a thread of its own.
#[derive(Debug)]
pub struct Watcher {
    running: Option<Running>,
    batcher: Option<JoinHandle<()>>,
    git_dir: Option<PathBuf>,
    root: Option<PathBuf>,
    folders: BTreeSet<PathBuf>,
}

impl Watcher {
    /// Starts `backend`, watching `git_dir` if given, and a thread that batches its events
    /// into [`Changes`] on the returned receiver. Dropping the `Watcher` stops and joins it.
    #[must_use]
    pub fn spawn(
        backend: Backend,
        git_dir: Option<PathBuf>,
        clock: impl Fn() -> Instant + Send + 'static,
    ) -> (Watcher, Receiver<Changes>) {
        let (raw, raw_events) = mpsc::channel::<RawEvent>();
        let (changes_tx, changes) = mpsc::channel();
        let source = Source::start(backend, raw.clone());
        let mut batcher = Batcher {
            raw: raw_events,
            git_dir: git_dir.clone(),
            rescan_at: source.recursive().then(|| clock() + RESCAN_INTERVAL),
            clock,
        };
        let batcher = std::thread::spawn(move || {
            while let Some(batch) = batcher.next_changes() {
                if changes_tx.send(batch).is_err() {
                    break;
                }
            }
        });

        let mut watcher = Watcher {
            running: Some(Running { source, raw }),
            batcher: Some(batcher),
            git_dir,
            root: None,
            folders: BTreeSet::new(),
        };
        if let Some(git_dir) = watcher.git_dir.clone()
            && watcher
                .watch(&git_dir, RecursiveMode::NonRecursive)
                .is_err()
        {
            watcher.fall_back_to_polling();
        }

        (watcher, changes)
    }

    /// Watches the folders whose listings show: `root` once, recursively, on `FSEvents`;
    /// `root` and each of `folders` on its own elsewhere, releasing those no longer given.
    /// Folders at or under the git dir are never watched. Does nothing when `root` and
    /// `folders` are unchanged, so it is cheap to call before every draw.
    pub fn set_folders(&mut self, root: &Path, mut folders: BTreeSet<PathBuf>) {
        folders.insert(root.to_path_buf());
        folders.retain(|folder| {
            !self
                .git_dir
                .as_ref()
                .is_some_and(|git| folder.starts_with(git))
        });
        if self.root.as_deref() == Some(root) && self.folders == folders {
            return;
        }

        // Stored first, so a fallback to polling mid-way registers exactly the new set.
        let old_root = self.root.replace(root.to_path_buf());
        let old_folders = std::mem::replace(&mut self.folders, folders);
        let Some(running) = self.running.as_mut() else {
            return;
        };

        if running.source.recursive() {
            if old_root.as_deref() == Some(root) {
                return;
            }
            if let Some(old) = old_root {
                // Fails only for a path whose watch failed, which has nothing to release.
                let _ = running.source.watcher().unwatch(&old);
            }
            if let Err(error) = running
                .source
                .watcher()
                .watch(root, RecursiveMode::Recursive)
            {
                tracing::warn!(%error, root = %root.display(), "cannot watch the root");
            }
            return;
        }

        for gone in old_folders.difference(&self.folders) {
            // Fails only for a path whose watch failed, which has nothing to release.
            let _ = running.source.watcher().unwatch(gone);
        }
        let added: Vec<PathBuf> = self.folders.difference(&old_folders).cloned().collect();
        for folder in &added {
            if self.watch(folder, RecursiveMode::NonRecursive).is_err() {
                self.fall_back_to_polling();
                return;
            }
        }
    }

    /// Watches again each stored folder whose parent `changed` names, on inotify only:
    /// inotify drops a folder's watch when it is deleted, so one made again goes unwatched.
    pub fn rewatch(&mut self, changed: &BTreeSet<PathBuf>) {
        let inotify = self.running.as_ref().is_some_and(|running| {
            matches!(running.source, Source::Native(_)) && !running.source.recursive()
        });
        if !inotify {
            return;
        }

        let children_of_changed: Vec<PathBuf> = self
            .folders
            .iter()
            .filter(|folder| {
                folder
                    .parent()
                    .is_some_and(|parent| changed.contains(parent))
            })
            .cloned()
            .collect();
        for folder in &children_of_changed {
            if self.watch(folder, RecursiveMode::NonRecursive).is_err() {
                self.fall_back_to_polling();
                return;
            }
        }
    }

    /// Registers `path`; `Err(Exhausted)` when inotify has run out of watches. Any other
    /// failure is logged and leaves that one path unwatched.
    fn watch(&mut self, path: &Path, mode: RecursiveMode) -> Result<(), Exhausted> {
        let Some(running) = self.running.as_mut() else {
            return Ok(());
        };
        match running.source.watcher().watch(path, mode) {
            Ok(()) => Ok(()),
            Err(error) if matches!(error.kind, notify::ErrorKind::MaxFilesWatch) => Err(Exhausted),
            Err(error) => {
                tracing::debug!(%error, path = %path.display(), "cannot watch");
                Ok(())
            }
        }
    }

    /// Swaps the source for polling, registering the git dir and every stored folder.
    fn fall_back_to_polling(&mut self) {
        tracing::warn!("file watch limit reached; polling instead");

        let Some(running) = self.running.as_mut() else {
            return;
        };
        running.source = Source::polling(running.raw.clone());

        let paths = self.git_dir.iter().chain(&self.folders);
        for path in paths {
            if let Err(error) = running
                .source
                .watcher()
                .watch(path, RecursiveMode::NonRecursive)
            {
                tracing::debug!(%error, path = %path.display(), "cannot watch");
            }
        }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.running.take();
        if let Some(batcher) = self.batcher.take() {
            // A batcher panic was already reported by the panic hook.
            let _ = batcher.join();
        }
    }
}

/// Adds what `event` changed: each path outside `git_dir`; `git` for
/// `HEAD` or `index` directly in `git_dir`; `rescan` and `git` for a rescan. Access events
/// and other paths under `git_dir` change nothing; an error is logged.
fn note(changes: &mut Changes, event: RawEvent, git_dir: Option<&Path>) {
    let event = match event {
        Ok(event) => event,
        Err(error) => {
            tracing::debug!(%error, "file watcher error");
            return;
        }
    };

    if event.need_rescan() {
        changes.rescan = true;
        changes.git = true;
    }

    if matches!(event.kind, EventKind::Access(_)) {
        return;
    }

    for path in event.paths {
        match git_dir {
            Some(git_dir) if path.starts_with(git_dir) => {
                let head_or_index = path.parent() == Some(git_dir)
                    && path
                        .file_name()
                        .is_some_and(|name| name == "HEAD" || name == "index");
                changes.git |= head_or_index;
            }
            _ => {
                changes.paths.insert(path);
            }
        }
    }
}

/// Batches a source's raw events into [`Changes`].
struct Batcher<C> {
    raw: Receiver<RawEvent>,
    git_dir: Option<PathBuf>,
    clock: C,
    /// When the next periodic rescan is due; `None` for a source that needs none.
    rescan_at: Option<Instant>,
}

impl<C: Fn() -> Instant> Batcher<C> {
    /// The changes from the first event that changes anything, or from a periodic rescan coming
    /// due, until `WINDOW` has passed by `clock`, or until `raw` closes; `None` once `raw`
    /// closes with nothing pending. A rescan due by the end of the window joins the batch.
    fn next_changes(&mut self) -> Option<Changes> {
        let mut changes = Changes::default();
        while changes.is_empty() && !self.rescan_due() {
            match self.next_event() {
                Ok(event) => note(&mut changes, event, self.git_dir.as_deref()),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return None,
            }
        }

        let deadline = (self.clock)() + WINDOW;
        while let Some(left) = deadline.checked_duration_since((self.clock)()) {
            match self.raw.recv_timeout(left) {
                Ok(event) => note(&mut changes, event, self.git_dir.as_deref()),
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => break,
            }
        }

        if self.rescan_due() {
            changes.rescan = true;
            self.rescan_at = Some((self.clock)() + RESCAN_INTERVAL);
        }

        Some(changes)
    }

    /// The next raw event, waiting no longer than until the next periodic rescan.
    fn next_event(&self) -> Result<RawEvent, RecvTimeoutError> {
        match self.rescan_at {
            Some(at) => self
                .raw
                .recv_timeout(at.saturating_duration_since((self.clock)())),
            None => Ok(self.raw.recv()?),
        }
    }

    fn rescan_due(&self) -> bool {
        self.rescan_at.is_some_and(|at| (self.clock)() >= at)
    }
}

/// The git dir of the repo holding `root`: the nearest `.git` folder at or above it, or the
/// folder a `.git` file's `gitdir:` line names, canonicalized.
// ponytail: the watcher's is found once at startup; re-find it on re-root if a re-root above the
// repo or into another worktree matters.
#[must_use]
pub fn git_dir(root: &Path, fs: &impl Fs) -> Option<PathBuf> {
    let (folder, dot_git) = root.ancestors().find_map(|folder| {
        let dot_git = fs.canonicalize(&folder.join(".git")).ok()?;
        Some((folder, dot_git))
    })?;

    let text = match fs.read_to_string(&dot_git) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::IsADirectory => return Some(dot_git),
        Err(_) => return None,
    };
    let target = text
        .lines()
        .find_map(|line| line.strip_prefix("gitdir:"))?
        .trim();

    fs.canonicalize(&folder.join(target)).ok()
}

/// The git folder that every worktree of a repository shares: the one `git_dir`'s `commondir`
/// file names, or `git_dir` itself, since the main worktree's has no such file. `None` when the
/// folder it names does not resolve.
#[must_use]
pub fn common_dir(git_dir: &Path, fs: &impl Fs) -> Option<PathBuf> {
    let Ok(common) = fs.read_to_string(&git_dir.join("commondir")) else {
        return Some(git_dir.to_path_buf());
    };

    fs.canonicalize(&git_dir.join(common.trim())).ok()
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use notify::event::{AccessKind, CreateKind, Flag};

    use super::*;

    fn created(path: &str) -> notify::Event {
        notify::Event::new(EventKind::Create(CreateKind::File)).add_path(path.into())
    }

    fn queued(count: usize) -> Receiver<RawEvent> {
        let (raw, events) = mpsc::channel();
        for i in 0..count {
            raw.send(Ok(created(&format!("/r/src/{i}.txt")))).unwrap();
        }
        events
    }

    fn folders(paths: &[&str]) -> BTreeSet<PathBuf> {
        paths.iter().map(PathBuf::from).collect()
    }

    fn noted(event: RawEvent) -> Changes {
        let mut changes = Changes::default();
        note(&mut changes, event, Some(Path::new("/r/.git")));
        changes
    }

    fn batcher<C: Fn() -> Instant>(
        raw: Receiver<RawEvent>,
        clock: C,
        rescan_at: Option<Instant>,
    ) -> Batcher<C> {
        Batcher {
            raw,
            git_dir: Some("/r/.git".into()),
            clock,
            rescan_at,
        }
    }

    /// A clock that moves `now` on by `step` each time it is read.
    fn ticking(now: &Cell<Instant>, step: Duration) -> impl Fn() -> Instant {
        move || {
            now.set(now.get() + step);
            now.get()
        }
    }

    fn periodic_rescan() -> Changes {
        Changes {
            rescan: true,
            ..Changes::default()
        }
    }

    #[test]
    fn a_burst_in_one_folder_is_one_batch() {
        let now = Instant::now();
        let mut batcher = batcher(queued(1_000), || now, None);

        let batch = batcher.next_changes().unwrap();

        assert_eq!(batch.folders(), folders(&["/r/src"]));
        assert_eq!(batcher.next_changes(), None);
    }

    #[test]
    fn a_rescan_comes_due_while_no_event_arrives() {
        let (raw, events) = mpsc::channel();
        let now = Cell::new(Instant::now());
        // Due just after the clock's second reading, so the batcher waits 1 ms for it.
        let due = now.get() + WINDOW * 2 + Duration::from_millis(1);
        // Closes the channel in the end, so a batcher that never rescans fails rather than hangs.
        // Never joined, so a pass does not wait for it.
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(30));
            drop(raw);
        });

        let batch = batcher(events, ticking(&now, WINDOW), Some(due)).next_changes();

        assert_eq!(batch, Some(periodic_rescan()));
    }

    #[test]
    fn a_rescan_comes_due_every_interval_under_a_steady_stream() {
        let start = Instant::now();
        let now = Cell::new(start);
        let mut batcher = batcher(
            queued(2_000),
            ticking(&now, Duration::from_millis(20)),
            Some(start + RESCAN_INTERVAL),
        );

        let mut last_rescan = start;
        let mut rescans = 0;
        while let Some(batch) = batcher.next_changes() {
            assert_eq!(batch.folders(), folders(&["/r/src"]));
            assert!(!batch.git);
            if batch.rescan {
                let since = now.get() - last_rescan;
                assert!(since >= RESCAN_INTERVAL, "{since:?}");
                assert!(since < RESCAN_INTERVAL + WINDOW * 3, "{since:?}");
                last_rescan = now.get();
                rescans += 1;
            }
        }

        assert!(rescans >= 3, "{rescans}");
    }

    #[test]
    fn a_rescan_comes_due_while_only_ignored_events_arrive() {
        let (raw, events) = mpsc::channel();
        for _ in 0..1_000 {
            raw.send(Ok(created("/r/.git/objects/ab/cd"))).unwrap();
        }
        drop(raw);
        let start = Instant::now();
        let now = Cell::new(start);
        let clock = ticking(&now, Duration::from_millis(100));

        let batch = batcher(events, clock, Some(start + RESCAN_INTERVAL)).next_changes();

        assert_eq!(batch, Some(periodic_rescan()));
    }

    #[test]
    fn a_source_that_loses_nothing_gets_no_periodic_rescan() {
        let now = Cell::new(Instant::now());
        let mut batcher = batcher(queued(10), ticking(&now, RESCAN_INTERVAL), None);

        while let Some(batch) = batcher.next_changes() {
            assert!(!batch.rescan);
        }
    }

    #[test]
    fn a_steady_stream_is_cut_every_window() {
        let now = Cell::new(Instant::now());
        let clock = ticking(&now, Duration::from_millis(1));
        let mut batcher = batcher(queued(1_000), clock, None);

        let mut batch_count = 0;
        while let Some(batch) = batcher.next_changes() {
            assert_eq!(batch.folders(), folders(&["/r/src"]));
            batch_count += 1;
        }

        // The clock ticks once per event, so each full batch holds its first event and the 200
        // of its window: 1,000 events make four full batches and a part.
        assert_eq!(batch_count, 5);
    }

    #[test]
    fn head_and_index_ask_for_git_and_other_git_files_change_nothing() {
        for path in ["/r/.git/HEAD", "/r/.git/index"] {
            assert_eq!(
                noted(Ok(created(path))),
                Changes {
                    git: true,
                    ..Changes::default()
                },
                "{path}"
            );
        }
        for path in ["/r/.git/objects/ab/cd", "/r/.git/index.lock"] {
            assert_eq!(noted(Ok(created(path))), Changes::default(), "{path}");
        }
    }

    #[test]
    fn access_events_change_nothing() {
        let event = notify::Event::new(EventKind::Access(AccessKind::Any)).add_path("/r/a".into());

        assert_eq!(noted(Ok(event)), Changes::default());
    }

    #[test]
    fn a_rescan_marks_everything_changed() {
        let event = notify::Event::new(EventKind::Other).set_flag(Flag::Rescan);

        assert_eq!(
            noted(Ok(event)),
            Changes {
                git: true,
                rescan: true,
                ..Changes::default()
            }
        );
    }

    #[test]
    fn the_batcher_ends_when_its_events_close() {
        let now = Instant::now();

        for rescan_at in [None, Some(now + RESCAN_INTERVAL)] {
            let mut batcher = batcher(queued(0), || now, rescan_at);

            assert_eq!(batcher.next_changes(), None);
        }
    }
}
