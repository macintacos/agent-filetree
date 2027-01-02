//! Where the shown session's agent works, and rooting the tree there while the agent moves it.

use std::collections::hash_map::Entry;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use agent_filetree::keymap::Action;
use agent_filetree::tree::{Fs, Row};
use agent_filetree_core::{Activity, Phase};

use super::{App, Cause, Flow, LeftAt, Notice, RepoView, Selection};

const FOLLOW_AGENT: Action = Action {
    name: "follow_agent",
    default_keys: &["_"],
    description: "follow the agent's directory, or stop",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&FOLLOW_AGENT];

/// Performs `action` when it is this module's: takes the tree to the agent's directory and
/// follows it from there, or stops following and leaves the tree. Does nothing while no session
/// shows.
pub(super) fn perform(app: &mut App, action: &Action, fs: &impl Fs) -> Option<Flow> {
    if action != &FOLLOW_AGENT {
        return None;
    }
    let Some(agent) = &mut app.agent_directory else {
        return Some(Flow::Continue);
    };
    agent.is_followed = !agent.is_followed;
    let is_followed = agent.is_followed;

    if is_followed {
        app.root_at_agent(fs);
        app.give_to_agent();
    }
    app.notice = Some(Notice::FollowAgent(is_followed));

    Some(Flow::Redraw)
}

/// Where the shown family's root session works.
#[derive(Debug)]
pub(super) struct AgentDirectory {
    /// The root session's id.
    root: String,
    /// The directory its Focus named, which tells a repeated Focus from a move.
    session_directory: PathBuf,
    /// Where it works now, canonical.
    current: PathBuf,
    /// When the Focus, or the newest record since, showed where it works, in epoch milliseconds.
    /// An older record shows nothing.
    shown_at: u64,
    /// The root session's calls since its last turn end, by call id.
    calls: HashMap<String, Call>,
    /// Whether the tree has yet to go to `current`.
    is_due: bool,
    /// Whether the tree goes where the agent goes, until the user picks a root of their own.
    is_followed: bool,
    /// The folders that were open under the roots the tree left.
    folds: BTreeSet<PathBuf>,
}

/// A call of the root session.
#[derive(Debug)]
struct Call {
    /// Where it was first heard.
    first_location: PathBuf,
    /// When it was first heard, in epoch milliseconds.
    at: u64,
    has_ended: bool,
}

impl AgentDirectory {
    fn new(root: &str, directory: &Path, shown_at: u64) -> Self {
        Self {
            root: root.to_owned(),
            session_directory: directory.to_path_buf(),
            current: directory.to_path_buf(),
            shown_at,
            calls: HashMap::new(),
            is_due: false,
            is_followed: true,
            folds: BTreeSet::new(),
        }
    }

    /// Hears a record of the root session's calls. Returns the directory it shows the agent
    /// working in, `None` when it shows none.
    fn hear<'a>(&mut self, activity: &'a Activity) -> Option<&'a Path> {
        if activity.root_session_id != self.root || activity.session_id != self.root {
            return None;
        }
        let is_end = activity.phase != Phase::Started;

        // A call that ran beside a `cd` can end after it and still name the old directory, so a
        // call's end counts only when it is somewhere else than its start. Only its first end
        // record says where it ended; the rest can name where git ran.
        let is_shown = match self.calls.entry(activity.call_id.clone()) {
            Entry::Occupied(mut call) => {
                let call = call.get_mut();
                let had_ended = std::mem::replace(&mut call.has_ended, is_end);
                !had_ended && call.first_location != activity.location
            }
            Entry::Vacant(call) => {
                call.insert(Call {
                    first_location: activity.location.clone(),
                    at: activity.at,
                    has_ended: is_end,
                });
                !activity.commands.is_empty()
            }
        };
        if !is_shown || activity.at < self.shown_at {
            return None;
        }

        self.shown_at = activity.at;
        Some(&activity.location)
    }
}

impl App {
    /// Where the shown session's agent works; `None` while no session shows.
    pub(super) fn agent_directory(&self) -> Option<&Path> {
        self.agent_directory
            .as_ref()
            .map(|agent| agent.current.as_path())
    }

    /// Records that the family of `root`, whose session runs in `directory`, shows since `at`, in
    /// epoch milliseconds. Returns whether the tree goes there: the family is new, or its
    /// directory is and the tree follows.
    pub(super) fn show_agent(&mut self, root: &str, directory: &Path, at: u64) -> bool {
        match &mut self.agent_directory {
            Some(agent) if agent.root == root => {
                if agent.session_directory == directory {
                    return false;
                }
                agent.session_directory = directory.to_path_buf();
                agent.current = directory.to_path_buf();
                agent.is_due = false;

                agent.is_followed
            }
            agent => {
                *agent = Some(AgentDirectory::new(root, directory, at));

                true
            }
        }
    }

