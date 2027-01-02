//! Judging what the agent touches by git's ignore rules before a frame decides on it, since the last
//! read of git knows nothing of a folder made after it.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;

use agent_filetree::ignore_rules::IgnoreRules;
use agent_filetree::tree::{Fs, GitStatus};

use super::shimmer::in_root;
use super::{App, Cause};

/// What the rules said since the last read of git, by root-relative path where nothing else is said.
#[derive(Debug, Default)]
pub(super) struct Ignored {
    /// The user's own rules for every repo.
    global: String,
    /// The files that git tracks although a rule names them, by its last read.
    tracked: HashSet<PathBuf>,
    /// What a rule ignores and git's last read does not name.
    presumed: BTreeSet<PathBuf>,
    /// The absolute paths no rule ignores, so that no frame asks again.
    cleared: HashSet<PathBuf>,
}

impl App {
    /// Takes the user's own ignore rules for every repo, as
    /// [`global_rules`](agent_filetree::ignore_rules::global_rules) returns them.
    pub fn set_global_ignore_rules(&mut self, rules: String) {
        self.ignored.global = rules;
    }

    /// Drops what the rules said of the root the tree has left.
    pub(super) fn forget_ignored(&mut self) {
        self.ignored = Ignored {
            global: std::mem::take(&mut self.ignored.global),
            ..Ignored::default()
        };
    }

    /// Marks as ignored what the rules ignore among the paths that a frame may light or open folders
    /// for: all that the shown family touches under the root, what changed on disk and what the
    /// newest prompt named.
    pub(super) fn note_ignored(&mut self, fs: &impl Fs) {
        let touched = self.shown_family().into_iter().flat_map(|family| {
            let touches = in_root(&family.touches, self.root());
            touches.map(|(path, _)| path)
        });
        let prompted = self.prompted.iter().flat_map(|prompted| &prompted.paths);
        let unjudged: Vec<PathBuf> = touched
            .chain(self.on_disk.changed())
            .chain(prompted)
            .filter(|path| !self.ignored.cleared.contains(*path) && !self.tree.is_ignored(path))
            .cloned()
            .collect();
        if unjudged.is_empty() {
            return;
        }

        let tops = self.unnamed_tops(&unjudged, self.tree.git_statuses(), fs);
        if !tops.is_empty() {
            let mut statuses = self.tree.git_statuses().clone();
            self.presume_ignored(tops, &mut statuses);
            self.tree.set_git_statuses(statuses);
            self.refresh_rows(Cause::Agent);
        }
        let cleared = unjudged
            .into_iter()
            .filter(|path| !self.tree.is_ignored(path));
        self.ignored.cleared.extend(cleared);
    }

    /// Adds to `statuses`, which git has just read, what the rules still ignore and it does not name:
    /// what was made while it read, what is in a repo below the root, and a folder whose own rules
    /// ignore all in it. git `tracked` these files although a rule names them.
    pub(super) fn keep_ignored(
        &mut self,
        statuses: &mut HashMap<PathBuf, GitStatus>,
        tracked: HashSet<PathBuf>,
        fs: &impl Fs,
    ) {
        self.ignored.tracked = tracked;
        self.ignored.cleared.clear();

        let presumed = std::mem::take(&mut self.ignored.presumed);
        // A folder whose own rules ignore all in it is found by a path in it, such as its rules. git
        // names each thing in one, and never the folder.
        let named_rules = statuses
            .iter()
            .filter(|&(path, &status)| status == GitStatus::Ignored && path.ends_with(".gitignore"))
            .map(|(path, _)| self.root().join(path));
        let presumed = presumed.iter().map(|top| self.root().join(top));
        let paths: Vec<PathBuf> = presumed
            .flat_map(|top| {
                let own_rules = top.join(".gitignore");
                let own_rules = fs.canonicalize(&own_rules).is_ok().then_some(own_rules);
                [Some(top), own_rules]
            })
            .flatten()
            .chain(named_rules)
            .collect();
        let tops = self.unnamed_tops(&paths, statuses, fs);
        self.presume_ignored(tops, statuses);
    }

    /// The topmost ignored path at or above each of `paths`, relative to the root, less those that
    /// `statuses` has.
    fn unnamed_tops(
        &self,
        paths: &[PathBuf],
        statuses: &HashMap<PathBuf, GitStatus>,
        fs: &impl Fs,
    ) -> BTreeSet<PathBuf> {
        let root = self.tree.root();
        let mut rules = IgnoreRules::new(root, &self.ignored.global, &self.ignored.tracked, fs);

        paths
            .iter()
            .filter_map(|path| {
                let top = rules.top_ignored(path)?;
                Some(top.strip_prefix(root).ok()?.to_path_buf())
            })
            .filter(|top| !statuses.contains_key(top))
            .collect()
    }

