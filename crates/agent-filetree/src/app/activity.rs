//! Which of the agent's calls the feed and the tree show, by their kind, and whether those on
//! gitignored files open folders and light at full strength.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use agent_filetree::config::Section;
use agent_filetree::keymap::Action;
use agent_filetree::tree::{Kind as NodeKind, NodeId, Row, RowKind, Tree};
use agent_filetree_core::{Badge, FeedLine, FileBadge, Kind, Outcome, Touch};
use serde::Deserialize;

use super::shimmer::in_root;
use super::{App, Cause, Flow, Notice};

const TOGGLE_GITIGNORED: Action = Action {
    name: "toggle_gitignored",
    default_keys: &["zg"],
    description: "light gitignored files fully or quietly",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&TOGGLE_GITIGNORED];

/// Performs `action` when it is this module's: gives the activity on gitignored files the same
/// light as any other, or keeps it quiet, and says which in the footer.
pub(super) fn perform(app: &mut App, action: &Action) -> Option<Flow> {
    if action != &TOGGLE_GITIGNORED {
        return None;
    }
    let section = &mut app.sections.activity;
    section.gitignored = !section.gitignored;

    app.notice = Some(Notice::Gitignored(section.gitignored));
    // The row of a deleted file comes or goes with its mark.
    app.refresh_rows(Cause::Agent);

    Some(Flow::Redraw)
}

/// `[activity]`: which kinds of call the feed and the tree show, and whether those on gitignored
/// files open folders and light at full strength.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct ActivitySection {
    pub kinds: Vec<Kind>,
    pub gitignored: bool,
}

impl Default for ActivitySection {
    fn default() -> Self {
        Self {
            kinds: Kind::ALL.to_vec(),
            gitignored: false,
        }
    }
}

impl Section for ActivitySection {
    const NAME: &'static str = "activity";
}

impl ActivitySection {
    fn lists(&self, kind: Kind) -> bool {
        self.kinds.contains(&kind)
    }

    /// Whether `line` shows: the badge it leaves is shown, or the kind its call started as is
    /// listed.
    pub(super) fn shows(&self, line: &FeedLine) -> bool {
        line.badge.is_some_and(|badge| self.shows_badge(badge)) || self.lists(line.kind)
    }

    /// Whether the tree shows `badge`. A committed file was usually written first, so `write`
    /// keeps its badge too.
    pub(crate) fn shows_badge(&self, badge: Badge) -> bool {
        match badge {
            Badge::Read => self.lists(Kind::Read),
            Badge::Edited | Badge::Created | Badge::Deleted => self.lists(Kind::Write),
            Badge::Committed | Badge::Pushed => self.lists(Kind::Write) || self.lists(Kind::Git),
        }
    }

    /// Whether `path` is gitignored in `tree` while activity on such files opens no folder and stays
    /// quiet.
    pub(crate) fn leaves_out(&self, tree: &Tree, path: &Path) -> bool {
        !self.gitignored && tree.is_ignored(path)
    }

    /// Whether the badge of `file`, at `path` in `tree`, counts beyond its own row: in the folders
    /// above, in the list of touched files and among the deleted files that keep a row.
    pub(crate) fn shows_file(&self, tree: &Tree, path: &Path, file: &FileBadge) -> bool {
        self.shows_badge(file.badge) && !self.leaves_out(tree, path)
    }
}

/// The shown family's touches, less those of the calls `[activity] kinds` hides.
#[derive(Debug)]
pub struct ShownTouches<'a> {
    pub(crate) root: &'a Path,
    pub(crate) tree: &'a Tree,
    pub(crate) activity: &'a ActivitySection,
    /// Every touch, by absolute path, those of hidden calls too.
    pub(crate) rows: &'a BTreeMap<PathBuf, Vec<Touch>>,
    /// The newest calls, oldest first, hidden ones too.
    pub(crate) feed: &'a VecDeque<FeedLine>,
    pub(crate) hidden_calls: HashSet<&'a str>,
}

