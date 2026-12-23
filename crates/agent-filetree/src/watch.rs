//! Outside changes: watches the folders whose listings show, and the git dir's `HEAD` and
//! `index`, and batches what changed.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use notify::{EventKind, RecursiveMode, Watcher as _};

/// How long a batch collects events after its first.
pub const WINDOW: Duration = Duration::from_millis(200);
/// How often the polling fallback looks.
pub const POLL_INTERVAL: Duration = Duration::from_secs(1);

type RawEvent = notify::Result<notify::Event>;

/// What changed in one window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changes {
    /// The folder holding each changed path outside the git dir.
    pub folders: BTreeSet<PathBuf>,
    /// The git dir's `HEAD` or `index` changed, or events were lost.
    pub git: bool,
    /// Events were lost, so any watched folder may have changed.
    pub rescan: bool,
}

impl Changes {
    fn is_empty(&self) -> bool {
        self.folders.is_empty() && !self.git && !self.rescan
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
        let batch_git_dir = git_dir.clone();
        let batcher = std::thread::spawn(move || {
            while let Some(batch) = next_changes(&raw_events, batch_git_dir.as_deref(), &clock) {
                if changes_tx.send(batch).is_err() {
                    break;
                }
            }
        });

        let mut watcher = Watcher {
            running: Some(Running {
                source: Source::start(backend, raw.clone()),
                raw,
            }),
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

/// Adds what `event` changed: the folder holding each path outside `git_dir`; `git` for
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
                let mut folder = path;
                if folder.pop() {
                    changes.folders.insert(folder);
                }
            }
        }
    }
}

/// The changes from the first event that changes anything until `WINDOW` has passed by
/// `clock`, or until `raw` closes; `None` once `raw` closes with nothing pending.
fn next_changes(
    raw: &Receiver<RawEvent>,
    git_dir: Option<&Path>,
    clock: &dyn Fn() -> Instant,
) -> Option<Changes> {
    let mut changes = Changes::default();
    while changes.is_empty() {
        note(&mut changes, raw.recv().ok()?, git_dir);
    }

    let deadline = clock() + WINDOW;
    while let Some(left) = deadline.checked_duration_since(clock()) {
        match raw.recv_timeout(left) {
            Ok(event) => note(&mut changes, event, git_dir),
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => break,
        }
    }

    Some(changes)
}

/// The git dir of the repo holding `root`: the nearest `.git` folder at or above it, or the
/// folder a `.git` file's `gitdir:` line names, canonicalized.
// ponytail: found once at startup; re-find it on re-root if a re-root above the repo matters.
#[must_use]
pub fn git_dir(root: &Path) -> Option<PathBuf> {
    let (folder, dot_git) = root
        .ancestors()
        .map(|folder| (folder, folder.join(".git")))
        .find(|(_, dot_git)| dot_git.exists())?;

    if dot_git.is_dir() {
        return fs::canonicalize(dot_git).ok();
    }

    let text = fs::read_to_string(&dot_git).ok()?;
    let target = text
        .lines()
        .find_map(|line| line.strip_prefix("gitdir:"))?
        .trim();

    fs::canonicalize(folder.join(target)).ok()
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

    #[test]
    fn a_burst_in_one_folder_is_one_batch() {
        let events = queued(1_000);
        let now = Instant::now();

        let batch = next_changes(&events, None, &|| now).unwrap();

        assert_eq!(batch.folders, folders(&["/r/src"]));
        assert_eq!(next_changes(&events, None, &|| now), None);
    }

    #[test]
    fn a_steady_stream_is_cut_every_window() {
        let events = queued(1_000);
        let now = Cell::new(Instant::now());
        let clock = || {
            now.set(now.get() + Duration::from_millis(1));
            now.get()
        };

        let mut batches = 0;
        while let Some(batch) = next_changes(&events, None, &clock) {
            assert_eq!(batch.folders, folders(&["/r/src"]));
            batches += 1;
        }

        // The clock ticks once per event, so each full batch holds its first event and the 200
        // of its window: 1,000 events make four full batches and a part.
        assert_eq!(batches, 5);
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

        assert_eq!(next_changes(&queued(0), None, &|| now), None);
    }
}
