//! Which files the agent's edit tools wrote outside the session's project, which lines the feed
//! shows, and which of them name such a file.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::io;
use std::path::{Path, PathBuf};

use agent_filetree::shell::normalize;
use agent_filetree::tree::Fs;
use agent_filetree::watch::{common_dir, git_dir};
use agent_filetree_core::{Activity, FeedLine, Kind, Phase};

use super::{ActivitySection, App};

/// Which of the shown family's lines the feed shows, by their kind and by whether they edit only
/// files outside its project, and which it marks as outside edits.
#[derive(Debug, Clone, Copy)]
pub struct FeedFilter<'a> {
    /// The kinds of call the feed shows.
    pub(crate) activity: &'a ActivitySection,
    /// The paths outside its project the family's edits named, as their feed lines hold them
    /// and whatever became of the edits; `None` for a family never followed.
    pub(crate) outside: Option<&'a BTreeSet<PathBuf>>,
    /// Whether edits that name only outside files are hidden.
    pub(crate) hides_outside: bool,
}

impl FeedFilter<'_> {
    /// Whether `line` is an edit call that names a path outside the project.
    pub fn marks(self, line: &FeedLine) -> bool {
        is_edit(line.kind, &line.commands) && line.paths.iter().any(|path| self.is_outside(path))
    }

    /// The lines of a family's `feed` that the feed shows, oldest first, each with its index in
    /// the whole feed.
    pub fn shown_lines(
        self,
        feed: &VecDeque<FeedLine>,
    ) -> impl Iterator<Item = (usize, &FeedLine)> {
        feed.iter()
            .enumerate()
            .filter(move |(_, line)| self.shows(line))
    }

    /// How many lines of `feed` are hidden as outside edits, leaving out those `[activity] kinds`
    /// already hides.
    pub fn hidden_edits(self, feed: &VecDeque<FeedLine>) -> usize {
        feed.iter()
            .filter(|line| self.shows_kind(line) && self.hides_edit(line))
            .count()
    }

    /// Whether the feed shows `line`: `[activity] kinds` shows it, and it is not a hidden outside
    /// edit.
    fn shows(self, line: &FeedLine) -> bool {
        self.shows_kind(line) && !self.hides_edit(line)
    }

    fn shows_kind(self, line: &FeedLine) -> bool {
        self.activity.shows(line)
    }

    /// Whether outside edits are hidden and `line` is one that names no other path.
    fn hides_edit(self, line: &FeedLine) -> bool {
        self.hides_outside
            && self.marks(line)
            && line.paths.iter().all(|path| self.is_outside(path))
    }

    fn is_outside(self, path: &Path) -> bool {
        self.outside.is_some_and(|outside| outside.contains(path))
    }
}

/// Whether a call is an edit tool's. A shell call's proven write is a `Kind::Write` too, told
/// apart by its commands.
fn is_edit(kind: Kind, commands: &[String]) -> bool {
    kind == Kind::Write && commands.is_empty()
}

/// Session families' edits outside their projects, by root session id. Unlike the core's `Store`,
/// it never evicts a family, because one that came back would show its notice again.
#[derive(Debug, Default)]
pub(super) struct OutsideWrites {
    families: HashMap<String, FamilyRecord>,
}

#[derive(Debug)]
struct FamilyRecord {
    /// The git worktree holding the session's first directory, or that directory outside git,
    /// then each other worktree of `repository` the session moved to.
    projects: Vec<PathBuf>,
    /// The git folder the worktrees in `projects` share; `None` outside git.
    repository: Option<PathBuf>,
    /// Each path outside `projects` an edit call named, as its feed line holds it.
    named: BTreeSet<PathBuf>,
    /// The realpath of each file outside `projects` an edit wrote, and when one last did, in
    /// epoch milliseconds.
    written: BTreeMap<PathBuf, u64>,
    /// Whether the footer has said the family wrote outside.
    is_announced: bool,
}

impl FamilyRecord {
    fn new(directory: &Path, fs: &impl Fs) -> Self {
        Self {
            projects: vec![project_of(directory, fs).to_path_buf()],
            repository: repository_of(directory, fs),
            named: BTreeSet::new(),
            written: BTreeMap::new(),
            is_announced: false,
        }
    }

