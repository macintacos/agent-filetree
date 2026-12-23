//! Which kinds of the agent's calls the feed and the tree show.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use agent_filetree::config::Section;
use agent_filetree::shell;
use agent_filetree_core::{Badge, FeedLine, FileBadge, Kind, Touch};
use serde::Deserialize;

use super::App;

/// `[activity]`: which kinds of call the feed and the tree show.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct ActivitySection {
    pub kinds: Vec<Kind>,
}

impl Default for ActivitySection {
    fn default() -> Self {
        Self {
            kinds: vec![
                Kind::Read,
                Kind::Write,
                Kind::Search,
                Kind::Shell,
                Kind::Git,
                Kind::Other,
            ],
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

    /// Whether `line` shows: the badge it leaves is shown, or the kind its call ran as is listed.
    pub(super) fn shows(&self, line: &FeedLine) -> bool {
        line.badge.is_some_and(|badge| self.shows_badge(badge)) || self.lists(ran_as(line))
    }

    /// Whether the tree shows `badge`. A committed file was usually written first, so `write`
    /// keeps its badge too.
    pub(super) fn shows_badge(&self, badge: Badge) -> bool {
        match badge {
            Badge::Read => self.lists(Kind::Read),
            Badge::Edited | Badge::Created | Badge::Deleted => self.lists(Kind::Write),
            Badge::Committed | Badge::Pushed => self.lists(Kind::Write) || self.lists(Kind::Git),
        }
    }
}

/// The kind `line`'s call started as. A shell call loaded from history can begin with the write
/// it made, so its commands say whether it ran git, as the adapters decide for a live call.
fn ran_as(line: &FeedLine) -> Kind {
    if line.kind != Kind::Write || line.commands.is_empty() {
        return line.kind;
    }

    let ran_git = line
        .commands
        .iter()
        .flat_map(|command| shell::parse(command, Path::new("/")))
        .any(|sub| sub.runs_git);
    if ran_git { Kind::Git } else { Kind::Shell }
}

impl App {
    /// The shown family's badges that `[activity] kinds` shows, by absolute path; borrowed while
    /// it hides none.
    pub fn shown_badges(&self) -> Option<Cow<'_, BTreeMap<PathBuf, FileBadge>>> {
        let badges = &self.shown_family()?.badges;
        let is_shown = |file: &FileBadge| self.sections.activity.shows_badge(file.badge);
        if badges.values().all(is_shown) {
            return Some(Cow::Borrowed(badges));
        }

        let shown = badges
            .iter()
            .filter(|(_, file)| is_shown(file))
            .map(|(path, file)| (path.clone(), *file))
            .collect();

        Some(Cow::Owned(shown))
    }

    // ponytail: the store drops a row's ended touch when a newer one starts, so an unlisted read
    // straight after a listed write can cut the write's ripple short; put a kind on `Touch` if
    // that shows.
    /// The shown family's touches by absolute path, less those of calls the feed holds and
    /// `[activity] kinds` hides; borrowed while it hides none.
    pub(super) fn shown_touches(&self) -> Option<Cow<'_, BTreeMap<PathBuf, Vec<Touch>>>> {
        let family = self.shown_family()?;
        let hidden_calls: HashSet<&str> = family
            .feed
            .iter()
            .filter(|line| !self.sections.activity.shows(line))
            .map(|line| line.call_id.as_str())
            .collect();
        if hidden_calls.is_empty() {
            return Some(Cow::Borrowed(&family.touches));
        }

        let shown = family
            .touches
            .iter()
            .filter_map(|(path, row)| {
                let row: Vec<Touch> = row
                    .iter()
                    .filter(|touch| !hidden_calls.contains(touch.call_id.as_str()))
                    .cloned()
                    .collect();
                (!row.is_empty()).then(|| (path.clone(), row))
            })
            .collect();

        Some(Cow::Owned(shown))
    }
}

#[cfg(test)]
mod tests {
    use agent_filetree::config::Config;
    use agent_filetree_core::{Activity, GitAction, Phase, Store};

    use super::*;
    use crate::test_fs::{self, ROOT};

    const KINDS: [Kind; 6] = [
        Kind::Read,
        Kind::Write,
        Kind::Search,
        Kind::Shell,
        Kind::Git,
        Kind::Other,
    ];

    /// The kinds that show something when each is the only one listed.
    fn kinds_showing(shows: impl Fn(&ActivitySection) -> bool) -> Vec<Kind> {
        KINDS
            .into_iter()
            .filter(|&kind| shows(&ActivitySection { kinds: vec![kind] }))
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
            let every_record: Vec<&Activity> = std::iter::once(&started).chain(&ended).collect();
            let end_records = ended.iter().collect();

            for (seen, records) in [("live", every_record), ("from history", end_records)] {
                let mut store = Store::default();
                for record in records {
                    store.apply(record);
                }

                let line = &store.family("ses_a").unwrap().feed[0];
                let showing = kinds_showing(|section| section.shows(line));
                assert_eq!(showing, expected, "{case}, {seen}");
            }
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

    #[test]
    fn reads_the_activity_section() {
        for (text, expected) in [
            ("", KINDS.to_vec()),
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