    /// Notes where `activity` shows the agent working: a new directory joins the project when it
    /// is in another worktree of the repository, and the tree is due to go there.
    pub(super) fn note_agent_directory(&mut self, activity: &Activity, fs: &impl Fs) {
        let Some(agent) = &mut self.agent_directory else {
            return;
        };
        let Some(location) = agent.hear(activity) else {
            return;
        };
        if location == agent.current {
            return;
        }
        // A folder deleted since does not resolve.
        let Ok(directory) = fs.canonicalize(location) else {
            return;
        };
        if directory == agent.current {
            return;
        }

        self.outside.follow(&agent.root, &directory, fs);
        agent.current = directory;
        agent.is_due = true;
    }

    /// Forgets the calls of the family of `root` that started by `at`, when its turn ended.
    pub(super) fn forget_agent_calls(&mut self, root: &str, at: u64) {
        if let Some(agent) = &mut self.agent_directory
            && agent.root == root
        {
            agent.calls.retain(|_, call| call.at > at);
        }
    }

    /// How long until the tree goes to the agent's directory, zero when it goes now; `None` while
    /// no move is due, the tree or the root is the user's, or something they opened holds the tree.
    pub(super) fn next_agent_move(&self, now: SystemTime) -> Option<Duration> {
        let is_due = self
            .agent_directory
            .as_ref()
            .is_some_and(|agent| agent.is_followed && agent.is_due);

        self.agent_turn_in(now)
            .filter(|_| is_due && !self.is_tree_held())
    }

    /// Roots the tree at the agent's directory once a move there is due and the tree is the
    /// agent's to move. Returns whether it re-rooted.
    pub fn make_agent_move(&mut self, now: SystemTime, fs: &impl Fs) -> bool {
        self.next_agent_move(now) == Some(Duration::ZERO) && self.root_at_agent(fs)
    }

    /// Roots the tree at the agent's directory, keeping the open folders, where the user left the
    /// cursor and, within a worktree, the branch. Returns whether it re-rooted.
    fn root_at_agent(&mut self, fs: &impl Fs) -> bool {
        let Some(agent) = &mut self.agent_directory else {
            return false;
        };
        // Cleared first, so a folder that fails to list is tried once.
        agent.is_due = false;
        let directory = agent.current.clone();
        if directory == self.root() {
            return false;
        }

        // The folds to keep are those of the whole tree.
        self.tree.show_all(fs);
        self.note_folds();
        self.note_selection();
        let left_at = self.selection.left_at.clone().or_else(|| {
            Some(LeftAt {
                root: self.root().to_path_buf(),
                path: self.tree.path(self.selection.row?.id()),
            })
        });
        let old_project = self.project().to_path_buf();
        let branch = self.repo.as_ref().map(|repo| repo.branch.clone());

        if !self.re_root(&directory, None, fs) {
            return false;
        }
        self.clear_root_views();
        // The new tree has yet to reveal the files touched lately.
        self.shimmer.revealed.clear();
        // The header would otherwise lose the branch until the git read lands.
        self.repo = branch
            .filter(|_| self.project() == old_project)
            .map(|branch| RepoView::new(branch, HashMap::new()));
        self.restore_folds(fs);
        self.restore_cursor(left_at, fs);

        true
    }

    /// Notes the folders open under the root in place of those noted there before, less the ones
    /// auto-collapse would close and those that show only what the agent touched.
    fn note_folds(&mut self) {
        let root = self.root().to_path_buf();
        let mut open = self.tree.shown_folders();
        let is_whole = |folder: &PathBuf| {
            let id = self.tree.find(folder);
            id.is_some_and(|id| self.tree.shows_whole(id))
        };
        open.retain(|folder| !self.is_collapsing(folder) && is_whole(folder));

        if let Some(agent) = &mut self.agent_directory {
            // The root's own fold belongs to a root above it.
            agent
                .folds
                .retain(|folder| *folder == root || !folder.starts_with(&root));
            agent.folds.append(&mut open);
        }
    }

    /// Opens each noted folder the tree lists. The rows are stale until [`Self::restore_cursor`].
    fn restore_folds(&mut self, fs: &impl Fs) {
        let folds = self
            .agent_directory
            .as_mut()
            .map_or_default(|agent| std::mem::take(&mut agent.folds));
        // Parents sort first, so each folder is looked up after the one above it is open.
        for folder in &folds {
            if let Some(id) = self.tree.find(folder) {
                self.expand(id, fs);
            }
        }
        if let Some(agent) = &mut self.agent_directory {
            agent.folds = folds;
        }
    }

