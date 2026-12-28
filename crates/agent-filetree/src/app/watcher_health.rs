//! Whether the file watcher still reports changes, judged by what its periodic rescans find.

use agent_filetree::tree::{Fs, Relisted};
use agent_filetree::watch::Changes;

use super::{App, Flow};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum WatcherHealth {
    /// No rescan of this root yet: the first may find what changed before the watch began.
    #[default]
    Unchecked,
    Reporting,
    /// A rescan found an entry that came or went with no event, which may only be late.
    Doubted,
    Silent,
}

impl WatcherHealth {
    /// The health once the watcher sent `changes`, which `found` this much new in the listings.
    fn after(self, changes: &Changes, found: Relisted) -> Self {
        match self {
            Self::Unchecked if !changes.rescan => Self::Unchecked,
            Self::Unchecked => Self::Reporting,
            _ if !changes.quiet => Self::Reporting,
            Self::Doubted | Self::Silent => Self::Silent,
            // A size or a time alone proves nothing: `FSEvents` tells of a write only once the
            // file is closed.
            Self::Reporting if found == Relisted::Entries => Self::Doubted,
            Self::Reporting => Self::Reporting,
        }
    }
}

impl App {
    /// Applies what the watcher sent, and judges by it whether the watcher still reports changes.
    pub(super) fn hear_watcher(&mut self, changes: &Changes, fs: &impl Fs) -> Flow {
        let was_silent = self.is_watcher_silent();
        let noted = self.note_on_disk(changes);
        let found = self.apply_changes(changes, fs);
        self.watcher_health = self.watcher_health.after(changes, found);

        if self.is_watcher_silent() == was_silent {
            return noted.max(found.into());
        }
        if was_silent {
            tracing::info!("file events are back");
        } else {
            tracing::warn!("files change and no file event comes; fseventsd may be stuck");
        }
        Flow::Redraw
    }

    /// Whether files change and the watcher says nothing of it.
    pub fn is_watcher_silent(&self) -> bool {
        self.watcher_health == WatcherHealth::Silent
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::Path;

    use agent_filetree::follow::Followed;

    use super::*;
    use crate::app::tests::{add, crates_app, feed, fixture_app};
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs::{self, MemFs, ROOT};

    const QUIET_RESCAN: Changes = Changes {
        paths: std::collections::BTreeSet::new(),
        git: false,
        rescan: true,
        quiet: true,
    };

    fn send(app: &mut App, changes: Changes, fs: &MemFs) -> Flow {
        flow_for_event(app, AppEvent::Changed(changes), fs)
    }

    /// An app whose first rescan of its root is over.
    fn rescanned(fs: &MemFs) -> App {
        let mut app = fixture_app(fs);
        send(&mut app, QUIET_RESCAN, fs);
        app
    }

    /// Has `app`'s watcher miss a new file.
    pub(crate) fn silence(app: &mut App, fs: &mut MemFs) {
        send(app, QUIET_RESCAN, fs);
        add(fs, ROOT, test_fs::file("new.txt", 1, 1));
        send(app, QUIET_RESCAN, fs);
        send(app, QUIET_RESCAN, fs);
        assert!(app.is_watcher_silent());
    }

    fn silent(fs: &mut MemFs) -> App {
        let mut app = fixture_app(fs);
        silence(&mut app, fs);
        app
    }

    #[test]
    fn a_new_file_with_no_event_by_the_next_rescan_means_the_watcher_is_silent() {
        let mut fs = test_fs::fixture_fs();
        let mut app = rescanned(&fs);
        add(&mut fs, ROOT, test_fs::file("new.txt", 1, 1));

        send(&mut app, QUIET_RESCAN, &fs);
        assert!(!app.is_watcher_silent());

        assert_eq!(send(&mut app, QUIET_RESCAN, &fs), Flow::Redraw);
        assert!(app.is_watcher_silent());
    }

    #[test]
    fn a_late_event_clears_the_doubt() {
        let mut fs = test_fs::fixture_fs();
        let mut app = rescanned(&fs);
        add(&mut fs, ROOT, test_fs::file("new.txt", 1, 1));
        send(&mut app, QUIET_RESCAN, &fs);

        let late = Changes {
            paths: [Path::new(ROOT).join("new.txt")].into(),
            ..Changes::default()
        };
        send(&mut app, late, &fs);
        send(&mut app, QUIET_RESCAN, &fs);

        assert!(!app.is_watcher_silent());
    }

    /// `FSEvents` tells of a write only once the file is closed.
    #[test]
    fn a_log_that_grows_while_a_program_holds_it_open_is_no_silence() {
        let mut fs = test_fs::fixture_fs();
        add(&mut fs, ROOT, test_fs::file("dev.log", 1, 1));
        let mut app = rescanned(&fs);

        for length in 2..6 {
            let entries = fs.dirs.get_mut(Path::new(ROOT)).unwrap();
            entries.pop();
            entries.push(test_fs::file("dev.log", length, length));

            assert_eq!(send(&mut app, QUIET_RESCAN, &fs), Flow::Redraw);
            assert!(!app.is_watcher_silent());
        }
    }

    #[test]
    fn a_change_from_before_the_watch_began_is_no_silence() {
        let mut fs = test_fs::fixture_fs();
        let (mut app, crates) = crates_app(&fs);
        add(&mut fs, ROOT, test_fs::file("new.txt", 1, 1));

        send(&mut app, QUIET_RESCAN, &fs);
        send(&mut app, QUIET_RESCAN, &fs);
        assert!(!app.is_watcher_silent(), "at startup");

        app.re_root(Path::new(&crates), None, &fs);
        add(&mut fs, &crates, test_fs::file("new.txt", 1, 1));
        send(&mut app, QUIET_RESCAN, &fs);
        send(&mut app, QUIET_RESCAN, &fs);
        assert!(!app.is_watcher_silent(), "on a new root");
    }

    #[test]
    fn a_silent_watcher_is_heard_again_at_its_next_event() {
        let below_a_closed_folder = Changes {
            paths: [Path::new(ROOT).join("crates/new.txt")].into(),
            ..Changes::default()
        };
        // An event that changes nothing leaves its mark on the next rescan alone.
        let not_quiet = Changes {
            quiet: false,
            ..QUIET_RESCAN
        };

        for changes in [below_a_closed_folder, not_quiet] {
            let mut fs = test_fs::fixture_fs();
            let mut app = silent(&mut fs);

            assert_eq!(send(&mut app, changes, &fs), Flow::Redraw);
            assert!(!app.is_watcher_silent());
        }
    }

    #[test]
    fn a_silent_watcher_stays_silent_through_what_others_send() {
        let mut fs = test_fs::fixture_fs();
        let mut app = silent(&mut fs);

        flow_for_event(&mut app, AppEvent::Followed(Followed::GitRescan), &fs);
        feed(&mut app, "j", &fs);
        send(&mut app, QUIET_RESCAN, &fs);

        assert!(app.is_watcher_silent());
    }
}