impl ShownTouches<'_> {
    /// The touches on `row` of the tree, whose node is at `path`, each with the path it touched:
    /// those on what the row names, and while it is a closed folder, those on everything inside it.
    /// The row for what a folder leaves out has those on everything left out. A folder that git
    /// doesn't ignore has none on what git ignores inside it, unless such activity opens folders.
    pub fn on_row(&self, row: &Row, path: &Path) -> impl Iterator<Item = (&Path, &Touch)> {
        let node = self.tree.node(row.id);
        let is_closed_folder = matches!(node.kind(), NodeKind::Dir) && !node.is_expanded();
        let is_rest = row.is_rest();

        // A closed folder's own touches are among those inside it.
        let named = match row.kind {
            RowKind::Entry { joined } => joined + 1,
            RowKind::Ghost => 1,
            RowKind::Rest(_) => 0,
        };
        let own = path
            .ancestors()
            .take(named)
            .skip(usize::from(is_closed_folder))
            .filter_map(|named| self.rows.get_key_value(named));
        let inside = (is_closed_folder || is_rest)
            .then(|| in_root(self.rows, path))
            .into_iter()
            .flatten()
            .filter(move |(touched, _)| !is_rest || self.is_left_out(row.id, path, touched));

        own.chain(inside)
            .flat_map(|(path, touches)| touches.iter().map(|touch| (path.as_path(), touch)))
            .filter(|(touched, touch)| self.shows(touch) && self.is_shown_on(row, touched))
    }

    /// Whether the sifted folder `id`, at `folder`, leaves out what holds `touched`.
    fn is_left_out(&self, id: NodeId, folder: &Path, touched: &Path) -> bool {
        touched
            .strip_prefix(folder)
            .ok()
            .and_then(|below| below.components().next())
            .is_some_and(|name| self.tree.leaves_out(id, name.as_os_str()))
    }

    /// The touches shown on `folder` and on every path below it, each with the path it touched.
    pub fn within(&self, folder: &Path) -> impl Iterator<Item = (&Path, &Touch)> {
        in_root(self.rows, folder)
            .flat_map(|(path, row)| row.iter().map(|touch| (path.as_path(), touch)))
            .filter(|(_, touch)| self.shows(touch))
    }

    pub(super) fn shows(&self, touch: &Touch) -> bool {
        !self.hidden_calls.contains(touch.call_id.as_str())
    }

    /// Whether `touch` is shown and its call read or changed a file.
    pub(super) fn shows_file_touch(&self, touch: &Touch) -> bool {
        matches!(
            touch.badge,
            Some(Badge::Read | Badge::Edited | Badge::Created | Badge::Deleted)
        ) && self.shows(touch)
    }

    /// Whether the call behind `touch` lights the rows it touches: not once it was denied, and not
    /// where a file it moved had been, since the light goes along with the file.
    pub fn is_lighting(&self, touch: &Touch) -> bool {
        !self.is_denied(touch) && self.destination(touch).is_none()
    }

    /// Whether `row`, which has the touches on `path`, says so: a folder that git doesn't ignore
    /// says nothing of what git ignores inside it.
    fn is_shown_on(&self, row: &Row, path: &Path) -> bool {
        row.dimmed || !self.leaves_out(path)
    }

    /// Whether `path` is gitignored while activity on such files opens no folder and stays quiet.
    pub(crate) fn leaves_out(&self, path: &Path) -> bool {
        self.activity.leaves_out(self.tree, path)
    }

    /// Where in the root `touch`'s call moved the file; `None` when it moved it elsewhere or not at
    /// all.
    pub(super) fn destination<'t>(&self, touch: &'t Touch) -> Option<&'t Path> {
        let to = touch.moved_to.as_deref()?;

        to.starts_with(self.root).then_some(to)
    }

    fn is_denied(&self, touch: &Touch) -> bool {
        self.line(touch)
            .is_some_and(|line| matches!(line.outcome, Outcome::Denied { .. }))
    }

    /// The line of the call behind `touch`, while the feed holds it.
    pub fn line(&self, touch: &Touch) -> Option<&FeedLine> {
        self.feed.iter().rfind(|line| line.call_id == touch.call_id)
    }

    /// Whether a call that started before `touch`'s changed the file at `path` after `since`.
    pub fn is_changed_before(&self, path: &Path, touch: &Touch, since: Option<u64>) -> bool {
        self.feed
            .iter()
            .filter(|line| line.call_id != touch.call_id && line.outcome == Outcome::Succeeded)
            .filter(|line| line.started_at < touch.at)
            .filter(|line| since.is_none_or(|since| line.at > since))
            .filter(|line| {
                matches!(
                    line.badge,
                    Some(Badge::Edited | Badge::Created | Badge::Deleted)
                )
            })
            .any(|line| line.paths.iter().any(|changed| changed == path))
    }
}

