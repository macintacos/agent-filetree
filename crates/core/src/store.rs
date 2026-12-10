//! The store, which folds each session family's Activity into what the companion draws: a
//! badge per file, the feed of recent calls, and each row's last touch, from its call's start to its end. It
//! does no I/O and reads no clock; every time comes from the events. Badges come out as if
//! each family's succeeded records were folded in time order, provided none arrives behind
//! more than `MARKS` newer ones; the feed keeps the order calls are first seen.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::{Activity, Agent, GitAction, Kind, Phase, WriteKind};

/// The most lines a family's feed keeps; the oldest falls off first.
pub const FEED_LINES: usize = 500;

/// The most succeeded records a family keeps for a refold. Hooks report an outcome at most a
/// few calls late, and a late record refolds the whole window on the UI loop, so the window
/// stays small.
pub const MARKS: usize = 64;

/// The most session families the store keeps; it evicts the least recently used.
pub const FAMILIES: usize = 20;

/// How long a touch whose call never ended reads as running, so a lost end record never keeps
/// a row busy.
pub const RIPPLE_CAP: Duration = Duration::from_secs(120);

/// Every session family's state, keyed by root session id.
#[derive(Debug, Default)]
pub struct Store {
    families: HashMap<String, Family>,
    /// The root of the family the companion shows, which eviction never drops.
    shown: Option<String>,
    /// A use counter, not a clock; each apply and show stamps the family's `used` with it.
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
    /// Whether older activity was left out when the family's history was loaded.
    pub truncated: bool,
    /// The agent of the family's first record; lost events end calls only in its agent's
    /// families.
    agent: Agent,
    /// `Store::uses` at the family's last apply or show; eviction drops the smallest.
    used: u64,
    marks: Marks,
}

/// A family's newest succeeded records, and the badges of those that left them.
#[derive(Debug, Default)]
struct Marks {
    /// At most [`MARKS`] records in `at` order, ties in arrival order.
    window: VecDeque<Activity>,
    /// The badges folded from every record that left `window` or arrived before it.
    settled: BTreeMap<PathBuf, FileBadge>,
}

/// Where [`Marks::place`] put a record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Placed {
    /// Already in the window; nothing changed.
    Repeat,
    /// After every record in the window.
    Newest,
    /// Inside the window, before a newer record.
    Late,
    /// Older than a full window, so folded straight into `settled`.
    BeforeWindow,
}

impl Marks {
    /// Inserts `activity` in `at` order unless it is a repeat, moving the oldest record into
    /// `settled` past [`MARKS`].
    fn place(&mut self, activity: &Activity) -> Placed {
        let same_at = self.window.partition_point(|mark| mark.at < activity.at);
        let end = self.window.partition_point(|mark| mark.at <= activity.at);
        if self.window.range(same_at..end).any(|mark| mark == activity) {
            return Placed::Repeat;
        }

        if end == 0 && self.window.len() == MARKS {
            apply_mark(&mut self.settled, activity);
            return Placed::BeforeWindow;
        }

        let placed = if end < self.window.len() {
            Placed::Late
        } else {
            Placed::Newest
        };
        self.window.insert(end, activity.clone());
        if self.window.len() > MARKS
            && let Some(oldest) = self.window.pop_front()
        {
            apply_mark(&mut self.settled, &oldest);
        }

        placed
    }

    /// The badges of `settled` with every record in the window folded on in order.
    fn refold(&self) -> BTreeMap<PathBuf, FileBadge> {
        let mut badges = self.settled.clone();
        for mark in &self.window {
            apply_mark(&mut badges, mark);
        }

        badges
    }
}

/// The one mark a file keeps for what the family did to it. A read never replaces another
/// badge, and an edit keeps a created file `Created`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Badge {
    Read,
    Edited,
    Created,
    Deleted,
    Committed,
    Pushed,
}

/// A file's badge, and when a succeeded call last touched the file, in epoch milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FileBadge {
    pub badge: Badge,
    pub at: u64,
}

/// A row's last touch: the call that touched it, from the call's first record of the row to
/// its end. Times are epoch milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Touch {
    /// From the call's first record of the row.
    pub kind: Kind,
    /// When the call first touched the row.
    pub at: u64,
    pub call_id: String,
    /// The badge the call leaves on the row; `None` for a search, shell or other call.
    pub badge: Option<Badge>,
    /// When the call's succeeded, failed or denied record came, or the touch's start when a
    /// Gap or a switch to another family ended it; `None` while it runs. Read it through
    /// [`Touch::ended_at`], which applies [`RIPPLE_CAP`].
    pub ended: Option<u64>,
}