    /// Puts the cursor where the user left it, or on its nearest ancestor in the tree, else on the
    /// first row, and keeps `left_at` until the user moves the cursor.
    fn restore_cursor(&mut self, left_at: Option<LeftAt>, fs: &impl Fs) {
        // The noted folders leave out one that showed only what the agent touched.
        if let Some(LeftAt { root, path }) = &left_at
            && root == self.root()
            && let Err(error) = self.tree.sift(path, fs)
        {
            tracing::warn!(path = %path.display(), %error, "showing the cursor's file failed");
        }

        let node = left_at
            .iter()
            .flat_map(|left| left.path.ancestors())
            .find_map(|path| self.tree.find(path));
        self.refresh_rows(Cause::User(node));

        // The user didn't choose this row, so it must not pass for their selection.
        let row = self.rows.get(self.cursor()).map(Row::key);
        self.selection = Selection {
            row,
            noted: row,
            left_at,
        };
    }

    /// A root the user picked is theirs: the tree stops following the agent.
    pub(super) fn claim_root(&mut self) {
        if let Some(agent) = &mut self.agent_directory
            && agent.is_followed
        {
            agent.is_followed = false;
            self.notice = Some(Notice::FollowAgent(false));
        }
    }

    /// Whether something the user opened would be lost or moved by a re-root. Only input closes
    /// each of these, and input always turns the loop, so none needs a timer. Unlike
    /// `is_tree_without_keys`, which guards a reveal, it also holds while a peek the user opened
    /// shows or a submitted search is active.
    fn is_tree_held(&self) -> bool {
        self.is_file_opened()
            || self.is_feed_active()
            || self.is_palette_open()
            || self.search.is_active()
    }
}

#[cfg(test)]
mod tests {
    use agent_filetree::follow::{Followed, SessionIds, Target};
    use agent_filetree::git_status::{Branch, GitRead, Head, LineCounts, Repo};
    use agent_filetree::recent::{Place, PlaceKind, Ranking};
    use agent_filetree::shell::{Finish, parse};
    use agent_filetree::tool_paths::{Unresolved, shell_success};
    use agent_filetree_core::{GitAction, Kind};
    use crossterm::event::MouseEventKind;
    use ratatui::layout::Rect;

    use super::*;
    use crate::app::hands::tests::{blur, mouse};
    use crate::app::outside::tests::{app_in, edit, worktrees_fs};
    use crate::app::preview::tests::cursor_path;
    use crate::app::shimmer::tests::{AUTO_COLLAPSE_ON, docs_opened_by_activity};
    use crate::app::tests::{FailingFs, app, feed as press};
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs::{self, MemFs, ROOT};

    const SECOND: Duration = Duration::from_secs(1);

    fn under_root(folder: &str) -> PathBuf {
        Path::new(ROOT).join(folder)
    }

    /// A record of the root session's shell call `call_id`, heard in `location`.
    fn shell(call_id: &str, phase: Phase, location: impl Into<PathBuf>) -> Activity {
        Activity {
            commands: vec!["cargo test".into()],
            location: location.into(),
            ..test_fs::activity(call_id, Kind::Shell, phase)
        }
    }

    /// A record of the root session's call `call_id` that runs no command, heard in `location`.
    fn plain(call_id: &str, phase: Phase, location: impl Into<PathBuf>) -> Activity {
        Activity {
            commands: Vec::new(),
            ..shell(call_id, phase, location)
        }
    }

    /// The record of a commit that shell call `call_id` made with git run in `location`.
    fn commit(call_id: &str, location: impl Into<PathBuf>) -> Activity {
        Activity {
            kind: Kind::Git,
            git_action: Some(GitAction::Commit),
            ..shell(call_id, Phase::Succeeded, location)
        }
    }

    fn follow(app: &mut App, followed: Followed, fs: &impl Fs) {
        flow_for_event(app, AppEvent::Followed(followed), fs);
    }

    /// Has the root session start a shell call in `location`.
    fn work_in(app: &mut App, location: impl Into<PathBuf>, fs: &impl Fs) {
        let call_count = app
            .agent_directory
            .as_ref()
            .map_or(0, |agent| agent.calls.len());
        let call = shell(&call_count.to_string(), Phase::Started, location);
        follow(app, Followed::Activity(vec![call]), fs);
    }

