//! Watches a whole work tree on inotify, which watches one folder at a time.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use notify::event::{CreateKind, ModifyKind, RemoveKind};
use notify::{EventKind, RecursiveMode, Watcher as _};

use super::{Exhausted, RawEvent, watch_one};
use crate::tree::CancelToken;

/// How long after running out of watches the whole tree is tried again. A try takes every watch the
/// user has left for a moment, so it must be rare.
pub(super) const RETRY_INTERVAL: Duration = Duration::from_mins(5);

/// Watches each folder at or below a root that git does not ignore, those that come later
/// included, from a thread of its own. When watches run out it gives all of its own back, and tries
/// again every [`RETRY_INTERVAL`]. Dropping it stops and joins the thread, and gives them back too.
// shortcut: misses a tracked file in an ignored folder, and an edit to the ignore files above the
// root or in the git dir, which wait for the git poll; ask git for the folders if that is too late.
#[derive(Debug)]
pub(super) struct WorkTree {
    told: Sender<Told>,
    stop: CancelToken,
    is_complete: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

#[derive(Debug)]
enum Told {
    /// The folders at or below this path may be others than those watched.
    Refresh(PathBuf),
    Stop,
}

impl WorkTree {
    /// Starts after `delay`. Sends each event below `root` to `raw`, and one more for each path
    /// whose folders it began to watch, because what changed there before that had no event.
    pub(super) fn watch(root: PathBuf, raw: Sender<RawEvent>, delay: Duration) -> Self {
        let (told, queue) = mpsc::channel();
        let stop = CancelToken::new();
        let is_complete = Arc::new(AtomicBool::new(false));

        let thread = {
            let (told, stop) = (told.clone(), stop.clone());
            let is_complete = Arc::clone(&is_complete);
            let delays = std::iter::once(delay).chain(std::iter::repeat(RETRY_INTERVAL));
            thread::spawn(move || {
                keep_watching(&queue, delays, || {
                    let mut folders =
                        Folders::new(root.clone(), raw.clone(), told.clone(), stop.clone())?;
                    let followed = folders.follow(&queue, &is_complete);
                    is_complete.store(false, Ordering::Release);
                    folders.release();

                    followed
                });
            })
        };

        Self {
            told,
            stop,
            is_complete,
            thread: Some(thread),
        }
    }

    /// Whether each change below the root now has an event.
    pub(super) fn is_complete(&self) -> bool {
        self.is_complete.load(Ordering::Acquire)
    }
}

impl Drop for WorkTree {
    fn drop(&mut self) {
        // The token ends a refresh midway, and the message ends the wait for one. The queue never
        // closes by itself, because the watcher on the thread sends to it too.
        self.stop.cancel();
        let _ = self.told.send(Told::Stop);
        if let Some(thread) = self.thread.take() {
            // A panic on the thread was already reported by the panic hook.
            let _ = thread.join();
        }
    }
}

/// Runs `watch` after the first of `delays`, and after the next each time it runs out of watches,
/// until it ends otherwise or `queue` says to stop.
fn keep_watching(
    queue: &Receiver<Told>,
    delays: impl Iterator<Item = Duration>,
    mut watch: impl FnMut() -> Result<(), Exhausted>,
) {
    for delay in delays {
        if is_stopped_within(queue, delay) || watch().is_ok() {
            return;
        }
        tracing::warn!("file watch limit reached; watching only the folders that show");
    }
}

/// Whether `queue` says to stop within `delay`. Drops what it says to refresh, which the next watch
/// finds by itself.
fn is_stopped_within(queue: &Receiver<Told>, delay: Duration) -> bool {
    loop {
        match queue.recv_timeout(delay) {
            Ok(Told::Refresh(_)) => {}
            Ok(Told::Stop) | Err(RecvTimeoutError::Disconnected) => return true,
            Err(RecvTimeoutError::Timeout) => return false,
        }
    }
}

/// The folders watched so far, and the watcher that holds them.
struct Folders {
    root: PathBuf,
    watcher: notify::RecommendedWatcher,
    /// Closes once the watcher, after its drop, has given its watches back.
    released: Receiver<()>,
    watched: BTreeSet<PathBuf>,
    raw: Sender<RawEvent>,
    stop: CancelToken,
}

impl Folders {
    /// Fails when the user has no inotify instance left.
    fn new(
        root: PathBuf,
        raw: Sender<RawEvent>,
        told: Sender<Told>,
        stop: CancelToken,
    ) -> Result<Self, Exhausted> {
        let (held, released) = mpsc::channel();
        let on_event = {
            let (root, raw) = (root.clone(), raw.clone());
            move |event: RawEvent| {
                let _held = &held;
                for path in event.iter().flat_map(|event| to_refresh(event, &root)) {
                    let _ = told.send(Told::Refresh(path));
                }
                let _ = raw.send(event);
            }
        };
        let config = notify::Config::default().with_event_kinds(notify::EventKindMask::CORE);
        let watcher = notify::RecommendedWatcher::new(on_event, config).map_err(|error| {
            tracing::warn!(%error, "cannot watch the whole work tree");
            Exhausted
        })?;

        Ok(Self {
            root,
            watcher,
            released,
            watched: BTreeSet::new(),
            raw,
            stop,
        })
    }