impl Touch {
    /// When the touch's call ended: its end, or [`RIPPLE_CAP`] after its start while none has
    /// come.
    #[must_use]
    pub fn ended_at(&self) -> u64 {
        self.ended
            .unwrap_or_else(|| self.at.saturating_add(RIPPLE_CAP.as_secs() * 1_000))
    }

    /// Whether the touch's call still runs at `now`, in epoch milliseconds.
    #[must_use]
    pub fn is_running(&self, now: u64) -> bool {
        now < self.ended_at()
    }
}

/// One call in the feed, its phases joined by call id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedLine {
    pub call_id: String,
    /// From the call's first record.
    pub session_id: String,
    /// From the call's first record.
    pub tool: String,
    /// From the call's first record.
    pub kind: Kind,
    /// From the call's first record: the subagent's type, such as `explore`, when its agent
    /// reports one.
    pub agent_type: Option<String>,
    /// From the call's first record: the subagent that made the call — its agent id, or its
    /// session id when it ran in a child session; `None` for the root session's own calls.
    pub subagent: Option<String>,
    /// The first write kind any phase reported.
    pub write_kind: Option<WriteKind>,
    /// Every git action the call's phases named, in the order first seen.
    pub git_actions: Vec<GitAction>,
    /// Every path the call's phases named, in the order first seen.
    pub paths: Vec<PathBuf>,
    /// Every command the call's phases named, in the order first seen.
    pub commands: Vec<String>,
    pub outcome: Outcome,
    /// The latest phase's time, in epoch milliseconds.
    pub at: u64,
}

