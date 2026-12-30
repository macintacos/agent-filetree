//! Lighting the files that change on disk while the agent's command runs, since a script it runs
//! can write files that its command line doesn't name.

use std::collections::BTreeSet;
use std::mem;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agent_filetree::tool_paths::FOUND_LIMIT;
use agent_filetree::tree::{EntryKind, Fs};
use agent_filetree::watch::Changes;
use agent_filetree_core::{FeedLine, Outcome, RUN_CAP};

use super::shimmer::age_at;
use super::{App, Flow, epoch_millis};

/// How long after a call a change still counts as its own: the watcher tells of one a moment late.
const LATE_FOR: Duration = Duration::from_secs(1);

/// What changed on disk for the next frame to light.
#[derive(Debug, Default)]
pub(super) struct OnDisk {
    changed: BTreeSet<PathBuf>,
    last_frame: Option<SystemTime>,
}

impl OnDisk {
    pub(super) fn changed(&self) -> impl Iterator<Item = &PathBuf> {
        self.changed.iter()
    }
}

impl App {
    /// Keeps what the watcher saw change that a command may light in the next frame.
    pub(super) fn note_on_disk(&mut self, changes: &Changes) -> Flow {
        // An event has no time of its own. The last frame's is never later, so it misses no command,
        // and one it wrongly takes for due costs a single frame, which moves it on.
        let last_frame = self.on_disk.last_frame.unwrap_or(UNIX_EPOCH);
        if self.command_at(last_frame).is_none() {
            return Flow::Continue;
        }

        let kept: Vec<PathBuf> = changes
            .paths
            .iter()
            .filter(|path| path.starts_with(self.root()))
            .cloned()
            .collect();
        if kept.is_empty() {
            return Flow::Continue;
        }
        self.on_disk.changed.extend(kept);

        Flow::Redraw
    }

    /// Adds the files that changed since the last frame to the command that runs at `now` or has
    /// just ended. A file that another call has just touched stays that call's, and of what git
    /// ignores only [the row that is in the way](App::fronts) lights.
    pub(super) fn light_on_disk(&mut self, now: SystemTime, fs: &impl Fs) {
        self.on_disk.last_frame = Some(now);
        let changed = mem::take(&mut self.on_disk.changed);
        let Some(command) = self.command_at(now) else {
            return;
        };
        let mut ignored = Vec::new();
        let mut news = BTreeSet::new();
        for path in changed {
            if self.is_a_calls(&path, now) {
                continue;
            }
            if self.leaves_out(&path) {
                ignored.push(path);
            } else {
                news.insert(path);
            }
        }

        let call_id = command.call_id.clone();
        let room = FOUND_LIMIT.saturating_sub(command.paths.len());
        let files = files_among(&news, room, fs);
        let fronts = self.fronts(&call_id, &ignored);

        let at = epoch_millis(now);
        self.store.files_changed(&call_id, &files, at);
        self.store.changed_below(&call_id, &fronts, at);
    }

    /// What the call `call_id` lights for its changes to `paths`, all of them gitignored: the row in
    /// the way of each. Once the call would light more than [`FOUND_LIMIT`] such rows, it lights the
    /// topmost ignored folder above each instead, or nothing when even those are too many.
    fn fronts(&self, call_id: &str, paths: &[PathBuf]) -> BTreeSet<PathBuf> {
        if paths.is_empty() {
            return BTreeSet::new();
        }

        let touches = self.shown_family().into_iter().flat_map(|f| &f.touches);
        let held: BTreeSet<&PathBuf> = touches
            .filter(|(_, row)| row.iter().any(|touch| touch.call_id == call_id))
            .map(|(path, _)| path)
            .filter(|path| self.tree.is_ignored(path))
            .collect();
        let fronts: BTreeSet<PathBuf> = paths
            .iter()
            .filter_map(|path| self.tree.ignored_front(path))
            .filter(|front| !held.contains(front))
            .collect();
        if held.len() + fronts.len() <= FOUND_LIMIT {
            return fronts;
        }

        let folders: BTreeSet<PathBuf> = paths
            .iter()
            .filter_map(|path| {
                let above = path.ancestors().skip(1);
                above
                    .take_while(|folder| self.tree.is_ignored(folder))
                    .last()
            })
            .map(Path::to_path_buf)
            .collect();

        if folders.len() > FOUND_LIMIT {
            BTreeSet::new()
        } else {
            folders
        }
    }

