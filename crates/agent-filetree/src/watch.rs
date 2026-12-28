//! Outside changes: watches the folders whose listings show, and the git files a read of git
//! depends on, and batches what changed.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use notify::{EventKind, RecursiveMode, Watcher as _};

use crate::tree::{Fs, RealFs};

use self::work_tree::{RETRY_INTERVAL, WorkTree};

mod work_tree;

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
    /// Each changed path outside the git dirs.
    pub paths: BTreeSet<PathBuf>,
    /// A git file that a read of git depends on changed, or events are known to be lost. A
    /// periodic rescan alone leaves it unset.
    pub git: bool,
    /// Any watched folder may have changed: events were lost, or a periodic rescan came due.
    pub rescan: bool,
    /// Set on a periodic rescan when no event of any kind has come since the one before it.
    pub quiet: bool,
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

/// The folders git keeps the state of the root's work tree in.
#[derive(Debug, Clone, PartialEq, Eq)]
struct GitDirs {
    /// The work tree's own.
    own: PathBuf,
    /// The one that every worktree of the repo shares; `own` in the main checkout.
    shared: PathBuf,
}

impl GitDirs {
    fn of(root: &Path, fs: &impl Fs) -> Option<Self> {
        let own = git_dir(root, fs)?;
        let shared = common_dir(&own, fs).unwrap_or_else(|| own.clone());

        Some(Self { own, shared })
    }

    fn holds(&self, path: &Path) -> bool {
        path.starts_with(&self.own) || path.starts_with(&self.shared)
    }

    /// Whether a read of git may find something else once the file at `path` changed: where the
    /// work tree's HEAD or a remote's branch is, what is staged, or what the config or the
    /// excludes say.
    fn is_read(&self, path: &Path) -> bool {
        let names = |dir: &Path, files: &[&str]| files.iter().any(|file| path == dir.join(file));
        let is_remote_branch = path.starts_with(self.shared.join("refs/remotes"))
            && path.extension().is_none_or(|extension| extension != "lock");

        is_remote_branch
            // `logs/HEAD` takes a line each time HEAD moves, a soft reset's included.
            || names(&self.own, &["HEAD", "index", "logs/HEAD", "reftable/tables.list"])
            || names(
                &self.shared,
                &["packed-refs", "config", "info/exclude", "reftable/tables.list"],
            )
    }

    /// The folders of the files `is_read` names. The main checkout's own come twice, which a
    /// watcher takes as one watch.
    fn watched(&self) -> [(PathBuf, RecursiveMode); 7] {
        [
            (self.own.clone(), RecursiveMode::NonRecursive),
            (self.own.join("logs"), RecursiveMode::NonRecursive),
            (self.own.join("reftable"), RecursiveMode::NonRecursive),
            (self.shared.clone(), RecursiveMode::NonRecursive),
            (self.shared.join("info"), RecursiveMode::NonRecursive),
            (self.shared.join("reftable"), RecursiveMode::NonRecursive),
            (self.shared.join("refs/remotes"), RecursiveMode::Recursive),
        ]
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

/// inotify has run out of watches, or of instances to hold them.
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

    fn is_inotify(&self) -> bool {
        matches!(self, Source::Native(_))
            && notify::RecommendedWatcher::kind() == notify::WatcherKind::Inotify
    }
}

#[derive(Debug)]
struct Running {
    source: Source,
    raw: Sender<RawEvent>,
}

/// Watches the shown folders and the git dirs, batching their events on a thread of its own.
#[derive(Debug)]
pub struct Watcher {
    running: Option<Running>,
    batcher: Option<JoinHandle<()>>,
    /// The root's, shared with the batcher.
    git_dirs: Arc<Mutex<Option<GitDirs>>>,
    /// The root is the top of its work tree, or in none.
    is_root_whole: bool,
    root: Option<PathBuf>,
    folders: BTreeSet<PathBuf>,
    /// What covers the folders that do not show, on inotify in a repo while watches last.
    work_tree: Option<WorkTree>,
}

impl Watcher {
    /// Starts `backend` and a thread that batches its events into [`Changes`] on the returned
    /// receiver. Dropping the `Watcher` stops and joins it.
    #[must_use]
    pub fn spawn(
        backend: Backend,
        clock: impl Fn() -> Instant + Send + 'static,
    ) -> (Watcher, Receiver<Changes>) {
        let (raw, raw_events) = mpsc::channel::<RawEvent>();
        let (changes_tx, changes) = mpsc::channel();
        let source = Source::start(backend, raw.clone());
        let git_dirs = Arc::new(Mutex::new(None));
        let mut batcher = Batcher {
            raw: raw_events,
            git_dirs: Arc::clone(&git_dirs),
            rescan_at: source.recursive().then(|| clock() + RESCAN_INTERVAL),
            heard: false,
            clock,
        };
        let batcher = std::thread::spawn(move || {
            while let Some(batch) = batcher.next_changes() {
                if changes_tx.send(batch).is_err() {
                    break;
                }
            }
        });

        let watcher = Watcher {
            running: Some(Running { source, raw }),
            batcher: Some(batcher),
            git_dirs,
            is_root_whole: false,
            root: None,
            folders: BTreeSet::new(),
            work_tree: None,
        };

        (watcher, changes)
    }