    /// Gives every watch back before it returns, so that another watcher can take one.
    fn release(self) {
        drop(self.watcher);
        // Nothing is ever sent, so this waits for the channel to close.
        let _ = self.released.recv();
    }

    /// Refreshes the root, then each path `queue` names until it says to stop. `is_complete` is
    /// set once the root is done.
    fn follow(
        &mut self,
        queue: &Receiver<Told>,
        is_complete: &AtomicBool,
    ) -> Result<(), Exhausted> {
        let mut next = Some(BTreeSet::from([self.root.clone()]));
        while let Some(paths) = next {
            let mut refreshed = Vec::new();
            for path in paths {
                if self.refresh(&path)? {
                    refreshed.push(path);
                }
            }
            if self.stop.is_cancelled() {
                return Ok(());
            }

            is_complete.store(true, Ordering::Release);
            for path in refreshed {
                let _ = self
                    .raw
                    .send(Ok(notify::Event::new(EventKind::Any).add_path(path)));
            }

            next = next_paths(queue);
        }

        Ok(())
    }

    /// Watches the folders now at or below `path` in place of those watched before, and returns
    /// whether there are any. Each is watched anew, because a folder made again or moved keeps
    /// its path or its watch, not both.
    fn refresh(&mut self, path: &Path) -> Result<bool, Exhausted> {
        let below = self.watched.range(path.to_path_buf()..);
        let old: Vec<PathBuf> = below
            .take_while(|folder| folder.starts_with(path))
            .cloned()
            .collect();
        for folder in &old {
            // Fails for a folder that is gone, which took its watch with it.
            let _ = self.watcher.unwatch(folder);
            self.watched.remove(folder);
        }

        if !path.is_dir() {
            return Ok(false);
        }
        let mut is_any = false;
        for folder in unignored_folders(path, &self.root) {
            if self.stop.is_cancelled() {
                break;
            }
            watch_one(&mut self.watcher, &folder, RecursiveMode::NonRecursive)?;
            self.watched.insert(folder);
            is_any = true;
        }

        Ok(is_any)
    }
}

/// Waits for `queue` to name a path to refresh, and returns it with all others named by then;
/// `None` once it says to stop.
fn next_paths(queue: &Receiver<Told>) -> Option<BTreeSet<PathBuf>> {
    let first = queue.recv().ok()?;

    std::iter::once(first)
        .chain(queue.try_iter())
        .map(|told| match told {
            Told::Refresh(path) => Some(path),
            Told::Stop => None,
        })
        .collect()
}

/// The paths to refresh after `event`: `root` when events were lost, a folder that came, went or
/// moved, and the folder of a changed `.gitignore`.
fn to_refresh(event: &notify::Event, root: &Path) -> Vec<PathBuf> {
    if event.need_rescan() {
        return vec![root.to_path_buf()];
    }

    let may_move_folders = matches!(
        event.kind,
        EventKind::Create(CreateKind::Folder)
            | EventKind::Remove(RemoveKind::Folder)
            | EventKind::Modify(ModifyKind::Name(_))
    );
    event
        .paths
        .iter()
        .filter_map(|path| {
            if path.file_name().is_some_and(|name| name == ".gitignore") {
                path.parent()
            } else {
                may_move_folders.then_some(path.as_path())
            }
        })
        .map(Path::to_path_buf)
        .collect()
}

/// The folders at or below `path`, itself at or below `root`, that git does not ignore. Enters no
/// `.git` and follows no symlink.
fn unignored_folders(path: &Path, root: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    // A walk never asks whether the folder it starts from is ignored, which only its parent says.
    // The root is watched even when a repo around it ignores it.
    let start = if path == root {
        path
    } else {
        path.parent().unwrap_or(path)
    };

    let is_wanted = {
        let path = path.to_path_buf();
        move |entry: &ignore::DirEntry| {
            entry.file_type().is_some_and(|kind| kind.is_dir())
                && entry.file_name() != ".git"
                && entry.path().starts_with(&path)
        }
    };
    ignore::WalkBuilder::new(start)
        .hidden(false)
        .ignore(false)
        .filter_entry(is_wanted.clone())
        .build()
        .filter_map(Result::ok)
        .filter(is_wanted)
        .map(ignore::DirEntry::into_path)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use notify::event::{DataChange, Flag, RenameMode};

    use super::*;

    /// A scratch repo's root, holding each of `folders`.
    fn repo(folders: &[&str]) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join(".git")).unwrap();
        for folder in folders {
            fs::create_dir_all(root.path().join(folder)).unwrap();
        }

