//! Where the shown session's agent works, and rooting the tree there once the user's hands are off.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use agent_filetree::keymap::Action;
use agent_filetree::tree::Fs;
use agent_filetree_core::{Activity, Phase};

use super::{App, Flow, Notice};

const FOLLOW_AGENT: Action = Action {
    name: "follow_agent",
    default_keys: &["_"],
    group: "Tree",
    description: "follow the agent's directory, or stop",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&FOLLOW_AGENT];

/// Performs `action` when it is this module's: takes the tree to the agent's directory and
/// follows it from there, or stops following and leaves the tree. Does nothing until a session
/// has shown.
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
    }
    app.notice = Some(Notice::FollowAgent(is_followed));

    Some(Flow::Redraw)
}

/// Where the shown family's root session works.
#[derive(Debug)]
pub(super) struct AgentDirectory {
    /// The root session's id, and the directory its Focus named.
    root: String,
    session_directory: PathBuf,
    /// Where it works now, canonical.
    current: PathBuf,
    /// When the newest record that showed `current` happened, in epoch milliseconds.
    shown_at: u64,
    // ponytail: OpenCode sends no turn ends, so its calls stay until another session shows; drop
    // the oldest past a cap if a long session's ever weigh.
    /// The root session's calls since its last turn end, by call id.
    calls: HashMap<String, Call>,
    /// Whether the tree has yet to go to `current`.
    is_due: bool,
    /// Whether the tree goes where the agent goes, until the user picks a root of their own.
    is_followed: bool,
}

/// A call of the root session.
#[derive(Debug)]
struct Call {
    /// Where it was first heard.
    first: PathBuf,
    has_ended: bool,
}

impl AgentDirectory {
    fn new(root: &str, directory: &Path) -> Self {
        Self {
            root: root.to_owned(),
            session_directory: directory.to_path_buf(),
            current: directory.to_path_buf(),
            shown_at: 0,
            calls: HashMap::new(),
            is_due: false,
            is_followed: true,
        }
    }

    /// Whether `activity` shows where the root session works.
    fn is_shown_by(&mut self, activity: &Activity) -> bool {
        if activity.root_session_id != self.root || activity.session_id != self.root {
            return false;
        }
        let is_end = activity.phase != Phase::Started;

        // A call that ran beside a `cd` can end after it and still name the old directory, so a
        // call's end counts only when it is somewhere else than its start.
        let is_shown = match self.calls.entry(activity.call_id.clone()) {
            Entry::Occupied(mut call) => {
                let call = call.get_mut();
                let had_ended = std::mem::replace(&mut call.has_ended, is_end);
                // A git action names where git ran, which is where the call ended only when no
                // plain record came first.
                let names_the_end = activity.git_action.is_none() || !had_ended;
                names_the_end && call.first != activity.location
            }
            Entry::Vacant(call) => {
                call.insert(Call {
                    first: activity.location.clone(),
                    has_ended: is_end,
                });
                !activity.commands.is_empty()
            }
        };
        if !is_shown || activity.at < self.shown_at {
            return false;
        }

        self.shown_at = activity.at;
        true
    }
}

impl App {
    /// Records that the family of `root`, whose session runs in `directory`, shows. Returns
    /// whether the tree goes there: the family is new, or its directory is and the tree follows.
    pub(super) fn show_agent(&mut self, root: &str, directory: &Path) -> bool {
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
                *agent = Some(AgentDirectory::new(root, directory));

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
        if !agent.is_shown_by(activity) || activity.location == agent.current {
            return;
        }
        // A folder deleted since does not resolve.
        let Ok(directory) = fs.canonicalize(&activity.location) else {
            return;
        };
        if directory == agent.current {
            return;
        }

        self.outside.follow(&agent.root, &directory, fs);
        agent.current = directory;
        agent.is_due = true;
    }

    /// Forgets the calls of the family of `root`, whose turn ended.
    pub(super) fn forget_agent_calls(&mut self, root: &str) {
        if let Some(agent) = &mut self.agent_directory
            && agent.root == root
        {
            agent.calls.clear();
        }
    }

