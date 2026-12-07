//! The store, which folds each session family's Activity into what the companion draws: a
//! badge per file, the feed of recent calls, and each row's last touch for its shimmer. It
//! does no I/O and reads no clock; every time comes from the events.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};

use crate::{Activity, Agent, Gap, GitAction, Kind, Phase, WriteKind};

/// The most lines a family's feed keeps; the oldest falls off first.
pub const FEED_LINES: usize = 500;

/// The most session families the store keeps; it evicts the least recently used.
pub const FAMILIES: usize = 20;

/// Every session family's state, keyed by root session id.
#[derive(Debug, Default)]
pub struct Store {
    families: HashMap<String, Family>,
    shown: Option<String>,
    uses: u64,
}

/// What one session family did.
// ponytail: badges and shimmer grow with the files touched; drop shimmer touches past the
// fade window if that ever matters.
#[derive(Debug)]
pub struct Family {
    /// Each file's one badge.
    pub badges: BTreeMap<PathBuf, FileBadge>,
    /// Each row's last touch.
    pub shimmer: BTreeMap<PathBuf, Touch>,
    /// The newest calls, oldest first, at most [`FEED_LINES`].
    pub feed: VecDeque<FeedLine>,
    agent: Agent,
    used: u64,
}

/// What the family last did to a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Badge {
    Read,
    Edited,
    Created,
    Deleted,
    Committed,
    Pushed,
}

/// A file's badge and when it was last set, in epoch milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileBadge {
    pub badge: Badge,
    pub at: u64,
}

/// A row's last touch: what kind of call touched it, and when, in epoch milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Touch {
    pub kind: Kind,
    pub at: u64,
}

/// One call in the feed, its phases joined by call id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedLine {
    pub call_id: String,
    pub session_id: String,
    pub tool: String,
    pub kind: Kind,
    pub paths: Vec<PathBuf>,
    pub commands: Vec<String>,
    pub outcome: Outcome,
    /// The latest phase's time, in epoch milliseconds.
    pub at: u64,
}

/// Where a feed line's call stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    InProgress,
    Succeeded,
    Failed {
        error: Option<String>,
    },
    Denied {
        reason: Option<String>,
    },
    /// A Gap, or a switch to another family, came before the call finished.
    Unknown,
}

impl Store {
    /// Folds one Activity into its root session's family.
    pub fn apply(&mut self, activity: &Activity) {
        let root = &activity.root_session_id;
        if !self.families.contains_key(root) && self.families.len() == FAMILIES {
            self.evict();
        }

        self.uses += 1;
        let family = self.families.entry(root.clone()).or_insert_with(|| Family {
            badges: BTreeMap::new(),
            shimmer: BTreeMap::new(),
            feed: VecDeque::new(),
            agent: activity.agent,
            used: 0,
        });
        family.used = self.uses;
        family.record(activity);
        family.light(activity);
        if activity.phase == Phase::Succeeded {
            family.mark(activity);
        }
    }

    /// The family rooted at `root_session_id`, once it has activity.
    #[must_use]
    pub fn family(&self, root_session_id: &str) -> Option<&Family> {
        self.families.get(root_session_id)
    }

    /// Ends the calls in progress in every family of the Gap's agent, whose outcome the Gap
    /// may have lost.
    pub fn gap(&mut self, gap: &Gap) {
        for family in self.families.values_mut() {
            if family.agent == gap.agent {
                family.end_calls();
            }
        }
    }

    /// Shows the family of `root_session_id`, ending the calls in progress in the family it
    /// leaves.
    pub fn show(&mut self, root_session_id: &str) {
        if self.shown.as_deref() != Some(root_session_id) {
            if let Some(left) = self.shown.as_ref().and_then(|s| self.families.get_mut(s)) {
                left.end_calls();
            }
            self.shown = Some(root_session_id.to_owned());
        }

        self.uses += 1;
        if let Some(family) = self.families.get_mut(root_session_id) {
            family.used = self.uses;
        }
    }

    /// The shown family, once it has activity.
    #[must_use]
    pub fn shown(&self) -> Option<&Family> {
        self.families.get(self.shown.as_deref()?)
    }

    /// Drops the least recently used family other than the shown one.
    fn evict(&mut self) {
        let oldest = self
            .families
            .iter()
            .filter(|(root, _)| Some(root.as_str()) != self.shown.as_deref())
            .min_by_key(|(_, family)| family.used)
            .map(|(root, _)| root.clone());
        if let Some(root) = oldest {
            self.families.remove(&root);
        }
    }
}