    #[test]
    fn a_record_shows_where_the_agent_works() {
        use Phase::{Started, Succeeded};

        let fs = test_fs::fixture_fs();
        let cd = || {
            [
                shell("cd", Started, ROOT),
                shell("cd", Succeeded, under_root("crates")),
            ]
        };
        let [cd_start, cd_end] = cd();

        for (case, records, directory) in [
            (
                "a shell call that starts in a folder",
                vec![shell("1", Started, under_root("crates"))],
                under_root("crates"),
            ),
            ("a `cd`", cd().into(), under_root("crates")),
            (
                "a parallel call that ends in the old folder after a `cd`",
                vec![
                    shell("slow", Started, ROOT),
                    cd_start,
                    cd_end,
                    shell("slow", Succeeded, ROOT),
                ],
                under_root("crates"),
            ),
            (
                "a call without commands that ends elsewhere, as EnterWorktree does",
                vec![
                    plain("1", Started, ROOT),
                    plain("1", Succeeded, "/work/other"),
                ],
                "/work/other".into(),
            ),
            (
                "a subagent's call",
                vec![Activity {
                    session_id: "ses_child".into(),
                    ..shell("1", Started, under_root("crates"))
                }],
                ROOT.into(),
            ),
            (
                "another family's call",
                vec![Activity {
                    session_id: "ses_b".into(),
                    root_session_id: "ses_b".into(),
                    ..shell("1", Started, under_root("crates"))
                }],
                ROOT.into(),
            ),
            (
                "a read heard elsewhere from its start",
                vec![
                    plain("1", Started, under_root("crates")),
                    plain("1", Succeeded, under_root("crates")),
                ],
                ROOT.into(),
            ),
            (
                "`git -C` elsewhere",
                vec![
                    shell("1", Started, ROOT),
                    shell("1", Succeeded, ROOT),
                    commit("1", "/work/other"),
                ],
                ROOT.into(),
            ),
            (
                "a `cd` and a commit that share one end record",
                vec![shell("1", Started, ROOT), commit("1", under_root("crates"))],
                under_root("crates"),
            ),
            (
                "an older record heard later",
                vec![
                    Activity {
                        at: 2,
                        ..shell("new", Started, under_root("crates"))
                    },
                    Activity {
                        at: 1,
                        ..shell("old", Started, under_root("docs"))
                    },
                ],
                under_root("crates"),
            ),
            (
                "a folder deleted since",
                vec![shell("1", Started, "/gone")],
                ROOT.into(),
            ),
        ] {
            let mut app = app_in(ROOT, &fs);

            follow(&mut app, Followed::Activity(records), &fs);

            assert_eq!(app.agent_directory.unwrap().current, directory, "{case}");
        }
    }

    /// The records of a shell call that ran `command` at [`ROOT`], ended there and exited `0`.
    fn shell_call(command: &str) -> Vec<Activity> {
        let finish = Finish {
            exited_cleanly: true,
            output: Vec::new(),
        };
        let end = Unresolved::settled(shell("1", Phase::Succeeded, ROOT), ROOT.into());
        let ends = shell_success(end, &parse(command, Path::new(ROOT)), &finish);

        let mut records = vec![shell("1", Phase::Started, ROOT)];
        records.extend(ends.into_iter().map(|record| record.activity));
        records
    }

    #[test]
    fn a_call_that_ends_where_it_started_shows_no_move_wherever_its_git_ran() {
        let fs = test_fs::fixture_fs();

        for command in [
            "git -C /work/other push && git push",
            "git -C /work/other push && touch notes.md",
            "cd crates && git commit -m a && cd .. && git push",
        ] {
            let mut app = app_in(ROOT, &fs);

            follow(&mut app, Followed::Activity(shell_call(command)), &fs);

            let current = app.agent_directory.unwrap().current;
            assert_eq!(current, Path::new(ROOT), "{command}");
        }
    }

    #[test]
    fn edits_in_a_worktree_only_git_ran_in_are_outside() {
        let fs = worktrees_fs();
        let mut app = app_in(ROOT, &fs);

        let mut records = shell_call("git -C /work/other push && git push");
        records.push(edit("2", "/work/other/a.rs", Phase::Succeeded));
        follow(&mut app, Followed::Activity(records), &fs);

        assert_eq!(app.outside_writes(), 1);
    }

    #[test]
    fn a_turn_end_keeps_the_calls_that_started_after_it() {
        let fs = test_fs::fixture_fs();
        let mut app = app_in(ROOT, &fs);
        let at = |at, call| Activity { at, ..call };

        let started = vec![
            at(11, shell("slow", Phase::Started, ROOT)),
            at(11, shell("cd", Phase::Started, ROOT)),
        ];
        follow(&mut app, Followed::Activity(started), &fs);
        let turn_end = Followed::TurnEnds {
            root: "ses_a".into(),
            ats: vec![10],
        };
        follow(&mut app, turn_end, &fs);
        let ended = vec![
            at(12, shell("cd", Phase::Succeeded, under_root("crates"))),
            at(13, shell("slow", Phase::Succeeded, ROOT)),
        ];
        follow(&mut app, Followed::Activity(ended), &fs);

        assert_eq!(
            app.agent_directory.unwrap().current,
            under_root("crates"),
            "the slow call ended in the old folder after the `cd`"
        );
    }

    #[test]
    fn the_tree_goes_where_the_agent_goes() {
        let fs = test_fs::fixture_fs();
        let now = test_fs::now();
        let mut app = app_in(ROOT, &fs);

        for folder in [under_root("crates"), "/work/other".into(), ROOT.into()] {
            work_in(&mut app, &folder, &fs);
            app.take_git_request();

            assert!(app.make_agent_move(now, &fs), "{}", folder.display());
            assert_eq!(app.root(), folder);
            assert_eq!(app.take_git_request(), Some(folder));
            assert_eq!(app.next_agent_move(now), None);
            assert!(!app.make_agent_move(now, &fs));
        }
    }