    /// How long until the tree goes to the agent's directory, zero once the user's hands are off;
    /// `None` while no move is due, the user keeps a root, or something they opened holds the tree.
    pub(super) fn next_agent_move(&self, now: SystemTime) -> Option<Duration> {
        let is_due = self
            .agent_directory
            .as_ref()
            .is_some_and(|agent| agent.is_followed && agent.is_due);

        (is_due && !self.is_tree_held()).then(|| self.hands_off_in(now))
    }

    /// Roots the tree at the agent's directory once a move there is due and the user's hands are
    /// off. Returns whether it re-rooted.
    pub fn follow_agent(&mut self, now: SystemTime, fs: &impl Fs) -> bool {
        self.next_agent_move(now) == Some(Duration::ZERO) && self.root_at_agent(fs)
    }

    fn root_at_agent(&mut self, fs: &impl Fs) -> bool {
        let Some(agent) = &mut self.agent_directory else {
            return false;
        };
        // Cleared first, so a folder that fails to list is tried once.
        agent.is_due = false;
        let directory = agent.current.clone();
        if directory == self.root() || !self.re_root(&directory, None, fs) {
            return false;
        }

        self.clear_root_views();
        true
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
    /// each of these, and input always turns the loop, so none needs a timer.
    fn is_tree_held(&self) -> bool {
        self.is_preview_visible()
            || self.is_feed_active()
            || self.is_palette_open()
            || self.search.is_active()
    }
}

#[cfg(test)]
mod tests {
    use agent_filetree::follow::Followed;
    use agent_filetree::recent::{Place, Ranking};
    use agent_filetree_core::{GitAction, Kind};
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};