impl Family {
    /// Sets every call still in progress to `Unknown`.
    fn end_calls(&mut self) {
        for line in &mut self.feed {
            if line.outcome == Outcome::InProgress {
                line.outcome = Outcome::Unknown;
            }
        }
    }

    /// Joins the record onto its call's newest feed line, or adds a line for it.
    fn record(&mut self, activity: &Activity) {
        // ponytail: scans up to FEED_LINES lines per record; index lines by call id if
        // profiling shows it.
        let joined = self
            .feed
            .iter()
            .rposition(|line| line.call_id == activity.call_id);
        let Some(index) = joined else {
            self.feed.push_back(FeedLine {
                call_id: activity.call_id.clone(),
                session_id: activity.session_id.clone(),
                tool: activity.tool.clone(),
                kind: activity.kind,
                paths: activity.paths.clone(),
                commands: activity.commands.clone(),
                outcome: outcome(activity).unwrap_or(Outcome::InProgress),
                at: activity.at,
            });
            if self.feed.len() > FEED_LINES {
                self.feed.pop_front();
            }
            return;
        };

        let line = &mut self.feed[index];
        if let Some(outcome) = outcome(activity) {
            line.outcome = outcome;
        }
        line.at = line.at.max(activity.at);
        append_missing(&mut line.paths, &activity.paths);
        append_missing(&mut line.commands, &activity.commands);
    }

    /// Lights the rows a started or succeeded record touches, keeping each row's later touch.
    fn light(&mut self, activity: &Activity) {
        if !matches!(activity.phase, Phase::Started | Phase::Succeeded) {
            return;
        }
        let touch = Touch {
            kind: activity.kind,
            at: activity.at,
        };
        for path in &activity.paths {
            let lit = self.shimmer.entry(path.clone()).or_insert(touch);
            if touch.at >= lit.at {
                *lit = touch;
            }
        }
    }

    /// Applies a succeeded record to its paths' badges; one older than a badge leaves it.
    fn mark(&mut self, activity: &Activity) {
        let at = activity.at;
        match (activity.write_kind, activity.git_action, activity.kind) {
            (Some(WriteKind::Moved), ..) => {
                if let [from, to] = activity.paths.as_slice() {
                    self.set(from, at, |_| Badge::Deleted);
                    self.set(to, at, |_| Badge::Created);
                }
            }
            (Some(WriteKind::Created), ..) => self.set_all(activity, |_| Badge::Created),
            (Some(WriteKind::Deleted), ..) => self.set_all(activity, |_| Badge::Deleted),
            (Some(WriteKind::Modified), ..) | (None, None, Kind::Write) => {
                self.set_all(activity, |old| match old {
                    Some(Badge::Created) => Badge::Created,
                    _ => Badge::Edited,
                });
            }
            (None, Some(GitAction::Commit), _) => self.set_all(activity, |_| Badge::Committed),
            (None, Some(GitAction::Push), _) => {
                for file in self.badges.values_mut() {
                    if file.badge == Badge::Committed && file.at <= at {
                        *file = FileBadge {
                            badge: Badge::Pushed,
                            at,
                        };
                    }
                }
            }
            (None, None, Kind::Read) => self.set_all(activity, |old| old.unwrap_or(Badge::Read)),
            _ => {}
        }
    }

    fn set_all(&mut self, activity: &Activity, badge: impl Fn(Option<Badge>) -> Badge) {
        for path in &activity.paths {
            self.set(path, activity.at, &badge);
        }
    }

    /// Sets `path`'s badge from its current one, unless the badge is newer than `at`.
    fn set(&mut self, path: &Path, at: u64, badge: impl Fn(Option<Badge>) -> Badge) {
        let old = self.badges.get(path);
        if old.is_some_and(|old| old.at > at) {
            return;
        }
        let badge = badge(old.map(|old| old.badge));
        self.badges
            .insert(path.to_path_buf(), FileBadge { badge, at });
    }
}

/// The outcome a finishing record sets; a started record sets none.
fn outcome(activity: &Activity) -> Option<Outcome> {
    match activity.phase {
        Phase::Started => None,
        Phase::Succeeded => Some(Outcome::Succeeded),
        Phase::Failed => Some(Outcome::Failed {
            error: activity.error.clone(),
        }),
        Phase::Denied => Some(Outcome::Denied {
            reason: activity.reason.clone(),
        }),
    }
}

fn append_missing<T: PartialEq + Clone>(into: &mut Vec<T>, from: &[T]) {
    for item in from {
        if !into.contains(item) {
            into.push(item.clone());
        }
    }
}