    /// Has the agent work in `folder`, and takes the tree there.
    fn move_to(app: &mut App, folder: impl Into<PathBuf>, fs: &impl Fs) {
        blur(app);
        work_in(app, folder, fs);

        assert!(app.make_agent_move(test_fs::now(), fs));
    }

    fn put_cursor_on(app: &mut App, path: &Path) {
        let id = app.tree.find(path);
        assert!(id.is_some(), "{} is not in the tree", path.display());

        app.refresh_rows(Cause::User(id));
    }

    #[track_caller]
    fn assert_open<const N: usize>(app: &App, folders: [PathBuf; N]) {
        let mut open = app.tree().shown_folders();
        open.remove(app.root());

        assert_eq!(open, BTreeSet::from(folders));
    }

    #[test]
    fn a_move_down_keeps_the_open_folders_and_the_cursors_file() {
        let fs = test_fs::fixture_fs();
        let mut app = app_in(ROOT, &fs);
        let file = under_root("crates/core/lib.rs");
        put_cursor_on(&mut app, &file);

        move_to(&mut app, under_root("crates"), &fs);

        assert_open(&app, [under_root("crates/core")]);
        assert_eq!(cursor_path(&app), file);
    }

    #[test]
    fn a_move_back_restores_the_folders_the_root_had_open() {
        let fs = test_fs::fixture_fs();
        let [crates, core, docs] = ["crates", "crates/core", "docs"].map(under_root);

        // A folder closed under the lower root is closed at the upper one too.
        let mut app = app_in(ROOT, &fs);
        put_cursor_on(&mut app, &docs);
        press(&mut app, "zo", &fs);
        move_to(&mut app, &crates, &fs);
        // The cursor's folder is outside the new root.
        assert_eq!(app.cursor(), 0);
        put_cursor_on(&mut app, &core);
        press(&mut app, "zc", &fs);
        let manifest = crates.join("Cargo.toml");
        put_cursor_on(&mut app, &manifest);

        move_to(&mut app, ROOT, &fs);

        assert_open(&app, [crates.clone(), docs.clone()]);
        assert_eq!(cursor_path(&app), manifest);

        // A folder closed at the upper root stays closed, though one below it is open meanwhile.
        put_cursor_on(&mut app, &crates);
        press(&mut app, "zc", &fs);
        move_to(&mut app, &crates, &fs);
        put_cursor_on(&mut app, &core);
        press(&mut app, "zo", &fs);
        put_cursor_on(&mut app, &core.join("lib.rs"));

        move_to(&mut app, ROOT, &fs);

        assert_open(&app, [docs]);
        assert_eq!(cursor_path(&app), crates);
    }

    #[test]
    fn a_return_puts_the_cursor_on_the_file_the_user_left_it_on() {
        let fs = test_fs::fixture_fs();
        let file = under_root("README.md");

        for away in [&["crates"][..], &["crates", "docs"]] {
            let mut app = app_in(ROOT, &fs);
            put_cursor_on(&mut app, &file);

            for folder in away {
                move_to(&mut app, under_root(folder), &fs);
                assert_eq!(app.cursor(), 0, "{away:?}");
            }
            move_to(&mut app, ROOT, &fs);

            assert_eq!(cursor_path(&app), file, "{away:?}");
        }
    }

    #[test]
    fn a_return_keeps_the_cursor_the_user_moved_meanwhile() {
        let fs = test_fs::fixture_fs();
        let mut app = app_in(ROOT, &fs);
        put_cursor_on(&mut app, &under_root("README.md"));
        move_to(&mut app, under_root("crates"), &fs);

        press(&mut app, "G", &fs);
        move_to(&mut app, ROOT, &fs);

        assert_eq!(cursor_path(&app), under_root("crates/Cargo.toml"));
    }

    #[test]
    fn a_return_shows_the_cursors_file_in_a_folder_the_agent_opened() {
        let fs = test_fs::fixture_fs();
        let mut app = app_in(ROOT, &fs);
        let file = under_root("docs/config.md");
        app.tree.sift(&file, &fs).unwrap();
        put_cursor_on(&mut app, &file);

        move_to(&mut app, under_root("crates"), &fs);
        move_to(&mut app, ROOT, &fs);

        assert_eq!(cursor_path(&app), file);
    }

    #[test]
    fn a_return_puts_the_cursor_of_a_file_deleted_meanwhile_on_its_folder() {
        let mut fs = test_fs::fixture_fs();
        let mut app = app_in(ROOT, &fs);
        let docs = under_root("docs");
        app.tree.sift(&docs.join("config.md"), &fs).unwrap();
        put_cursor_on(&mut app, &docs.join("config.md"));

        move_to(&mut app, under_root("crates"), &fs);
        fs.dirs.get_mut(&docs).unwrap().clear();
        move_to(&mut app, ROOT, &fs);

        assert_eq!(cursor_path(&app), docs);
    }