    /// Watches the folders whose listings show: `root` once, recursively, on `FSEvents`;
    /// `root` and each of `folders` on its own elsewhere, releasing those no longer given. On
    /// inotify, a thread then watches the other folders of a new `root` that git does not ignore.
    /// Watches the git dirs of a new `root` too, and none of `folders` at or under them. Does
    /// nothing when `root` and `folders` are unchanged, so it is cheap to call before every draw.
    pub fn set_folders(&mut self, root: &Path, mut folders: BTreeSet<PathBuf>) {
        if self.root.as_deref() != Some(root) {
            self.work_tree = None;
            self.watch_git_dirs(root);
        }
        folders.insert(root.to_path_buf());
        folders.retain(|folder| {
            let git_dirs = lock(&self.git_dirs);
            !git_dirs.as_ref().is_some_and(|dirs| dirs.holds(folder))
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

        if old_root.as_deref() != Some(root) {
            self.watch_work_tree(root, Duration::ZERO);
        }
    }

    /// Watches the folders of `root` that do not show from `delay` on, on inotify in a repo.
    /// Outside one, nothing reads them, and a root such as the home folder holds too many.
    fn watch_work_tree(&mut self, root: &Path, delay: Duration) {
        let is_in_repo = lock(&self.git_dirs).is_some();
        self.work_tree = self
            .running
            .as_ref()
            .filter(|running| is_in_repo && running.source.is_inotify())
            .map(|running| WorkTree::watch(root.to_path_buf(), running.raw.clone(), delay));
    }

    /// Moves the watch from the git dirs of the last root to those of `root`.
    fn watch_git_dirs(&mut self, root: &Path) {
        let git_dirs = GitDirs::of(root, &RealFs);
        self.is_root_whole = git_dirs.is_none() || RealFs.canonicalize(&root.join(".git")).is_ok();
        let old = std::mem::replace(&mut *lock(&self.git_dirs), git_dirs.clone());
        if old == git_dirs {
            return;
        }

        if let Some(running) = self.running.as_mut() {
            for (folder, _) in old.iter().flat_map(GitDirs::watched) {
                // Fails only for a path whose watch failed, which has nothing to release.
                let _ = running.source.watcher().unwatch(&folder);
            }
        }
        for (folder, mode) in git_dirs.iter().flat_map(GitDirs::watched) {
            // Each watch added on `FSEvents` starts its stream again.
            if self.is_recursive() && folder.starts_with(root) {
                continue;
            }
            if self.watch(&folder, mode).is_err() {
                self.fall_back_to_polling();
                return;
            }
        }
    }

    /// Whether every file of the root's work tree is watched, not only the folders that show, and
    /// not only those below a root inside it.
    #[must_use]
    pub fn sees_work_tree(&self) -> bool {
        let work_tree = self.work_tree.as_ref();
        self.is_root_whole && (self.is_recursive() || work_tree.is_some_and(WorkTree::is_complete))
    }

    /// Whether one watch on the root covers every folder below it.
    fn is_recursive(&self) -> bool {
        let running = self.running.as_ref();
        running.is_some_and(|running| running.source.recursive())
    }

    /// Watches again each stored folder whose parent holds one of `changes`, on inotify only:
    /// inotify drops a folder's watch when it is deleted, so one made again goes unwatched.
    pub fn rewatch(&mut self, changes: &Changes) {
        let running = self.running.as_ref();
        if !running.is_some_and(|running| running.source.is_inotify()) {
            return;
        }

        let parents = changes.folders();
        let children_of_changed: Vec<PathBuf> = self
            .folders
            .iter()
            .filter(|folder| {
                folder
                    .parent()
                    .is_some_and(|parent| parents.contains(parent))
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

    /// [`watch_one`] on the source. When watches run out, tries once more with those of the folders
    /// that do not show given back, which are then left unwatched for [`RETRY_INTERVAL`].
    fn watch(&mut self, path: &Path, mode: RecursiveMode) -> Result<(), Exhausted> {
        let watched = self.watch_on_source(path, mode);
        if watched.is_ok() || self.work_tree.is_none() {
            return watched;
        }

        if let Some(root) = self.root.clone() {
            self.watch_work_tree(&root, RETRY_INTERVAL);
        }
        self.watch_on_source(path, mode)
    }

    /// [`watch_one`] on the source; nothing once it has stopped.
    fn watch_on_source(&mut self, path: &Path, mode: RecursiveMode) -> Result<(), Exhausted> {
        let Some(running) = self.running.as_mut() else {
            return Ok(());
        };

        watch_one(running.source.watcher(), path, mode)
    }

    /// Swaps the source for polling, registering the git dirs and every stored folder.
    fn fall_back_to_polling(&mut self) {
        tracing::warn!("file watch limit reached; polling instead");

        self.work_tree = None;
        let Some(running) = self.running.as_mut() else {
            return;
        };
        running.source = Source::polling(running.raw.clone());

        let folders = self.folders.iter().cloned();
        let git_dirs = lock(&self.git_dirs).clone();
        let paths = git_dirs
            .iter()
            .flat_map(GitDirs::watched)
            .chain(folders.map(|folder| (folder, RecursiveMode::NonRecursive)));
        for (path, mode) in paths {
            if let Err(error) = running.source.watcher().watch(&path, mode) {
                tracing::debug!(%error, path = %path.display(), "cannot watch");
            }
        }
    }
}

/// Registers `path` on `watcher`; `Err(Exhausted)` when inotify has run out of watches. Any other
/// failure is logged and leaves that one path unwatched.
fn watch_one<W: notify::Watcher + ?Sized>(
    watcher: &mut W,
    path: &Path,
    mode: RecursiveMode,
) -> Result<(), Exhausted> {
    match watcher.watch(path, mode) {
        Ok(()) => Ok(()),
        Err(error) if matches!(error.kind, notify::ErrorKind::MaxFilesWatch) => Err(Exhausted),
        Err(error) => {
            tracing::debug!(%error, path = %path.display(), "cannot watch");
            Ok(())
        }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        // Both send to the batcher, which ends once neither does.
        self.work_tree.take();
        self.running.take();
        if let Some(batcher) = self.batcher.take() {
            // A batcher panic was already reported by the panic hook.
            let _ = batcher.join();
        }
    }
}

fn lock(git_dirs: &Mutex<Option<GitDirs>>) -> MutexGuard<'_, Option<GitDirs>> {
    // Whole at any moment, as it is only ever replaced.
    git_dirs.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Adds what `event` changed: each path outside `git_dirs`; `git` for one inside that a read of
/// git depends on; `rescan` and `git` for a rescan. Access events and other paths inside
/// `git_dirs` change nothing; an error is logged.
fn note(changes: &mut Changes, event: RawEvent, git_dirs: Option<&GitDirs>) {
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
        match git_dirs {
            Some(git_dirs) if git_dirs.holds(&path) => changes.git |= git_dirs.is_read(&path),
            _ => {
                changes.paths.insert(path);
            }
        }
    }
}

/// Batches a source's raw events into [`Changes`].
struct Batcher<C> {
    raw: Receiver<RawEvent>,
    git_dirs: Arc<Mutex<Option<GitDirs>>>,
    clock: C,
    /// When the next periodic rescan is due; `None` for a source that needs none.
    rescan_at: Option<Instant>,
    /// An event came since the last periodic rescan.
    heard: bool,
}

impl<C: Fn() -> Instant> Batcher<C> {
    /// The changes from the first event that changes anything, or from a periodic rescan coming
    /// due, until `WINDOW` has passed by `clock`, or until `raw` closes; `None` once `raw`
    /// closes with nothing pending. A rescan due by the end of the window joins the batch.
    fn next_changes(&mut self) -> Option<Changes> {
        let mut changes = Changes::default();
        while changes.is_empty() && !self.rescan_due() {
            match self.next_event() {
                Ok(event) => self.take_in(&mut changes, event),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return None,
            }
        }

        let deadline = (self.clock)() + WINDOW;
        while let Some(left) = deadline.checked_duration_since((self.clock)()) {
            match self.raw.recv_timeout(left) {
                Ok(event) => self.take_in(&mut changes, event),
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => break,
            }
        }

        if self.rescan_due() {
            changes.rescan = true;
            changes.quiet = !std::mem::take(&mut self.heard);
            self.rescan_at = Some((self.clock)() + RESCAN_INTERVAL);
        }

        Some(changes)
    }

    fn take_in(&mut self, changes: &mut Changes, event: RawEvent) {
        self.heard |= event.is_ok();
        note(changes, event, lock(&self.git_dirs).as_ref());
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

/// The git worktree holding `directory`, or `directory` itself outside git. A worktree's `.git`
/// can be a file, so any `.git` that resolves marks one. Never asks git, which would block the UI
/// loop this may run on.
#[must_use]
pub fn project_of<'a>(directory: &'a Path, fs: &impl Fs) -> &'a Path {
    directory
        .ancestors()
        .find(|dir| fs.canonicalize(&dir.join(".git")).is_ok())
        .unwrap_or(directory)
}

/// The git folder shared by every worktree of the repository holding `directory`; `None` outside
/// git.
#[must_use]
pub fn repository_of(directory: &Path, fs: &impl Fs) -> Option<PathBuf> {
    common_dir(&git_dir(directory, fs)?, fs)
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

    fn main_checkout() -> GitDirs {
        GitDirs {
            own: "/r/.git".into(),
            shared: "/r/.git".into(),
        }
    }

    fn noted(event: RawEvent) -> Changes {
        let mut changes = Changes::default();
        note(&mut changes, event, Some(&main_checkout()));
        changes
    }

    fn batcher<C: Fn() -> Instant>(
        raw: Receiver<RawEvent>,
        clock: C,
        rescan_at: Option<Instant>,
    ) -> Batcher<C> {
        Batcher {
            raw,
            git_dirs: Arc::new(Mutex::new(Some(main_checkout()))),
            clock,
            rescan_at,
            heard: false,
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

        let quiet = Changes {
            quiet: true,
            ..periodic_rescan()
        };
        assert_eq!(batch, Some(quiet));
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
    fn a_rescan_is_quiet_when_no_event_came_since_the_last_one() {
        let (raw, events) = mpsc::channel();
        // Inside the git dir, so the event itself changes nothing.
        raw.send(Ok(created("/r/.git/objects/ab/cd"))).unwrap();
        let now = Cell::new(Instant::now());
        // The second reading after a rescan is past the next one's time, so no read waits.
        let step = RESCAN_INTERVAL * 9 / 10;
        let due = now.get() + RESCAN_INTERVAL;
        let mut batcher = batcher(events, ticking(&now, step), Some(due));

        for quiet in [false, true, true] {
            let expected = Changes {
                quiet,
                ..periodic_rescan()
            };
            assert_eq!(batcher.next_changes(), Some(expected));
        }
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
    fn a_git_file_asks_for_git_when_a_read_would_find_it_changed() {
        let linked = GitDirs {
            own: "/r/.git/worktrees/linked".into(),
            shared: "/r/.git".into(),
        };

        for (git_dirs, path, asks) in [
            (main_checkout(), "HEAD", true),
            (main_checkout(), "index", true),
            (main_checkout(), "logs/HEAD", true),
            (main_checkout(), "refs/remotes/origin/main", true),
            (main_checkout(), "packed-refs", true),
            (main_checkout(), "config", true),
            (main_checkout(), "info/exclude", true),
            (main_checkout(), "reftable/tables.list", true),
            (main_checkout(), "objects/ab/cd", false),
            (main_checkout(), "index.lock", false),
            (main_checkout(), "refs/remotes/origin/main.lock", false),
            // Another worktree's branch, or its own HEAD.
            (main_checkout(), "refs/heads/other", false),
            (main_checkout(), "worktrees/linked/logs/HEAD", false),
            (linked.clone(), "worktrees/linked/logs/HEAD", true),
            (linked.clone(), "worktrees/linked/index", true),
            (linked.clone(), "refs/remotes/origin/main", true),
            (linked.clone(), "logs/HEAD", false),
            (linked, "index", false),
        ] {
            let mut changes = Changes::default();
            let event = created(&format!("/r/.git/{path}"));

            note(&mut changes, Ok(event), Some(&git_dirs));

            let expected = Changes {
                git: asks,
                ..Changes::default()
            };
            assert_eq!(changes, expected, "{path} in {}", git_dirs.own.display());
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