        root
    }

    /// The folders found from `path` in the repo at `root`, relative to it.
    fn found(root: &Path, path: &str) -> BTreeSet<String> {
        unignored_folders(&root.join(path), root)
            .map(|folder| folder.strip_prefix(root).unwrap().display().to_string())
            .collect()
    }

    fn set(folders: &[&str]) -> BTreeSet<String> {
        folders.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn a_walk_finds_the_folders_git_does_not_ignore() {
        let repo = repo(&[
            "src/deep",
            "src/gen/out",
            ".config",
            "node_modules/a",
            ".git/refs",
        ]);
        let root = repo.path();
        fs::write(root.join(".gitignore"), "node_modules/\n").unwrap();
        fs::write(root.join("src/.gitignore"), "/gen/\n").unwrap();
        fs::write(root.join("src/file"), "").unwrap();
        // Read by `rg`, not by git.
        fs::write(root.join(".ignore"), "deep\n").unwrap();
        std::os::unix::fs::symlink(root.join("src"), root.join("link")).unwrap();

        assert_eq!(found(root, ""), set(&["", ".config", "src", "src/deep"]));
    }

    #[test]
    fn a_walk_from_a_folder_finds_it_and_those_below_it_alone() {
        let repo = repo(&["src/deep/er", "src/deeper", "src/other"]);

        assert_eq!(
            found(repo.path(), "src/deep"),
            set(&["src/deep", "src/deep/er"])
        );
    }

    #[test]
    fn a_walk_from_an_ignored_folder_finds_none() {
        let repo = repo(&["target/debug"]);
        fs::write(repo.path().join(".gitignore"), "target\n").unwrap();

        assert_eq!(found(repo.path(), "target"), set(&[]));
    }

    #[test]
    fn a_root_that_a_repo_around_it_ignores_is_walked() {
        let outer = repo(&["trees/one/.git", "trees/one/src"]);
        fs::write(outer.path().join(".gitignore"), "trees/\n").unwrap();

        assert_eq!(
            found(&outer.path().join("trees/one"), ""),
            set(&["", "src"])
        );
    }

    #[test]
    fn only_an_event_that_may_change_the_folders_asks_for_a_refresh() {
        let written = EventKind::Modify(ModifyKind::Data(DataChange::Any));
        let renamed = EventKind::Modify(ModifyKind::Name(RenameMode::To));

        for (kind, path, refreshed) in [
            (EventKind::Create(CreateKind::Folder), "/r/a", Some("/r/a")),
            (EventKind::Remove(RemoveKind::Folder), "/r/a", Some("/r/a")),
            (renamed, "/r/a", Some("/r/a")),
            (EventKind::Create(CreateKind::File), "/r/a", None),
            (written, "/r/a", None),
            (written, "/r/src/.gitignore", Some("/r/src")),
            (renamed, "/r/.gitignore", Some("/r")),
        ] {
            let event = notify::Event::new(kind).add_path(path.into());

            let refreshed: Vec<PathBuf> = refreshed.into_iter().map(PathBuf::from).collect();
            assert_eq!(to_refresh(&event, Path::new("/r")), refreshed, "{event:?}");
        }

        let lost = notify::Event::new(EventKind::Other).set_flag(Flag::Rescan);
        assert_eq!(to_refresh(&lost, Path::new("/r")), [PathBuf::from("/r")]);
    }

    #[test]
    fn a_watch_that_runs_out_is_tried_again_until_told_to_stop() {
        let (told, queue) = mpsc::channel();
        let mut tries = 0;

        keep_watching(&queue, std::iter::repeat(Duration::ZERO), || {
            tries += 1;
            if tries == 3 {
                told.send(Told::Stop).unwrap();
            }
            Err(Exhausted)
        });

        assert_eq!(tries, 3);
    }

    #[test]
    fn a_watch_that_ends_otherwise_is_not_tried_again() {
        let (_told, queue) = mpsc::channel();
        let mut tries = 0;

        keep_watching(&queue, std::iter::repeat(Duration::ZERO), || {
            tries += 1;
            Ok(())
        });

        assert_eq!(tries, 1);
    }
}