    fn is_inside(&self, real: &Path) -> bool {
        self.projects
            .iter()
            .any(|project| real.starts_with(project))
    }

    /// Adds the worktree holding `directory` to the project when it is one of `repository`'s.
    /// Its earlier edits stop being outside, as they are when a history that loads after the
    /// move records them.
    fn join(&mut self, directory: &Path, fs: &impl Fs) {
        if self.is_inside(directory)
            || self.repository.is_none()
            || self.repository != repository_of(directory, fs)
        {
            return;
        }

        let project = project_of(directory, fs);
        self.written.retain(|real, _| !real.starts_with(project));
        self.named
            .retain(|path| !realpath(path, fs).starts_with(project));
        self.projects.push(project.to_path_buf());
    }
}

impl OutsideWrites {
    /// Starts a record for the family of `root`, whose session runs in `directory`. A known
    /// family keeps its project when its session changes directory, and gains the worktree
    /// holding `directory` when it is one of the same repository. `directory` is canonical,
    /// because edits are compared with it as realpaths.
    pub(super) fn follow(&mut self, root: &str, directory: &Path, fs: &impl Fs) {
        if let Some(family) = self.families.get_mut(root) {
            family.join(directory, fs);
            return;
        }

        self.families
            .insert(root.to_owned(), FamilyRecord::new(directory, fs));
    }

    /// Records the paths `batch`'s edit calls name outside their family's project. A family
    /// never followed has no project, so its calls are skipped.
    // ponytail: at least one realpath per path an edit names, on the loop, and again for up to
    // 2,000 calls each time a family's history reloads (a session switch, a reconnect); resolve
    // them in `follow::forward`'s `spawn_blocking` if that ever hitches.
    pub(super) fn record(&mut self, batch: &[Activity], fs: &impl Fs) {
        let edits = batch
            .iter()
            .filter(|activity| is_edit(activity.kind, &activity.commands));
        for edit in edits {
            let Some(family) = self.families.get_mut(&edit.root_session_id) else {
                continue;
            };

            for path in &edit.paths {
                let real = realpath(path, fs);
                if family.is_inside(&real) {
                    continue;
                }

                family.named.insert(path.clone());
                if edit.phase == Phase::Succeeded {
                    let written_at = family.written.entry(real).or_default();
                    *written_at = (*written_at).max(edit.at);
                }
            }
        }
    }

    /// Whether to say the family of `root` wrote outside: true only the first time it has a
    /// written file.
    pub(super) fn announce(&mut self, root: &str) -> bool {
        let Some(family) = self.families.get_mut(root) else {
            return false;
        };
        if family.is_announced || family.written.is_empty() {
            return false;
        }

        family.is_announced = true;
        true
    }

    /// The realpaths of the files outside its project that the family of `root` wrote, newest
    /// first.
    pub(super) fn written(&self, root: &str) -> Vec<&Path> {
        let mut written: Vec<(&PathBuf, &u64)> = self
            .families
            .get(root)
            .into_iter()
            .flat_map(|family| &family.written)
            .collect();
        written.sort_by_key(|&(_, at)| Reverse(at));

        written
            .into_iter()
            .map(|(path, _)| path.as_path())
            .collect()
    }
}

/// The git worktree holding `directory`, or `directory` itself outside git. A worktree's `.git`
/// can be a file, so any `.git` that resolves marks one. Never asks git, which would block the UI
/// loop this runs on.
pub(super) fn project_of<'a>(directory: &'a Path, fs: &impl Fs) -> &'a Path {
    directory
        .ancestors()
        .find(|dir| fs.canonicalize(&dir.join(".git")).is_ok())
        .unwrap_or(directory)
}

/// The git folder shared by every worktree of the repository holding `directory`; `None` outside
/// git.
fn repository_of(directory: &Path, fs: &impl Fs) -> Option<PathBuf> {
    common_dir(&git_dir(directory, fs)?, fs)
}

/// The realpath of a path an edit named, its `..`s folded first.
fn realpath(path: &Path, fs: &impl Fs) -> PathBuf {
    realpath_deep(&normalize(path), |path| fs.canonicalize(path))
}