    #[test]
    fn a_folder_auto_collapse_would_close_is_not_reopened() {
        let fs = test_fs::fixture_fs();
        let mut app = docs_opened_by_activity(AUTO_COLLAPSE_ON);
        let opened_by_user = ["crates", "crates/core"].map(under_root);
        let [crates, core] = opened_by_user.clone();
        assert_open(&app, [crates, core, under_root("docs")]);

        move_to(&mut app, "/work/other", &fs);
        move_to(&mut app, ROOT, &fs);

        assert_open(&app, opened_by_user);
    }

    #[test]
    fn a_file_touched_just_before_a_move_shows_in_the_new_tree() {
        let fs = test_fs::fixture_fs();
        let mut app = docs_opened_by_activity(AUTO_COLLAPSE_ON);

        move_to(&mut app, "/work/other", &fs);
        move_to(&mut app, ROOT, &fs);
        app.advance(test_fs::now() + SECOND, &fs);

        assert_open(&app, ["crates", "crates/core", "docs"].map(under_root));
    }

    #[test]
    fn the_branch_row_stays_within_a_worktree_and_goes_with_another_project() {
        let fs = worktrees_fs();
        let mut app = app_in(ROOT, &fs);
        let branch = Branch {
            head: Head::Branch("main".into()),
            upstream: None,
            ahead_behind: Some((1, 0)),
            dirty: 1,
        };
        let counts = LineCounts {
            added: 2,
            deleted: 1,
        };
        let read = GitRead {
            root: ROOT.into(),
            repo: Some(Repo {
                branch: branch.clone(),
                statuses: HashMap::new(),
                line_counts: HashMap::from([("README.md".into(), counts)]),
                since: None,
                tracked_ignored: [].into(),
            }),
        };
        flow_for_event(&mut app, AppEvent::GitRead(read), &fs);

        let branch_only = RepoView::new(branch, HashMap::new());
        move_to(&mut app, under_root("crates"), &fs);
        assert_eq!(app.repo(), Some(&branch_only));

        move_to(&mut app, under_root("docs"), &fs);
        assert_eq!(app.repo(), Some(&branch_only));

        move_to(&mut app, "/work/other", &fs);
        assert_eq!(app.repo(), None);
    }

    #[test]
    fn a_symlink_to_the_agents_directory_is_no_move() {
        let mut fs = test_fs::fixture_fs();
        fs.links.insert("/alias".into(), Some(ROOT.into()));
        let mut app = app_in(ROOT, &fs);

        work_in(&mut app, "/alias", &fs);

        assert_eq!(app.next_agent_move(test_fs::now()), None);
    }

    #[test]
    fn a_move_waits_while_the_tree_is_the_users() {
        let fs = test_fs::fixture_fs();
        let now = test_fs::now();
        let mut app = app_in(ROOT, &fs);
        press(&mut app, "j", &fs);

        work_in(&mut app, under_root("crates"), &fs);
        assert_eq!(app.next_agent_move(now), None);
        assert!(!app.make_agent_move(now, &fs));
        assert_eq!(app.root(), Path::new(ROOT));

        work_in(&mut app, under_root("docs"), &fs);
        blur(&mut app);
        assert_eq!(app.next_agent_move(now), Some(Duration::ZERO));
        assert!(app.make_agent_move(now, &fs));
        assert_eq!(app.root(), under_root("docs"));
    }

    #[test]
    fn a_move_waits_while_the_user_has_something_open() {
        let fs = test_fs::fixture_fs();
        let now = test_fs::now();

        for (case, open, close) in [
            ("a page", "7j<CR>", "<Esc>"),
            ("a peek", "7jl", "h"),
            ("the feed", "<C-w>j", "<Esc>"),
            ("the keys sheet", "?", "<Esc>"),
            ("the `g/` palette", "g/", "<Esc>"),
            ("the jump picker", "zi", "<Esc>"),
            ("a kept search", "/lib<CR>", "/<Esc>"),
        ] {
            let mut app = app_in(ROOT, &fs);
            press(&mut app, open, &fs);
            work_in(&mut app, under_root("crates"), &fs);

            assert_eq!(app.next_agent_move(now), None, "{case}");
            assert!(!app.make_agent_move(now, &fs), "{case}");
            assert_eq!(app.root(), Path::new(ROOT), "{case}");

            press(&mut app, close, &fs);
            blur(&mut app);
            assert!(app.make_agent_move(now, &fs), "{case}");
            assert_eq!(app.root(), under_root("crates"), "{case}");
        }
    }