    /// The shown family's newest shell command, while it runs or a change of its own may still come.
    fn command_at(&self, now: SystemTime) -> Option<&FeedLine> {
        let mut newest_first = self.shown_family()?.feed.iter().rev();
        let command = newest_first.find(|line| !line.commands.is_empty())?;
        let is_due = if command.outcome == Outcome::InProgress {
            age_at(command.started_at, now) < RUN_CAP
        } else {
            age_at(command.at, now) < LATE_FOR
        };

        is_due.then_some(command)
    }

    /// Whether a change to `path` at `now` is that of a call which has touched it.
    fn is_a_calls(&self, path: &Path, now: SystemTime) -> bool {
        self.shown_family().is_some_and(|family| {
            let mut touches = family.touches.get(path).into_iter().flatten();
            touches.any(|touch| age_at(touch.ended_at(), now) < LATE_FOR)
        })
    }
}

/// Those of `paths` at which `fs` holds a file. None when they are more than `room` or lie in more
/// than [`FOUND_LIMIT`] folders, which is no edit but a checkout or a build.
fn files_among(paths: &BTreeSet<PathBuf>, room: usize, fs: &impl Fs) -> Vec<PathBuf> {
    let folders: BTreeSet<&Path> = paths.iter().filter_map(|path| path.parent()).collect();
    if folders.len() > FOUND_LIMIT {
        return Vec::new();
    }

    // One more than there is room for tells that there are too many, and lists no folder after it.
    let files: Vec<PathBuf> = folders
        .into_iter()
        .filter_map(|folder| Some((folder, fs.read_dir(folder).ok()?)))
        .flat_map(|(folder, entries)| {
            entries
                .into_iter()
                .filter(|entry| entry.kind == EntryKind::File)
                .map(|entry| folder.join(entry.name))
        })
        .filter(|file| paths.contains(file))
        .take(room + 1)
        .collect();

    if files.len() > room {
        Vec::new()
    } else {
        files
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::io;
    use std::ops::Range;
    use std::slice;

    use agent_filetree::follow::Followed;
    use agent_filetree::tree::{DirEntry, GitStatus};
    use agent_filetree_core::{Activity, Kind, Phase};

    use super::*;
    use crate::app::tests::app;
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs::{self, MemFs, NOW_MS, ROOT};

    fn under_root(path: &str) -> PathBuf {
        Path::new(ROOT).join(path)
    }

    /// A shell call's record at `NOW_MS`.
    fn command(phase: Phase) -> Activity {
        Activity {
            commands: vec!["python3 write.py".into()],
            at: NOW_MS,
            ..test_fs::activity("command", Kind::Shell, phase)
        }
    }

    /// The badge-less touches on `file` once `calls` came and a frame was drawn `after` `NOW_MS`,
    /// then a change to the file; and whether the pane draws for the change. `docs` is gitignored
    /// or not.
    fn lit_by(
        calls: Vec<Activity>,
        file: &str,
        after: Duration,
        is_ignored: bool,
    ) -> (usize, Flow) {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        if is_ignored {
            let ignored = [(PathBuf::from("docs"), GitStatus::Ignored)];
            app.tree.set_git_statuses(ignored.into());
        }
        for followed in [test_fs::shows("ses_a", ROOT), Followed::Activity(calls)] {
            flow_for_event(&mut app, AppEvent::Followed(followed), &fs);
        }

        app.advance(test_fs::now() + after, &fs);

        let changes = Changes {
            paths: [under_root(file)].into(),
            ..Changes::default()
        };
        let flow = flow_for_event(&mut app, AppEvent::Changed(changes), &fs);
        app.advance(test_fs::now() + after, &fs);

        let touches = &app.store.shown().unwrap().touches;
        let on_file = touches.get(&under_root(file)).into_iter().flatten();
        let lit = on_file
            .filter(|touch| touch.call_id == "command" && touch.badge.is_none())
            .count();

        (lit, flow)
    }

    #[test]
    fn a_file_that_changes_while_a_command_runs_is_lit_as_the_commands() {
        let edit = Activity {
            paths: vec![under_root("docs/config.md")],
            at: NOW_MS,
            ..test_fs::activity("edit", Kind::Write, Phase::Succeeded)
        };
        let [running, ended] = [Phase::Started, Phase::Succeeded].map(command);
        let soon = Duration::from_millis(300);
        let later = Duration::from_secs(3);

        for (case, calls, changed, after, is_ignored, expected) in [
            (
                "a running command's",
                vec![running.clone()],
                "docs/config.md",
                later,
                false,
                (1, Flow::Redraw),
            ),
            (
                "one that just ended",
                vec![ended.clone()],
                "docs/config.md",
                soon,
                false,
                (1, Flow::Redraw),
            ),
            (
                "long after it ended",
                vec![ended],
                "docs/config.md",
                later,
                false,
                (0, Flow::Continue),
            ),
            (
                "no command's",
                vec![edit.clone()],
                "docs/config.md",
                soon,
                false,
                (0, Flow::Continue),
            ),
            (
                "another call's edit",
                vec![edit, running.clone()],
                "docs/config.md",
                soon,
                false,
                (0, Flow::Redraw),
            ),
            (
                "gitignored",
                vec![running.clone()],
                "docs/config.md",
                soon,
                true,
                (0, Flow::Redraw),
            ),
            (
                "outside the root",
                vec![running.clone()],
                "/elsewhere/notes.md",
                soon,
                false,
                (0, Flow::Continue),
            ),
            (
                "a folder",
                vec![running.clone()],
                "docs",
                soon,
                false,
                (0, Flow::Redraw),
            ),
            (
                "gone by now",
                vec![running],
                "docs/gone.md",
                soon,
                false,
                (0, Flow::Redraw),
            ),
        ] {
            assert_eq!(
                lit_by(calls, changed, after, is_ignored),
                expected,
                "{case}"
            );
        }
    }

    /// Starts a command, changes `file` on disk, and draws a frame.
    fn change_while_a_command_runs(app: &mut App, file: &str, fs: &MemFs) {
        let running = Followed::Activity(vec![command(Phase::Started)]);
        for followed in [test_fs::shows("ses_a", ROOT), running] {
            flow_for_event(app, AppEvent::Followed(followed), fs);
        }

        let changes = Changes {
            paths: [under_root(file)].into(),
            ..Changes::default()
        };
        flow_for_event(app, AppEvent::Changed(changes), fs);
        app.advance(test_fs::now(), fs);
    }

    #[test]
    fn a_build_lights_the_closed_folder_git_ignores_and_opens_none() {
        let fs = test_fs::fixture_fs();
        for (is_open, front) in [(false, "docs"), (true, "docs/config.md")] {
            let mut app = app();
            app.set_viewport(24);
            let ignored = [(PathBuf::from("docs"), GitStatus::Ignored)];
            app.tree.set_git_statuses(ignored.into());
            if is_open {
                let docs = app.tree.find(&under_root("docs")).unwrap();
                app.tree.expand(docs, &fs).unwrap();
            }

            change_while_a_command_runs(&mut app, "docs/config.md", &fs);

            let family = app.store.shown().unwrap();
            let touched: Vec<&PathBuf> = family.touches.keys().collect();
            assert_eq!(touched, [&under_root(front)]);
            assert!(
                family.feed[0].paths.is_empty(),
                "the feed names no such file"
            );
            let docs = app.tree.find(&under_root("docs")).unwrap();
            assert_eq!(app.tree.node(docs).is_expanded(), is_open);
            assert!(app.is_animating(test_fs::now()));
        }
    }

    #[test]
    fn a_folder_made_since_the_last_git_read_stays_closed_when_a_rule_ignores_it() {
        for (rules, holds) in [
            (".gitignore", "docs/\n"),
            (".git/info/exclude", "docs/\n"),
            // As ruff and pytest leave in their caches, which no other rule names.
            ("docs/.gitignore", "*\n"),
        ] {
            let mut fs = test_fs::fixture_fs();
            fs.files.insert(under_root(rules), holds.into());
            let mut app = app();
            app.set_viewport(24);

            change_while_a_command_runs(&mut app, "docs/config.md", &fs);

            let docs = app.tree.find(&under_root("docs")).unwrap();
            assert!(!app.tree.node(docs).is_expanded(), "{rules}");
            let touched: Vec<&PathBuf> = app.store.shown().unwrap().touches.keys().collect();
            assert_eq!(touched, [&under_root("docs")], "{rules}");
        }
    }

    /// The paths a running command lights once each of `frames` saw its files change, with `docs`
    /// open and each of `ignored` gitignored.
    fn lit_among_ignored(ignored: &[PathBuf], frames: &[Vec<PathBuf>]) -> Vec<PathBuf> {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        let statuses = ignored
            .iter()
            .map(|path| (path.clone(), GitStatus::Ignored));
        app.tree.set_git_statuses(statuses.collect());
        let docs = app.tree.find(&under_root("docs")).unwrap();
        app.tree.expand(docs, &fs).unwrap();
        let running = Followed::Activity(vec![command(Phase::Started)]);
        for followed in [test_fs::shows("ses_a", ROOT), running] {
            flow_for_event(&mut app, AppEvent::Followed(followed), &fs);
        }

        for files in frames {
            let changes = Changes {
                paths: files
                    .iter()
                    .map(|file| Path::new(ROOT).join(file))
                    .collect(),
                ..Changes::default()
            };
            flow_for_event(&mut app, AppEvent::Changed(changes), &fs);
            app.advance(test_fs::now(), &fs);
        }

        let touches = &app.store.shown().unwrap().touches;
        touches.keys().cloned().collect()
    }

    #[test]
    fn a_big_build_in_an_open_ignored_folder_lights_the_folder_and_not_each_file() {
        let docs = [PathBuf::from("docs")];
        let built = |range: Range<usize>| -> Vec<PathBuf> {
            range.map(|n| format!("docs/{n}.o").into()).collect()
        };

        assert_eq!(lit_among_ignored(&docs, &[built(0..200)]).len(), 200);
        assert_eq!(
            lit_among_ignored(&docs, &[built(0..201)]),
            [under_root("docs")]
        );

        // The limit is the command's, however many frames its changes take.
        let lit = lit_among_ignored(&docs, &[built(0..150), built(150..300), built(300..450)]);
        assert_eq!(lit.len(), 151);
        assert!(lit.contains(&under_root("docs")));
    }

    #[test]
    fn a_build_of_many_ignored_files_in_no_ignored_folder_lights_none() {
        let built: Vec<PathBuf> = (0..201).map(|n| format!("{n}.o").into()).collect();

        assert_eq!(lit_among_ignored(&built, slice::from_ref(&built)).len(), 0);
    }

    /// A disk that counts the folders it lists.
    struct CountingFs {
        disk: MemFs,
        listed: Cell<usize>,
    }

    impl Fs for CountingFs {
        fn read_dir(&self, dir: &Path) -> io::Result<Vec<DirEntry>> {
            self.listed.set(self.listed.get() + 1);
            self.disk.read_dir(dir)
        }

        fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
            self.disk.canonicalize(path)
        }

        fn read_to_string(&self, path: &Path) -> io::Result<String> {
            self.disk.read_to_string(path)
        }
    }

    /// How many files a running command lights once `per_folder` files changed in each of `folders`
    /// folders, and how many folders that lists.
    fn lit_and_listed(folders: usize, per_folder: usize) -> (usize, usize) {
        let mut disk = test_fs::fixture_fs();
        let names: Vec<String> = (0..per_folder).map(|n| format!("{n}.txt")).collect();
        let mut changes = Changes::default();
        for folder in (0..folders).map(|n| under_root(&format!("made/{n}"))) {
            changes
                .paths
                .extend(names.iter().map(|name| folder.join(name)));
            let files = names.iter().map(|name| test_fs::file(name, 1, 1));
            disk.dirs.insert(folder, files.collect());
        }
        let mut app = app();
        let running = Followed::Activity(vec![command(Phase::Started)]);
        for followed in [test_fs::shows("ses_a", ROOT), running] {
            flow_for_event(&mut app, AppEvent::Followed(followed), &disk);
        }
        flow_for_event(&mut app, AppEvent::Changed(changes), &disk);

        let fs = CountingFs {
            disk,
            listed: Cell::new(0),
        };
        app.light_on_disk(test_fs::now(), &fs);

        (app.store.shown().unwrap().touches.len(), fs.listed.get())
    }

    #[test]
    fn a_checkouts_worth_of_changed_files_lights_none_and_lists_few_folders() {
        for (folders, per_folder, expected) in [
            (100, 2, (200, 100)),
            // Stops at the first file too many.
            (150, 2, (0, 101)),
            (200, 1, (200, 200)),
            (201, 1, (0, 0)),
        ] {
            assert_eq!(
                lit_and_listed(folders, per_folder),
                expected,
                "{per_folder} files in each of {folders} folders"
            );
        }
    }
}
