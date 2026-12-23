//! Waits for files that another process writes, such as a session file, by hearing of the write.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use notify::{EventKindMask, RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::Notify;
use tokio::time::timeout;

/// The longest wait without an event, as a multiple of the shortest.
const LONGEST: u32 = 25;

/// Waits for a change to files of one folder.
#[derive(Debug)]
pub struct FileWatch {
    folder: PathBuf,
    names: Vec<OsString>,
    changed: Arc<Notify>,
    /// `None` while the folder cannot be watched, such as before it exists.
    watcher: Option<RecommendedWatcher>,
    shortest: Duration,
    /// The next wait, which doubles each time no event ends one.
    wait: Duration,
}

impl FileWatch {
    /// Watches `files`, which share a folder, polling every `shortest` while that is not possible.
    #[must_use]
    pub fn new(files: &[&Path], shortest: Duration) -> Self {
        let folder = files.iter().find_map(|file| file.parent());
        let names = files.iter().filter_map(|file| file.file_name());
        let mut watch = Self {
            folder: folder.unwrap_or(Path::new("/")).to_path_buf(),
            names: names.map(OsStr::to_owned).collect(),
            changed: Arc::new(Notify::new()),
            watcher: None,
            shortest,
            wait: shortest,
        };
        watch.watcher = watch.start();

        watch
    }

    /// Returns when a file may have changed: on an event, or, in case one was lost, after a wait
    /// that grows while there are none. Cancel-safe.
    pub async fn changed(&mut self) {
        if self.watcher.is_none() {
            self.watcher = self.start();
            if self.watcher.is_some() {
                return;
            }
        }

        let heard = timeout(self.wait, self.changed.notified()).await.is_ok();
        self.wait = if heard || self.watcher.is_none() {
            self.shortest
        } else {
            (self.wait * 2).min(self.shortest * LONGEST)
        };
    }

    fn start(&self) -> Option<RecommendedWatcher> {
        let names = self.names.clone();
        let changed = Arc::clone(&self.changed);
        let on_event = move |event: notify::Result<notify::Event>| {
            // An error may stand for a lost event.
            if event.map_or(true, |event| is_about(&event, &names)) {
                changed.notify_one();
            }
        };

        let config = notify::Config::default().with_event_kinds(EventKindMask::CORE);
        let mut watcher = RecommendedWatcher::new(on_event, config).ok()?;
        watcher
            .watch(&self.folder, RecursiveMode::NonRecursive)
            .ok()?;

        Some(watcher)
    }
}

/// Whether `event` names one of `names`, or says that events were lost.
fn is_about(event: &notify::Event, names: &[OsString]) -> bool {
    event.need_rescan()
        || event
            .paths
            .iter()
            .filter_map(|path| path.file_name())
            .any(|name| names.iter().any(|watched| watched == name))
}

#[cfg(test)]
mod tests {
    use notify::EventKind;
    use notify::event::Flag;
    use tokio::time::Instant;

    use super::*;

    const SHORTEST: Duration = Duration::from_millis(200);

    #[tokio::test(start_paused = true)]
    async fn a_quiet_hour_wakes_the_pane_a_few_times_a_minute() {
        let folder = tempfile::tempdir().unwrap();
        let mut watch = FileWatch::new(&[&folder.path().join("a")], SHORTEST);
        let end = Instant::now() + Duration::from_hours(1);

        let mut waits = 0;
        while Instant::now() < end {
            watch.changed().await;
            waits += 1;
        }

        assert!(waits < 60 * 13, "{waits} waits");
    }

    #[tokio::test]
    async fn a_folder_made_later_is_watched_from_then_on() {
        let holder = tempfile::tempdir().unwrap();
        let folder = holder.path().join("sessions");
        let mut watch = FileWatch::new(&[&folder.join("a")], SHORTEST);
        assert!(watch.watcher.is_none());

        std::fs::create_dir(&folder).unwrap();
        watch.changed().await;

        assert!(watch.watcher.is_some());
    }

    #[test]
    fn only_a_watched_name_or_a_loss_is_a_change() {
        let names = [OsString::from("a.jsonl")];
        let event = |path: &str| notify::Event::new(EventKind::Any).add_path(path.into());

        assert!(is_about(&event("/s/a.jsonl"), &names));
        assert!(!is_about(&event("/s/b.jsonl"), &names));
        let lost = notify::Event::new(EventKind::Other).set_flag(Flag::Rescan);
        assert!(is_about(&lost, &names));
    }
}