    #[test]
    fn the_loop_wakes_for_the_sooner_of_a_collapse_and_a_move() {
        let fs = test_fs::fixture_fs();
        let now = test_fs::now();
        let mut app = docs_opened_by_activity(AUTO_COLLAPSE_ON);
        assert_eq!(app.next_wake(now), Some(10 * SECOND));

        app.set_areas(Rect::new(0, 0, 40, 12), None);
        mouse(&mut app, MouseEventKind::Moved, (20, 1), 3_000);
        work_in(&mut app, under_root("crates"), &fs);
        assert_eq!(app.next_wake(now), Some(5 * SECOND));

        mouse(&mut app, MouseEventKind::Moved, (21, 1), 11_000);
        assert_eq!(app.next_wake(now + 9 * SECOND), Some(SECOND));
    }

    #[test]
    fn a_folder_that_fails_to_list_is_tried_once() {
        let fs = test_fs::fixture_fs();
        let now = test_fs::now();
        let crates = under_root("crates");
        let failing = FailingFs {
            fs: &fs,
            failing: &crates,
            error: std::io::ErrorKind::PermissionDenied,
        };
        let mut app = app_in(ROOT, &fs);
        work_in(&mut app, &crates, &fs);
        assert_eq!(app.next_agent_move(now), Some(Duration::ZERO));

        assert!(!app.make_agent_move(now, &failing));

        assert_eq!(app.root(), Path::new(ROOT));
        assert_eq!(app.next_agent_move(now), None);
    }

    #[test]
    fn a_repeated_focus_leaves_the_tree_where_the_agent_is() {
        let fs = test_fs::fixture_fs();
        let now = test_fs::now();
        let mut app = app_in(ROOT, &fs);
        work_in(&mut app, under_root("crates"), &fs);
        app.make_agent_move(now, &fs);

        follow(&mut app, test_fs::shows("ses_a", ROOT), &fs);

        assert_eq!(app.root(), under_root("crates"));
    }

    #[test]
    fn a_resumed_session_starts_at_its_focus_whatever_its_history_shows() {
        let fs = test_fs::fixture_fs();
        let now = test_fs::now();
        let target = |session: Option<&str>, at| {
            Followed::Target(Target {
                directory: ROOT.into(),
                session: session.map(|id| SessionIds {
                    id: id.into(),
                    root: id.into(),
                }),
                at,
            })
        };
        let history = || {
            Followed::Activity(vec![
                Activity {
                    at: 10,
                    ..shell("cd", Phase::Started, ROOT)
                },
                Activity {
                    at: 11,
                    ..shell("cd", Phase::Succeeded, under_root("crates"))
                },
            ])
        };

        // In a companion that opens on the resumed session.
        let mut app = app();
        follow(&mut app, target(Some("ses_a"), 20), &fs);
        follow(&mut app, history(), &fs);
        assert_eq!(app.next_agent_move(now), None);

        let call = Activity {
            at: 21,
            ..shell("new", Phase::Started, under_root("docs"))
        };
        follow(&mut app, Followed::Activity(vec![call]), &fs);
        assert!(app.make_agent_move(now, &fs));
        assert_eq!(app.root(), under_root("docs"));

        // In the same companion, once the session ended and came back.
        follow(&mut app, target(None, 30), &fs);
        follow(&mut app, target(Some("ses_a"), 40), &fs);
        assert_eq!(app.root(), Path::new(ROOT));
        follow(&mut app, history(), &fs);
        assert_eq!(app.next_agent_move(now), None);
    }

    #[test]
    fn a_session_behind_the_home_screen_leaves_the_tree() {
        let fs = test_fs::fixture_fs();
        let mut app = app_in(ROOT, &fs);

        let home = Followed::Target(Target {
            directory: ROOT.into(),
            session: None,
            at: 1,
        });
        follow(&mut app, home, &fs);
        let call = Activity {
            at: 2,
            ..shell("1", Phase::Started, under_root("crates"))
        };
        follow(&mut app, Followed::Activity(vec![call]), &fs);

        assert_eq!(app.next_agent_move(test_fs::now()), None);
    }

    #[test]
    fn a_focus_with_another_directory_or_family_re_roots_at_it() {
        let fs = test_fs::fixture_fs();

        for (session, directory) in [("ses_a", under_root("docs")), ("ses_b", ROOT.into())] {
            let mut app = app_in(ROOT, &fs);
            work_in(&mut app, under_root("crates"), &fs);
            app.make_agent_move(test_fs::now(), &fs);
            work_in(&mut app, "/work/other", &fs);

            follow(&mut app, test_fs::shows(session, &directory), &fs);

            assert_eq!(app.root(), directory, "{session}");
            // The move the agent made before the Focus is stale.
            assert_eq!(app.next_agent_move(test_fs::now()), None, "{session}");
        }
    }