/// Where a feed line's call stands.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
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
    /// Folds one Activity into its root session's family. A new root first evicts the least
    /// recently used family other than the shown one once [`FAMILIES`] are held.
    ///
    /// Records may arrive out of time order: a succeeded record older than one already folded
    /// refolds its family's badges in time order, within the newest `MARKS` succeeded
    /// records. A new feed line still goes to the back, so the feed keeps the order calls are
    /// first seen. Folding a record again changes nothing, so history the store already holds
    /// can be replayed.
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
            truncated: false,
            agent: activity.agent,
            used: 0,
            marks: Marks::default(),
        });
        family.used = self.uses;

        family.record(activity);
        family.light(activity);
        family.mark(activity);
    }

    /// The family rooted at `root_session_id`, once it has activity.
    #[must_use]
    pub fn family(&self, root_session_id: &str) -> Option<&Family> {
        self.families.get(root_session_id)
    }

    /// Marks the family rooted at `root_session_id` as missing older activity. A no-op until
    /// the family has activity.
    pub fn mark_truncated(&mut self, root_session_id: &str) {
        if let Some(family) = self.families.get_mut(root_session_id) {
            family.truncated = true;
        }
    }

    /// Ends the calls in progress in every family of `agent`, whose events may have been lost.
    /// Call it for a Gap from a dropped event stream; a Gap for a commit whose files could not
    /// be read lost no events, so it never comes here.
    pub fn events_lost(&mut self, agent: Agent) {
        for family in self.families.values_mut() {
            if family.agent == agent {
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

    /// The root session id of the family shown, whether or not it has activity yet.
    #[must_use]
    pub fn shown_root(&self) -> Option<&str> {
        self.shown.as_deref()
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
    /// Sets every call still in progress to `Unknown`, and ends each running touch at its start.
    fn end_calls(&mut self) {
        for line in &mut self.feed {
            if line.outcome == Outcome::InProgress {
                line.outcome = Outcome::Unknown;
            }
        }

        for touch in self.shimmer.values_mut() {
            touch.ended = touch.ended.or(Some(touch.at));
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
                agent_type: activity.agent_type.clone(),
                subagent: activity.agent_id.clone().or_else(|| {
                    (activity.session_id != activity.root_session_id)
                        .then(|| activity.session_id.clone())
                }),
                write_kind: activity.write_kind,
                git_actions: activity.git_action.into_iter().collect(),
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
        line.write_kind = line.write_kind.or(activity.write_kind);
        append_missing(&mut line.git_actions, activity.git_action.as_slice());
        append_missing(&mut line.paths, &activity.paths);
        append_missing(&mut line.commands, &activity.commands);
    }

    /// Lights the rows a record names, one touch per row. A record of the row's own call keeps the
    /// touch's start and may refine its badge; another call's record takes the row unless it is
    /// older than the touch. A succeeded, failed or denied record then ends every touch of its
    /// call at its own time.
    fn light(&mut self, activity: &Activity) {
        for (index, path) in activity.paths.iter().enumerate() {
            let badge = badge_on(activity, index);
            match self.shimmer.get_mut(path) {
                Some(touch) if touch.call_id == activity.call_id => {
                    touch.at = touch.at.min(activity.at);
                    touch.badge = badge.or(touch.badge);
                }
                Some(touch) if touch.at > activity.at => {}
                _ => {
                    self.shimmer.insert(
                        path.clone(),
                        Touch {
                            kind: activity.kind,
                            at: activity.at,
                            call_id: activity.call_id.clone(),
                            badge,
                            ended: None,
                        },
                    );
                }
            }
        }

        if activity.phase != Phase::Started {
            // ponytail: scans every touch per end record; index touches by call id if profiling
            // shows it.
            for touch in self
                .shimmer
                .values_mut()
                .filter(|touch| touch.call_id == activity.call_id)
            {
                touch.ended = Some(
                    touch
                        .ended
                        .map_or(activity.at, |ended| ended.max(activity.at)),
                );
            }
        }
    }

    /// Folds a succeeded record into the badges. A record older than the newest mark refolds
    /// every mark in time order; a record already marked changes nothing.
    fn mark(&mut self, activity: &Activity) {
        if activity.phase != Phase::Succeeded {
            return;
        }

        match self.marks.place(activity) {
            Placed::Repeat => {}
            Placed::Late => self.badges = self.marks.refold(),
            // ponytail: a record older than the whole window folds against the newer badges
            // rather than in time order; widen MARKS if hooks lag further.
            Placed::Newest | Placed::BeforeWindow => apply_mark(&mut self.badges, activity),
        }
    }
}

/// Applies a succeeded record to the badges it changes: its own paths, or every committed
/// file for a push. A record older than a badge leaves it.
fn apply_mark(badges: &mut BTreeMap<PathBuf, FileBadge>, activity: &Activity) {
    let at = activity.at;
    if (activity.write_kind, activity.git_action) == (None, Some(GitAction::Push)) {
        for file in badges.values_mut() {
            if file.badge == Badge::Committed && file.at <= at {
                *file = FileBadge {
                    badge: Badge::Pushed,
                    at,
                };
            }
        }
        return;
    }

    for (index, path) in activity.paths.iter().enumerate() {
        if let Some(new) = badge_on(activity, index) {
            set(badges, path, at, |old| kept(old, new));
        }
    }
}

/// The badge `activity` leaves on its `index`th path when the file has none: what a succeeded
/// record folds into the badges, and what the record's touch carries.
fn badge_on(activity: &Activity, index: usize) -> Option<Badge> {
    match (activity.write_kind, activity.git_action, activity.kind) {
        (Some(WriteKind::Moved), ..) => match (activity.paths.len(), index) {
            (2, 0) => Some(Badge::Deleted),
            (2, 1) => Some(Badge::Created),
            _ => None,
        },
        (Some(WriteKind::Created), ..) => Some(Badge::Created),
        (Some(WriteKind::Deleted), ..) => Some(Badge::Deleted),
        (Some(WriteKind::Modified), ..) | (None, None, Kind::Write) => Some(Badge::Edited),
        (None, Some(GitAction::Commit), _) => Some(Badge::Committed),
        (None, None, Kind::Read) => Some(Badge::Read),
        (
            None,
            Some(
                GitAction::Push
                | GitAction::Switch
                | GitAction::Checkout
                | GitAction::PrCreate
                | GitAction::PrMerge,
            ),
            _,
        )
        | (None, None, Kind::Search | Kind::Shell | Kind::Git | Kind::Other) => None,
    }
}

/// The badge a file keeps when a record leaves `new` on it: a read never replaces another
/// badge, and an edit keeps a created file `Created`.
fn kept(old: Option<Badge>, new: Badge) -> Badge {
    match (old, new) {
        (Some(old), Badge::Read) => old,
        (Some(Badge::Created), Badge::Edited) => Badge::Created,
        _ => new,
    }
}

/// Sets `path`'s badge from its current one, unless the badge is newer than `at`.
fn set(
    badges: &mut BTreeMap<PathBuf, FileBadge>,
    path: &Path,
    at: u64,
    badge: impl Fn(Option<Badge>) -> Badge,
) {
    let old = badges.get(path);
    if old.is_some_and(|old| old.at > at) {
        return;
    }

    let badge = badge(old.map(|old| old.badge));
    badges.insert(path.to_path_buf(), FileBadge { badge, at });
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