    use super::*;
    use crate::app::outside::tests::{app_in, edit, worktrees_fs};
    use crate::app::tests::{FailingFs, app_with_config, feed as press};
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs::{self, MemFs, NOW_MS, ROOT};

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
        let call = shell("work", Phase::Started, location);
        // A new id, because a call's first record is the one that shows where it starts.
        let call = Activity {
            call_id: call.location.display().to_string(),
            ..call
        };
        follow(app, Followed::Activity(vec![call]), fs);
    }

    fn press_key_at(app: &mut App, now: SystemTime) {
        let key = KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE);
        app.note_input(&Event::Key(key), now);
    }

    #[test]
    fn a_record_shows_where_the_agent_works() {
        use Phase::{Started, Succeeded};

        let mut fs = test_fs::fixture_fs();
        fs.links.insert("/gone".into(), None);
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

    #[test]
    fn the_tree_goes_where_the_agent_goes() {
        let fs = test_fs::fixture_fs();
        let now = test_fs::now();
        let mut app = app_in(ROOT, &fs);

        for folder in [under_root("crates"), "/work/other".into(), ROOT.into()] {
            work_in(&mut app, &folder, &fs);
            app.take_git_request();

            assert!(app.follow_agent(now, &fs), "{}", folder.display());
            assert_eq!(app.root(), folder);
            assert_eq!(app.take_git_request(), Some(folder));
            assert_eq!(app.next_agent_move(now), None);
            assert!(!app.follow_agent(now, &fs));
        }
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
    fn a_move_waits_until_the_users_hands_are_off() {
        let fs = test_fs::fixture_fs();
        let now = test_fs::now();
        let mut app = app_in(ROOT, &fs);
        press_key_at(&mut app, now);

        work_in(&mut app, under_root("crates"), &fs);
        assert_eq!(app.next_agent_move(now), Some(5 * SECOND));
        assert_eq!(app.next_agent_move(now + 4 * SECOND), Some(SECOND));
        assert!(!app.follow_agent(now + 4 * SECOND, &fs));
        assert_eq!(app.root(), Path::new(ROOT));

        work_in(&mut app, under_root("docs"), &fs);
        assert_eq!(app.next_agent_move(now + 5 * SECOND), Some(Duration::ZERO));
        assert!(app.follow_agent(now + 5 * SECOND, &fs));
        assert_eq!(app.root(), under_root("docs"));
    }

    #[test]
    fn a_move_waits_while_the_user_has_something_open() {
        let fs = test_fs::fixture_fs();
        let now = test_fs::now();

        for (case, open, close) in [
            ("the preview", "P", "P"),
            ("the feed", "<C-w>j", "<Esc>"),
            ("the `?` palette", "?", "<Esc>"),
            ("the `g/` palette", "g/", "<Esc>"),
            ("the jump picker", "zi", "<Esc>"),
            ("a kept search", "/lib<CR>", "/<Esc>"),
        ] {
            let mut app = app_in(ROOT, &fs);
            press(&mut app, open, &fs);
            work_in(&mut app, under_root("crates"), &fs);

            assert_eq!(app.next_agent_move(now), None, "{case}");
            assert!(!app.follow_agent(now, &fs), "{case}");
            assert_eq!(app.root(), Path::new(ROOT), "{case}");

            press(&mut app, close, &fs);
            assert!(app.follow_agent(now, &fs), "{case}");
            assert_eq!(app.root(), under_root("crates"), "{case}");
        }
    }

    #[test]
    fn the_loop_wakes_for_the_sooner_of_a_collapse_and_a_move() {
        let fs = test_fs::fixture_fs();
        let now = test_fs::now();
        let mut app = app_with_config("[auto_collapse]\nenabled = true\n");
        follow(&mut app, test_fs::shows("ses_a", ROOT), &fs);
        let read = Activity {
            paths: vec![under_root("docs/config.md")],
            at: NOW_MS,
            ..test_fs::activity("read", Kind::Read, Phase::Succeeded)
        };
        follow(&mut app, Followed::Activity(vec![read]), &fs);
        app.advance(now, &fs);
        assert_eq!(app.next_wake(now), Some(10 * SECOND));

        press_key_at(&mut app, now);
        work_in(&mut app, under_root("crates"), &fs);
        assert_eq!(app.next_wake(now), Some(5 * SECOND));

        press_key_at(&mut app, now + 8 * SECOND);
        assert_eq!(app.next_wake(now + 8 * SECOND), Some(2 * SECOND));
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

        assert!(!app.follow_agent(now, &failing));

        assert_eq!(app.root(), Path::new(ROOT));
        assert_eq!(app.next_agent_move(now), None);
    }

    #[test]
    fn a_repeated_focus_leaves_the_tree_where_the_agent_is() {
        let fs = test_fs::fixture_fs();
        let now = test_fs::now();
        let mut app = app_in(ROOT, &fs);
        work_in(&mut app, under_root("crates"), &fs);
        app.follow_agent(now, &fs);

        follow(&mut app, test_fs::shows("ses_a", ROOT), &fs);

        assert_eq!(app.root(), under_root("crates"));
    }

    #[test]
    fn a_focus_with_another_directory_or_family_re_roots_at_it() {
        let fs = test_fs::fixture_fs();

        for (session, directory) in [("ses_a", under_root("docs")), ("ses_b", ROOT.into())] {
            let mut app = app_in(ROOT, &fs);
            work_in(&mut app, under_root("crates"), &fs);
            app.follow_agent(test_fs::now(), &fs);
            work_in(&mut app, "/work/other", &fs);

            follow(&mut app, test_fs::shows(session, &directory), &fs);

            assert_eq!(app.root(), directory, "{session}");
            // The move the agent made before the Focus is stale.
            assert_eq!(app.next_agent_move(test_fs::now()), None, "{session}");
        }
    }

    #[test]
    fn a_root_the_user_picks_stops_the_following() {
        let fs = test_fs::fixture_fs();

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
            assert!(!app.follow_agent(test_fs::now(), &fs), "{keys}");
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
        work_in(&mut app, under_root("crates"), &fs);
        assert!(app.follow_agent(test_fs::now(), &fs));
    }

    #[test]
    fn the_key_takes_the_tree_to_the_agent_and_a_second_press_stops_it() {
        let fs = test_fs::fixture_fs();
        let now = test_fs::now();
        let mut app = app_in(ROOT, &fs);
        press(&mut app, "-", &fs);
        work_in(&mut app, under_root("crates"), &fs);
        press_key_at(&mut app, now);

        press(&mut app, "_", &fs);

        assert_eq!(app.root(), under_root("crates"));
        assert_eq!(app.notice, Some(Notice::FollowAgent(true)));

        work_in(&mut app, under_root("docs"), &fs);
        assert_eq!(app.next_agent_move(now), Some(5 * SECOND));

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
        assert!(app.follow_agent(test_fs::now(), &fs));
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