    #[test]
    fn a_root_the_user_picks_stops_the_following() {
        let mut fs = test_fs::fixture_fs();
        fs.dirs.insert("/elsewhere".into(), Vec::new());

        for (keys, picked) in [("-", "/work"), ("zi", "/work/other"), ("go", "/elsewhere")] {
            let mut app = app_in(ROOT, &fs);
            let write = edit("1", "/elsewhere/notes.md", Phase::Succeeded);
            follow(&mut app, Followed::Activity(vec![write]), &fs);

            press(&mut app, keys, &fs);
            if keys == "zi" {
                let ranking = Ranking {
                    root: ROOT.into(),
                    folders: vec![Place {
                        path: picked.into(),
                        kind: PlaceKind::Folder,
                        label: picked.into(),
                    }],
                };
                flow_for_event(&mut app, AppEvent::Ranked(ranking), &fs);
            }
            if app.jump().is_some() {
                press(&mut app, "<CR>", &fs);
            }

            assert_eq!(app.root(), Path::new(picked), "{keys}");
            assert_eq!(app.notice, Some(Notice::FollowAgent(false)), "{keys}");

            work_in(&mut app, under_root("crates"), &fs);
            assert_eq!(app.next_agent_move(test_fs::now()), None, "{keys}");
            assert!(!app.make_agent_move(test_fs::now(), &fs), "{keys}");
        }
    }

    #[test]
    fn a_pick_that_fails_to_list_keeps_the_following() {
        let fs = test_fs::fixture_fs();
        let failing = FailingFs {
            fs: &fs,
            failing: Path::new("/work"),
            error: std::io::ErrorKind::PermissionDenied,
        };
        let mut app = app_in(ROOT, &fs);

        press(&mut app, "-", &failing);

        assert_eq!(app.notice, None);
        move_to(&mut app, under_root("crates"), &fs);
    }

    #[test]
    fn the_key_takes_the_tree_to_the_agent_and_a_second_press_stops_it() {
        let fs = test_fs::fixture_fs();
        let now = test_fs::now();
        let mut app = app_in(ROOT, &fs);
        press(&mut app, "-", &fs);
        work_in(&mut app, under_root("crates"), &fs);

        press(&mut app, "_", &fs);

        assert_eq!(app.root(), under_root("crates"));
        assert_eq!(app.notice, Some(Notice::FollowAgent(true)));

        work_in(&mut app, under_root("docs"), &fs);
        assert_eq!(app.next_agent_move(now), Some(Duration::ZERO));

        press(&mut app, "_", &fs);

        assert_eq!(app.root(), under_root("crates"));
        assert_eq!(app.notice, Some(Notice::FollowAgent(false)));
        assert_eq!(app.next_agent_move(now), None);
    }

    #[test]
    fn another_session_resumes_the_following() {
        let fs = test_fs::fixture_fs();
        let mut app = app_in(ROOT, &fs);
        press(&mut app, "-", &fs);
        work_in(&mut app, under_root("crates"), &fs);
        assert_eq!(app.next_agent_move(test_fs::now()), None);

        follow(&mut app, test_fs::shows("ses_b", ROOT), &fs);
        assert_eq!(app.root(), Path::new(ROOT));

        let call = Activity {
            session_id: "ses_b".into(),
            root_session_id: "ses_b".into(),
            ..shell("1", Phase::Started, under_root("docs"))
        };
        follow(&mut app, Followed::Activity(vec![call]), &fs);
        assert!(app.make_agent_move(test_fs::now(), &fs));
        assert_eq!(app.root(), under_root("docs"));
    }

    #[test]
    fn a_root_the_user_picked_stays_when_the_same_session_moves() {
        let fs = test_fs::fixture_fs();
        let mut app = app_in(ROOT, &fs);
        press(&mut app, "-", &fs);

        follow(&mut app, test_fs::shows("ses_a", under_root("docs")), &fs);
        assert_eq!(app.root(), Path::new("/work"));

        press(&mut app, "_", &fs);
        assert_eq!(app.root(), under_root("docs"));
    }

    #[test]
    fn a_familys_turn_end_forgets_its_calls() {
        let fs = MemFs::default();
        let mut app = app_in(ROOT, &fs);
        work_in(&mut app, ROOT, &fs);

        for (root, calls) in [("ses_b", 1), ("ses_a", 0)] {
            let root = root.to_owned();
            follow(&mut app, Followed::TurnEnds { root, ats: vec![1] }, &fs);

            assert_eq!(app.agent_directory.as_ref().unwrap().calls.len(), calls);
        }
    }

    #[test]
    fn edits_in_a_worktree_the_agent_enters_are_inside() {
        let fs = worktrees_fs();
        let mut app = app_in(ROOT, &fs);

        follow(
            &mut app,
            Followed::Activity(vec![
                shell("cd", Phase::Started, ROOT),
                shell("cd", Phase::Succeeded, "/work/other"),
                edit("1", "/work/other/a.rs", Phase::Succeeded),
                edit("2", "/elsewhere/notes.md", Phase::Succeeded),
            ]),
            &fs,
        );

        assert_eq!(app.outside_writes(), 1);
    }
}