/// The realpath of `path`'s deepest existing ancestor, with the missing rest rejoined.
fn realpath_deep(path: &Path, realpath: impl Fn(&Path) -> io::Result<PathBuf> + Copy) -> PathBuf {
    if let Ok(real) = realpath(path) {
        return real;
    }
    // ponytail: a dangling symlink is not followed; resolve its target via readlink if that matters.
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => realpath_deep(parent, realpath).join(name),
        _ => path.to_path_buf(),
    }
}

impl App {
    /// Which of the shown family's lines the feed shows and marks.
    pub fn feed_filter(&self) -> FeedFilter<'_> {
        FeedFilter {
            activity: &self.sections.activity,
            outside: self.outside_record().map(|family| &family.named),
            hides_outside: self.feed.is_outside_hidden(),
        }
    }

    /// How many files outside its project the shown family's edits wrote.
    pub fn outside_writes(&self) -> usize {
        self.outside_record()
            .map_or(0, |family| family.written.len())
    }

    fn outside_record(&self) -> Option<&FamilyRecord> {
        self.outside.families.get(self.store.shown_root()?)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;

    use agent_filetree::follow::Followed;
    use agent_filetree_core::WriteKind;

    use super::*;
    use crate::app::tests::{app, feed as press};
    use crate::app::{AppEvent, Notice, flow_for_event};
    use crate::test_fs::{self, MemFs, ROOT};

    const OUTSIDE: &str = "/elsewhere/notes.md";

    pub(in crate::app) fn edit(call_id: &str, path: impl Into<PathBuf>, phase: Phase) -> Activity {
        Activity {
            paths: vec![path.into()],
            ..test_fs::activity(call_id, Kind::Write, phase)
        }
    }

    fn show(app: &mut App, session: &str, directory: impl Into<PathBuf>, fs: &MemFs) {
        let followed = test_fs::shows(session, directory);
        flow_for_event(app, AppEvent::Followed(followed), fs);
    }

    pub(in crate::app) fn fold(app: &mut App, activity: Activity, fs: &MemFs) {
        let followed = Followed::Activity(vec![activity]);
        flow_for_event(app, AppEvent::Followed(followed), fs);
    }

    /// An app showing `ses_a`, which runs in `directory`.
    pub(in crate::app) fn app_in(directory: impl Into<PathBuf>, fs: &MemFs) -> App {
        let mut app = app();
        show(&mut app, "ses_a", directory, fs);
        app
    }

    /// The fixture's listings, with `links` added.
    fn linked_fs<const N: usize>(links: [(PathBuf, Option<PathBuf>); N]) -> MemFs {
        let mut fs = test_fs::fixture_fs();
        fs.links.extend(links);
        fs
    }

    #[test]
    fn only_an_edit_that_wrote_outside_the_project_counts() {
        let fs = test_fs::fixture_fs();
        let inside = Path::new(ROOT).join("README.md");
        let shell = Activity {
            commands: vec!["touch /elsewhere/notes.md".into()],
            ..edit("1", OUTSIDE, Phase::Succeeded)
        };
        let subagent = Activity {
            session_id: "ses_child".into(),
            ..edit("1", OUTSIDE, Phase::Succeeded)
        };
        let read = Activity {
            kind: Kind::Read,
            ..edit("1", OUTSIDE, Phase::Succeeded)
        };

        for (case, activity, count) in [
            ("outside", edit("1", OUTSIDE, Phase::Succeeded), 1),
            ("a subagent's", subagent, 1),
            (
                "a sibling sharing the project's prefix",
                edit("1", format!("{ROOT}-old/a.rs"), Phase::Succeeded),
                1,
            ),
            ("inside", edit("1", inside, Phase::Succeeded), 0),
            ("a shell call's proven write", shell, 0),
            ("a read", read, 0),
            ("running", edit("1", OUTSIDE, Phase::Started), 0),
            ("failed", edit("1", OUTSIDE, Phase::Failed), 0),
            ("denied", edit("1", OUTSIDE, Phase::Denied), 0),
        ] {
            let mut app = app_in(ROOT, &fs);

            fold(&mut app, activity, &fs);

            assert_eq!(app.outside_writes(), count, "{case}");
        }
    }

    #[test]
    fn the_filter_marks_edits_that_name_an_outside_path_and_hides_those_that_name_no_other() {
        let climbing = Path::new(ROOT).join("../outside.txt");
        let fs = linked_fs([(climbing.clone(), Some("/work/outside.txt".into()))]);
        let inside = Path::new(ROOT).join("README.md");
        let patch = Activity {
            paths: vec![inside.clone(), OUTSIDE.into()],
            ..edit("1", OUTSIDE, Phase::Succeeded)
        };
        let shell = Activity {
            commands: vec!["touch /elsewhere/notes.md".into()],
            ..edit("1", OUTSIDE, Phase::Succeeded)
        };
        let read = Activity {
            kind: Kind::Read,
            ..edit("1", OUTSIDE, Phase::Succeeded)
        };

        for (case, activity, marked, shown) in [
            ("outside", edit("1", OUTSIDE, Phase::Succeeded), true, false),
            ("running", edit("1", OUTSIDE, Phase::Started), true, false),
            ("denied", edit("1", OUTSIDE, Phase::Denied), true, false),
            (
                "spelled with `..`",
                edit("1", climbing, Phase::Succeeded),
                true,
                false,
            ),
            ("inside too", patch, true, true),
            ("inside", edit("1", inside, Phase::Succeeded), false, true),
            ("a shell call's proven write", shell, false, true),
            ("a read", read, false, true),
        ] {
            let mut app = app_in(ROOT, &fs);
            // Records the path whatever the case's own call is.
            fold(&mut app, edit("0", OUTSIDE, Phase::Succeeded), &fs);
            fold(&mut app, activity, &fs);

            let line = app.store.shown().unwrap().feed.back().unwrap();
            let showing = app.feed_filter();
            let hiding = FeedFilter {
                hides_outside: true,
                ..showing
            };
            let reads = ActivitySection {
                kinds: vec![Kind::Read],
            };
            let listing_reads = FeedFilter {
                activity: &reads,
                ..showing
            };

            assert_eq!(showing.marks(line), marked, "{case}");
            assert!(showing.shows(line), "{case}");
            assert_eq!(hiding.shows(line), shown, "{case}");
            assert_eq!(listing_reads.marks(line), marked, "{case}");
            assert_eq!(listing_reads.shows(line), case == "a read", "{case}");
        }
    }

    #[test]
    fn hidden_edits_counts_only_edits_of_a_listed_kind() {
        let fs = test_fs::fixture_fs();
        let mut app = app_in(ROOT, &fs);
        fold(&mut app, edit("1", OUTSIDE, Phase::Succeeded), &fs);
        let read = test_fs::activity("2", Kind::Read, Phase::Succeeded);
        fold(&mut app, read, &fs);
        let feed = &app.store.shown().unwrap().feed;

        for (kind, count) in [(Kind::Write, 1), (Kind::Read, 0)] {
            let section = ActivitySection { kinds: vec![kind] };
            let filter = FeedFilter {
                hides_outside: true,
                activity: &section,
                ..app.feed_filter()
            };

            assert_eq!(filter.hidden_edits(feed), count, "{kind:?}");
        }
    }

    #[test]
    fn a_file_written_twice_counts_once() {
        let fs = test_fs::fixture_fs();
        let mut app = app_in(ROOT, &fs);

        fold(&mut app, edit("1", OUTSIDE, Phase::Succeeded), &fs);
        fold(&mut app, edit("2", OUTSIDE, Phase::Succeeded), &fs);

        assert_eq!(app.outside_writes(), 1);
    }

    #[test]
    fn two_spellings_of_a_file_count_once() {
        let real = "/work/outside.txt";
        for (case, spelled) in [
            ("a `..`", format!("{ROOT}/../outside.txt")),
            ("a symlink", "/alias/outside.txt".into()),
        ] {
            let fs = linked_fs([(PathBuf::from(&spelled), Some(real.into()))]);
            let mut app = app_in(ROOT, &fs);

            fold(&mut app, edit("1", spelled, Phase::Succeeded), &fs);
            fold(&mut app, edit("2", real, Phase::Succeeded), &fs);

            assert_eq!(app.outside_writes(), 1, "{case}");
        }
    }

    #[test]
    fn an_edit_that_climbs_out_through_a_missing_folder_counts() {
        let climb = Path::new(ROOT).join("newdir/../..");
        let gone = climb.join("gone.txt");
        let fs = linked_fs([(climb, None), (gone.clone(), None)]);
        let mut app = app_in(ROOT, &fs);

        fold(&mut app, edit("1", gone, Phase::Succeeded), &fs);

        assert_eq!(app.outside_writes(), 1);
    }

    #[test]
    fn a_later_refusal_keeps_a_written_file_counted() {
        let fs = test_fs::fixture_fs();
        let mut app = app_in(ROOT, &fs);

        fold(&mut app, edit("1", OUTSIDE, Phase::Succeeded), &fs);
        fold(&mut app, edit("2", OUTSIDE, Phase::Denied), &fs);

        assert_eq!(app.outside_writes(), 1);
    }

    #[test]
    fn a_move_out_of_the_project_counts_its_destination() {
        let fs = test_fs::fixture_fs();
        let mut app = app_in(ROOT, &fs);

        fold(
            &mut app,
            Activity {
                write_kind: Some(WriteKind::Moved),
                paths: vec![Path::new(ROOT).join("README.md"), OUTSIDE.into()],
                ..test_fs::activity("1", Kind::Write, Phase::Succeeded)
            },
            &fs,
        );

        assert_eq!(app.outside_writes(), 1);
    }

    #[test]
    fn a_new_file_under_a_symlink_to_the_project_is_inside() {
        let fs = linked_fs([
            ("/alias".into(), Some(ROOT.into())),
            ("/alias/new.rs".into(), None),
        ]);
        let mut app = app_in(ROOT, &fs);

        fold(&mut app, edit("1", "/alias/new.rs", Phase::Succeeded), &fs);

        assert_eq!(app.outside_writes(), 0);
    }

    #[test]
    fn a_link_in_the_project_that_leads_out_is_outside() {
        let fs = test_fs::fixture_fs();
        let mut app = app_in(ROOT, &fs);
        let link = Path::new(ROOT).join("link-out");

        fold(&mut app, edit("1", link, Phase::Succeeded), &fs);

        assert_eq!(app.outside_writes(), 1);
    }

    #[test]
    fn a_session_in_a_subfolder_takes_the_repo_as_its_project() {
        let crates = Path::new(ROOT).join("crates");
        let fs = linked_fs([(crates.join(".git"), None)]);
        let mut app = app_in(crates, &fs);

        let readme = Path::new(ROOT).join("README.md");
        fold(&mut app, edit("1", readme, Phase::Succeeded), &fs);
        assert_eq!(app.outside_writes(), 0);

        fold(&mut app, edit("2", OUTSIDE, Phase::Succeeded), &fs);
        assert_eq!(app.outside_writes(), 1);
    }

    #[test]
    fn outside_git_the_sessions_directory_is_its_project() {
        let fs = linked_fs([
            (Path::new(ROOT).join(".git"), None),
            ("/work/.git".into(), None),
            ("/.git".into(), None),
        ]);
        let mut app = app_in(ROOT, &fs);

        let inside = Path::new(ROOT).join("README.md");
        fold(&mut app, edit("1", inside, Phase::Succeeded), &fs);
        assert_eq!(app.outside_writes(), 0);

        fold(&mut app, edit("2", "/work/a.rs", Phase::Succeeded), &fs);
        assert_eq!(app.outside_writes(), 1);
    }

    #[test]
    fn a_session_that_changes_directory_keeps_its_project() {
        let fs = test_fs::fixture_fs();
        let mut app = app_in(ROOT, &fs);

        show(&mut app, "ses_a", "/work/other", &fs);
        fold(
            &mut app,
            edit("1", "/work/other/a.rs", Phase::Succeeded),
            &fs,
        );

        assert_eq!(app.outside_writes(), 1);
    }

    /// The fixture's listings, with `/work/other` a linked worktree of the repository at `ROOT`.
    pub(in crate::app) fn worktrees_fs() -> MemFs {
        let repository = Path::new(ROOT).join(".git");
        let git_dir = repository.join("worktrees/other");
        let mut fs = linked_fs([
            (git_dir.join("../.."), Some(repository)),
            ("/work/other/src/.git".into(), None),
        ]);
        fs.files.extend([
            (
                "/work/other/.git".into(),
                format!("gitdir: {}\n", git_dir.display()),
            ),
            (git_dir.join("commondir"), "../..\n".into()),
        ]);
        fs
    }

    #[test]
    fn another_worktree_of_the_repository_joins_the_project() {
        let fs = worktrees_fs();
        let mut app = app_in(ROOT, &fs);
        show(&mut app, "ses_a", "/work/other/src", &fs);

        let readme = Path::new(ROOT).join("README.md");
        for (path, count) in [
            (readme, 0),
            ("/work/other/a.rs".into(), 0),
            (OUTSIDE.into(), 1),
        ] {
            fold(&mut app, edit("1", &path, Phase::Succeeded), &fs);
            assert_eq!(app.outside_writes(), count, "{}", path.display());
        }
    }

    #[test]
    fn a_worktree_that_joins_takes_its_earlier_edits_with_it() {
        let fs = worktrees_fs();
        let mut app = app_in(ROOT, &fs);
        let is_marked = |app: &App| {
            let line = app.store.shown().unwrap().feed.back().unwrap();
            app.feed_filter().marks(line)
        };

        fold(
            &mut app,
            edit("1", "/work/other/a.rs", Phase::Succeeded),
            &fs,
        );
        assert_eq!(app.outside_writes(), 1);
        assert!(is_marked(&app));

        show(&mut app, "ses_a", "/work/other", &fs);
        assert_eq!(app.outside_writes(), 0);
        assert!(!is_marked(&app));
    }

    #[test]
    fn outside_git_another_folder_never_joins() {
        let fs = linked_fs([
            (Path::new(ROOT).join(".git"), None),
            ("/work/other/.git".into(), None),
            ("/work/.git".into(), None),
            ("/.git".into(), None),
        ]);
        let mut app = app_in(ROOT, &fs);

        show(&mut app, "ses_a", "/work/other", &fs);
        fold(
            &mut app,
            edit("1", "/work/other/a.rs", Phase::Succeeded),
            &fs,
        );

        assert_eq!(app.outside_writes(), 1);
    }

    #[test]
    fn a_worktree_that_joins_brings_no_second_notice() {
        let fs = worktrees_fs();
        let mut app = app_in(ROOT, &fs);
        fold(
            &mut app,
            edit("1", "/work/other/a.rs", Phase::Succeeded),
            &fs,
        );
        press(&mut app, "j", &fs);

        show(&mut app, "ses_a", "/work/other", &fs);
        fold(&mut app, edit("2", OUTSIDE, Phase::Succeeded), &fs);

        assert_eq!(app.outside_writes(), 1);
        assert_eq!(app.notice(), None);
    }

    #[test]
    fn a_worktree_that_joins_keeps_the_feeds_cursor_on_its_call() {
        let fs = worktrees_fs();
        let mut app = app_in(ROOT, &fs);
        fold(
            &mut app,
            edit("hidden", "/work/other/a.rs", Phase::Succeeded),
            &fs,
        );
        for call_id in ["older", "newer"] {
            let read = test_fs::activity(call_id, Kind::Read, Phase::Succeeded);
            fold(&mut app, read, &fs);
        }
        // Following a session into the shown root leaves the feed its keys.
        assert!(app.re_root(Path::new("/work/other"), None, &fs));
        press(&mut app, "<C-w>jO<Space>", &fs);
        assert_eq!(app.inspected().unwrap().call_id, "newer");

        show(&mut app, "ses_a", "/work/other", &fs);

        assert_eq!(app.inspected().unwrap().call_id, "newer");
    }

    #[test]
    fn re_rooting_the_tree_changes_no_count() {
        let fs = test_fs::fixture_fs();
        let mut app = app_in(ROOT, &fs);
        fold(
            &mut app,
            edit("1", "/work/other/a.rs", Phase::Succeeded),
            &fs,
        );

        press(&mut app, "-", &fs);
        assert_eq!(app.root(), Path::new("/work"));
        assert_eq!(app.outside_writes(), 1);

        fold(
            &mut app,
            edit("2", "/work/other/b.rs", Phase::Succeeded),
            &fs,
        );
        assert_eq!(app.outside_writes(), 2);
    }

    #[test]
    fn the_first_write_shows_a_notice_until_the_next_key() {
        let fs = test_fs::fixture_fs();
        let mut app = app_in(ROOT, &fs);
        fold(&mut app, edit("1", OUTSIDE, Phase::Started), &fs);
        assert_eq!(app.notice(), None);

        fold(&mut app, edit("1", OUTSIDE, Phase::Succeeded), &fs);
        assert_eq!(app.notice(), Some(Notice::WroteOutside));

        press(&mut app, "j", &fs);
        assert_eq!(app.notice(), None);
    }

    #[test]
    fn a_family_shows_the_notice_once() {
        let fs = test_fs::fixture_fs();
        let mut app = app_in(ROOT, &fs);
        fold(&mut app, edit("1", OUTSIDE, Phase::Succeeded), &fs);
        press(&mut app, "j", &fs);

        fold(
            &mut app,
            edit("2", "/elsewhere/b.md", Phase::Succeeded),
            &fs,
        );
        assert_eq!(app.notice(), None);

        show(&mut app, "ses_b", ROOT, &fs);
        assert_eq!(app.outside_writes(), 0);
        show(&mut app, "ses_a", ROOT, &fs);
        // Following a session again loads its history again.
        fold(&mut app, edit("1", OUTSIDE, Phase::Succeeded), &fs);

        assert_eq!(app.outside_writes(), 2);
        assert_eq!(app.notice(), None);
    }

    #[test]
    fn written_files_come_newest_first() {
        let fs = test_fs::fixture_fs();
        let mut outside = OutsideWrites::default();
        outside.follow("ses_a", Path::new(ROOT), &fs);
        let at = |path: &str, phase, at| Activity {
            at,
            ..edit("1", path, phase)
        };

        outside.record(
            &[
                at("/elsewhere/a", Phase::Succeeded, 30),
                at("/elsewhere/b", Phase::Succeeded, 20),
                at("/elsewhere/refused", Phase::Denied, 50),
                at("/elsewhere/c", Phase::Succeeded, 40),
                // An older record arriving late.
                at("/elsewhere/a", Phase::Succeeded, 10),
            ],
            &fs,
        );

        assert_eq!(
            outside.written("ses_a"),
            ["/elsewhere/c", "/elsewhere/a", "/elsewhere/b"].map(Path::new)
        );
    }

    fn tempdir() -> (tempfile::TempDir, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let dir = fs::canonicalize(temp.path()).unwrap();
        (temp, dir)
    }

    #[test]
    fn realpath_deep_gives_an_existing_paths_realpath() {
        let (_temp, dir) = tempdir();
        fs::create_dir(dir.join("src")).unwrap();
        assert_eq!(
            realpath_deep(&dir.join("src"), |path| fs::canonicalize(path)),
            dir.join("src")
        );
    }

    #[test]
    fn realpath_deep_keeps_a_new_file_under_its_real_parent() {
        let (_temp, dir) = tempdir();
        fs::create_dir(dir.join("src")).unwrap();
        assert_eq!(
            realpath_deep(&dir.join("src/new.txt"), |path| fs::canonicalize(path)),
            dir.join("src/new.txt")
        );
    }

    #[test]
    fn realpath_deep_keeps_new_nested_directories() {
        let (_temp, dir) = tempdir();
        fs::create_dir(dir.join("src")).unwrap();
        assert_eq!(
            realpath_deep(&dir.join("src/a/b/c.txt"), |path| fs::canonicalize(path)),
            dir.join("src/a/b/c.txt")
        );
    }

    #[test]
    fn realpath_deep_follows_a_symlinked_ancestor_of_a_new_file() {
        let (_temp, dir) = tempdir();
        fs::create_dir_all(dir.join("src/secret")).unwrap();
        symlink(dir.join("src/secret"), dir.join("alias")).unwrap();
        assert_eq!(
            realpath_deep(&dir.join("alias/new.txt"), |path| fs::canonicalize(path)),
            dir.join("src/secret/new.txt")
        );
    }

    #[test]
    fn realpath_deep_resolves_a_symlinked_parent_of_the_root() {
        let (_temp, dir) = tempdir();
        fs::create_dir_all(dir.join("real/root")).unwrap();
        symlink(dir.join("real"), dir.join("link")).unwrap();
        assert_eq!(
            realpath_deep(&dir.join("link/root/new.txt"), |path| fs::canonicalize(
                path
            )),
            dir.join("real/root/new.txt")
        );
    }
}