impl App {
    /// Whether `path` is gitignored while activity on such files opens no folder and stays quiet.
    pub(super) fn leaves_out(&self, path: &Path) -> bool {
        self.sections.activity.leaves_out(&self.tree, path)
    }

    /// Which of the agent's calls the tree shows.
    pub fn activity_section(&self) -> &ActivitySection {
        &self.sections.activity
    }

    /// The shown family's badges that `[activity]` shows, by absolute path; borrowed while it hides
    /// none. A frame asks [`ActivitySection::shows_badge`] for each row it draws instead.
    pub(super) fn shown_badges(&self) -> Option<Cow<'_, BTreeMap<PathBuf, FileBadge>>> {
        let badges = &self.shown_family()?.badges;
        let is_shown = |(path, file): (&PathBuf, &FileBadge)| {
            self.sections.activity.shows_file(&self.tree, path, file)
        };
        if badges.iter().all(is_shown) {
            return Some(Cow::Borrowed(badges));
        }

        let shown = badges
            .iter()
            .filter(|&badge| is_shown(badge))
            .map(|(path, file)| (path.clone(), file.clone()))
            .collect();

        Some(Cow::Owned(shown))
    }

    /// The shown family's touches, less those of calls the feed holds and `[activity] kinds`
    /// hides.
    pub fn shown_touches(&self) -> Option<ShownTouches<'_>> {
        let family = self.shown_family()?;
        let hidden_calls = family
            .feed
            .iter()
            .filter(|line| !self.sections.activity.shows(line))
            .map(|line| line.call_id.as_str())
            .collect();

        Some(ShownTouches {
            root: self.root(),
            tree: &self.tree,
            activity: &self.sections.activity,
            rows: &family.touches,
            feed: &family.feed,
            hidden_calls,
        })
    }
}

#[cfg(test)]
mod tests {
    use agent_filetree::config::Config;
    use agent_filetree::follow::Followed;
    use agent_filetree_core::{Activity, FEED_LINES, GitAction, Phase, Store};

    use super::*;
    use crate::app::tests::app_with_config;
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs::{self, ROOT};

    /// The kinds that show something when each is the only one listed.
    fn kinds_showing(shows: impl Fn(&ActivitySection) -> bool) -> Vec<Kind> {
        Kind::ALL
            .into_iter()
            .filter(|&kind| {
                shows(&ActivitySection {
                    kinds: vec![kind],
                    ..ActivitySection::default()
                })
            })
            .collect()
    }

    fn call(kind: Kind, phase: Phase) -> Activity {
        Activity {
            paths: vec![Path::new(ROOT).join("a.rs")],
            ..test_fs::activity("1", kind, phase)
        }
    }

    /// The start and the end records of a shell call that ran `commands` and wrote `a.rs`, as a
    /// redirect or `touch` does.
    fn shell_write(started_as: Kind, commands: &[&str]) -> (Activity, Vec<Activity>) {
        let commands: Vec<String> = commands.iter().map(ToString::to_string).collect();
        let started = Activity {
            commands: commands.clone(),
            ..test_fs::activity("1", started_as, Phase::Started)
        };
        let wrote = Activity {
            commands,
            ..call(Kind::Write, Phase::Succeeded)
        };

        (started, vec![wrote])
    }

    #[test]
    fn a_call_shows_under_its_kind_and_under_the_badge_it_leaves() {
        let plain = |kind| {
            (
                call(kind, Phase::Started),
                vec![call(kind, Phase::Succeeded)],
            )
        };
        let redirect = shell_write(Kind::Shell, &["echo x > a.rs"]);
        let status = shell_write(Kind::Git, &["touch a.rs", "git status"]);
        let mut commit = shell_write(Kind::Git, &["touch a.rs", "git commit"]);
        commit.1.push(Activity {
            kind: Kind::Git,
            git_action: Some(GitAction::Commit),
            ..commit.1[0].clone()
        });

        for (case, (started, ended), expected) in [
            ("a read", plain(Kind::Read), vec![Kind::Read]),
            ("a write", plain(Kind::Write), vec![Kind::Write]),
            ("a search", plain(Kind::Search), vec![Kind::Search]),
            ("a shell command", plain(Kind::Shell), vec![Kind::Shell]),
            ("a git command", plain(Kind::Git), vec![Kind::Git]),
            ("another tool", plain(Kind::Other), vec![Kind::Other]),
            ("a redirect", redirect, vec![Kind::Write, Kind::Shell]),
            ("a write, then git", status, vec![Kind::Write, Kind::Git]),
            (
                "a write, then a commit",
                commit,
                vec![Kind::Write, Kind::Git],
            ),
        ] {
            let mut store = Store::default();
            for record in std::iter::once(&started).chain(&ended) {
                store.apply(record);
            }

            let line = &store.family("ses_a").unwrap().feed[0];
            let showing = kinds_showing(|section| section.shows(line));
            assert_eq!(showing, expected, "{case}");
        }
    }