    /// Adds `tops` to `statuses`, and keeps them for the next read of git.
    fn presume_ignored(
        &mut self,
        tops: BTreeSet<PathBuf>,
        statuses: &mut HashMap<PathBuf, GitStatus>,
    ) {
        statuses.extend(tops.iter().map(|top| (top.clone(), GitStatus::Ignored)));
        self.ignored.presumed.extend(tops);
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use agent_filetree::git_status::{GitRead, Repo};

    use super::*;
    use crate::app::git::tests::repo_of;
    use crate::app::shimmer::tests::{started_edit_of, touch};
    use crate::app::tests::{app, is_open};
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs::{self, MemFs, NOW_MS, ROOT, fs_ignoring_docs};

    /// Hears a read of git that names nothing as ignored and says that it tracks `tracked` although
    /// a rule names them.
    fn hear_git(app: &mut App, tracked: &[&str], fs: &MemFs) {
        hear_git_ignoring(app, &[], tracked, fs);
    }

    /// Hears a read of git that names `ignored`, and `tracked` as [`hear_git`]'s does.
    fn hear_git_ignoring(app: &mut App, ignored: &[&str], tracked: &[&str], fs: &MemFs) {
        let statuses: Vec<_> = ignored
            .iter()
            .map(|&path| (path, GitStatus::Ignored))
            .collect();
        let repo = Repo {
            since: None,
            tracked_ignored: tracked.iter().map(PathBuf::from).collect(),
            ..repo_of(&statuses, &[])
        };
        let read = GitRead {
            root: PathBuf::from(ROOT),
            repo: Some(repo),
        };
        flow_for_event(app, AppEvent::GitRead(read), fs);
    }

    /// Whether the agent's edit of `docs/config.md` opens `docs`, whose files git ignores by a rule
    /// but `tracked`, before and after git is read once more.
    fn opens_docs(tracked: &[&str]) -> [bool; 2] {
        let fs = fs_ignoring_docs();
        let mut app = app();
        app.set_viewport(20);
        hear_git(&mut app, tracked, &fs);
        touch(&mut app, started_edit_of("docs/config.md", NOW_MS));

        [(); 2].map(|()| {
            app.advance(test_fs::now(), &fs);
            let is_docs_open = is_open(&app, "docs");
            hear_git(&mut app, tracked, &fs);
            is_docs_open
        })
    }

    fn is_docs_ignored(app: &App) -> bool {
        app.tree.is_ignored(&Path::new(ROOT).join("docs"))
    }

    #[test]
    fn a_read_of_git_from_before_a_folder_was_made_leaves_it_ignored() {
        let fs = fs_ignoring_docs();
        let mut app = app();
        touch(&mut app, started_edit_of("docs/config.md", NOW_MS));
        app.advance(test_fs::now(), &fs);

        hear_git(&mut app, &[], &fs);

        assert!(is_docs_ignored(&app));
    }

    #[test]
    fn a_folder_that_ignores_all_in_it_is_ignored_though_git_names_only_what_it_holds() {
        let mut fs = test_fs::fixture_fs();
        fs.files
            .insert(Path::new(ROOT).join("docs/.gitignore"), "*\n".into());
        for (tracked, is_ignored) in [(&[][..], true), (&["docs/config.md"][..], false)] {
            let mut app = app();

            hear_git_ignoring(&mut app, &["docs/.gitignore"], tracked, &fs);

            assert_eq!(is_docs_ignored(&app), is_ignored, "{tracked:?}");
        }
    }

    #[test]
    fn a_folder_that_ignores_all_in_it_stays_ignored_though_git_names_none_of_it() {
        let mut fs = test_fs::fixture_fs();
        fs.files
            .insert(Path::new(ROOT).join("docs/.gitignore"), "*\n".into());
        let mut app = app();
        touch(&mut app, started_edit_of("docs/config.md", NOW_MS));
        app.advance(test_fs::now(), &fs);
        assert!(is_docs_ignored(&app));

        for _ in 0..2 {
            hear_git(&mut app, &[], &fs);
            assert!(is_docs_ignored(&app));
        }
    }

    #[test]
    fn an_ignored_file_is_all_that_reads_of_git_leave_ignored() {
        let mut fs = test_fs::fixture_fs();
        for (file, holds) in [
            (".git/HEAD", ""),
            (".gitignore", "*\n!*/\n"),
            ("README.md", ""),
        ] {
            fs.files.insert(Path::new(ROOT).join(file), holds.into());
        }
        let mut app = app();
        touch(&mut app, started_edit_of("README.md", NOW_MS));
        app.advance(test_fs::now(), &fs);

        hear_git(&mut app, &[], &fs);

        let readme = (PathBuf::from("README.md"), GitStatus::Ignored);
        assert_eq!(*app.tree.git_statuses(), HashMap::from([readme]));
    }

    #[test]
    fn a_call_that_deletes_an_ignored_folder_leaves_its_parent_closed() {
        let root = Path::new(ROOT);
        let mut fs = test_fs::fixture_fs();
        fs.files.insert(root.join(".gitignore"), "core/\n".into());
        fs.dirs.remove(&root.join("crates/core"));
        fs.dirs
            .get_mut(&root.join("crates"))
            .unwrap()
            .retain(|entry| entry.name != "core");
        let mut app = app();
        app.set_viewport(20);
        app.tree.collapse_all();
        hear_git(&mut app, &[], &fs);
        touch(&mut app, started_edit_of("crates/core", NOW_MS));

        let core = (PathBuf::from("crates/core"), GitStatus::Ignored);
        let only_core = HashMap::from([core]);
        for _ in 0..3 {
            app.advance(test_fs::now(), &fs);
            assert!(!is_open(&app, "crates"));

            hear_git(&mut app, &[], &fs);
            assert_eq!(*app.tree.git_statuses(), only_core);
        }
    }

    #[test]
    fn a_tracked_file_opens_its_folder_whatever_the_rules_say() {
        assert_eq!(opens_docs(&["docs/config.md"]), [true, true]);
        assert_eq!(opens_docs(&["docs/other.md"]), [false, false]);
    }

    #[test]
    fn a_rule_that_goes_gives_its_folder_back_at_the_next_read_of_git() {
        let mut app = app();
        app.set_viewport(20);
        touch(&mut app, started_edit_of("docs/config.md", NOW_MS));
        app.advance(test_fs::now(), &fs_ignoring_docs());
        assert!(!is_open(&app, "docs"));

        let fs = test_fs::fixture_fs();
        hear_git(&mut app, &[], &fs);
        app.advance(test_fs::now(), &fs);

        assert!(is_open(&app, "docs"));
    }
}