    #[test]
    fn a_shell_write_shows_only_under_its_own_kind_until_it_ends() {
        let (started, _) = shell_write(Kind::Shell, &["echo x > a.rs"]);
        let mut store = Store::default();
        store.apply(&started);

        let line = &store.family("ses_a").unwrap().feed[0];

        assert_eq!(kinds_showing(|section| section.shows(line)), [Kind::Shell]);
    }

    #[test]
    fn a_badge_shows_under_the_kinds_that_leave_it() {
        for (badge, expected) in [
            (Badge::Read, vec![Kind::Read]),
            (Badge::Edited, vec![Kind::Write]),
            (Badge::Created, vec![Kind::Write]),
            (Badge::Deleted, vec![Kind::Write]),
            (Badge::Committed, vec![Kind::Write, Kind::Git]),
            (Badge::Pushed, vec![Kind::Write, Kind::Git]),
        ] {
            let showing = kinds_showing(|section| section.shows_badge(badge));

            assert_eq!(showing, expected, "{badge:?}");
        }
    }

    /// The ids of the calls whose touches show on `a.rs` once `records` fold into an app that
    /// lists only writes.
    fn calls_shown_on_a_file(records: Vec<Activity>) -> Vec<String> {
        let fs = test_fs::fixture_fs();
        let mut app = app_with_config("[activity]\nkinds = [\"write\"]\n");
        for followed in [test_fs::shows("ses_a", ROOT), Followed::Activity(records)] {
            flow_for_event(&mut app, AppEvent::Followed(followed), &fs);
        }

        app.shown_touches()
            .unwrap()
            .within(&Path::new(ROOT).join("a.rs"))
            .map(|(_, touch)| touch.call_id.clone())
            .collect()
    }

    #[test]
    fn a_row_keeps_a_listed_calls_touch_beside_an_unlisted_calls() {
        let edit = call(Kind::Write, Phase::Started);
        let read = Activity {
            call_id: "2".into(),
            at: 1,
            ..call(Kind::Read, Phase::Started)
        };

        assert_eq!(calls_shown_on_a_file(vec![edit, read]), ["1"]);
    }

    #[test]
    fn a_touch_whose_line_left_the_feed_shows_whatever_its_kind() {
        let read = call(Kind::Read, Phase::Started);
        // One is unlisted, so the feed still holds a call to hide.
        let newer = (0..FEED_LINES).map(|n| {
            let kind = if n == 0 { Kind::Read } else { Kind::Write };
            test_fs::activity(&format!("newer {n}"), kind, Phase::Started)
        });

        let records = std::iter::once(read).chain(newer).collect();

        assert_eq!(calls_shown_on_a_file(records), ["1"]);
    }

    #[test]
    fn reads_the_activity_section() {
        for (text, expected) in [
            ("", Kind::ALL.to_vec()),
            ("[activity]\nkinds = []\n", vec![]),
            (
                "[activity]\nkinds = [\"git\", \"read\"]\n",
                vec![Kind::Git, Kind::Read],
            ),
        ] {
            let section = Config::new(text).section::<ActivitySection>().unwrap();

            assert_eq!(section.kinds, expected, "{text:?}");
        }
    }

    #[test]
    fn a_bad_kind_names_its_line() {
        let error = Config::new("[activity]\nkinds = [\"reads\"]\n")
            .section::<ActivitySection>()
            .unwrap_err()
            .to_string();

        assert!(error.contains("line 2"), "{error}");
        assert!(error.contains("reads"), "{error}");
    }
}
