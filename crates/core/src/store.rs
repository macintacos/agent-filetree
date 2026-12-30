//! The store, which folds each session family's Activity into what the companion draws: a
//! badge per file, the feed of recent calls, and each row's touches, one per call, from the
//! call's start to its end. It does no I/O and reads no clock; every time comes from the events.
//! Badges come out as if each family's succeeded records were folded in time order, provided
//! none arrives behind more than `MARKS` newer ones; the feed keeps the order calls are first
//! seen.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::hash::Hash;
use std::path::PathBuf;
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

/// The most files a record reveals when its call only finds or names them: a search can name
/// hundreds that the agent never opens.
pub const FOUND_REVEALED: usize = 10;

/// How long a touch whose call never ended reads as running, so a lost end record never keeps
/// a row busy.
pub const RUN_CAP: Duration = Duration::from_millis(RUN_CAP_MS);
const RUN_CAP_MS: u64 = 120_000;

/// How long a row holds an ended touch once newer calls start on it. The companion asserts as it
/// compiles that no light's glow outlasts this, so a quick next call never cuts one short.
pub const LIT_FOR: Duration = Duration::from_millis(LIT_FOR_MS);
const LIT_FOR_MS: u64 = 12_000;

/// The most ended touches a row holds, however quickly its calls come.
pub const ENDED_TOUCHES: usize = 8;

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
// ponytail: badges and touches grow with the files touched; drop rows whose touches all ended
// past [`RUN_CAP`] if that ever matters.
#[derive(Debug)]
pub struct Family {
    /// What the family did to each file.
    pub badges: BTreeMap<PathBuf, FileBadge>,
    /// Each row's touches, one per call: every one still running when the newest started, and the
    /// last [`ENDED_TOUCHES`] of those that ended at most [`LIT_FOR`] before.
    pub touches: BTreeMap<PathBuf, Vec<Touch>>,
    /// The newest calls, oldest first, at most [`FEED_LINES`].
    pub feed: VecDeque<FeedLine>,
    /// Whether `feed` is missing older calls: left out when the family's history was loaded, or
    /// dropped past [`FEED_LINES`].
    pub truncated: bool,
    /// When each of the family's turns ended, in epoch milliseconds.
    turn_ends: BTreeSet<u64>,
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
    /// At most [`MARKS`] records in `at` order, ties in the order last delivered, none held
    /// twice.
    window: VecDeque<Activity>,
    /// The badges folded from every record that left `window` or arrived before it.
    settled: BTreeMap<PathBuf, FileBadge>,
}

/// Where [`Marks::place`] put a record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Placed {
    /// Already in the window, last among the records of its time; nothing changed.
    Repeat,
    /// After every record in the window.
    Newest,
    /// Inside the window before a newer record, or moved within it; the badges need a refold.
    Late,
    /// Older than a full window, so folded straight into `settled`.
    BeforeWindow,
}

impl Marks {
    /// Inserts `activity` in `at` order, moving the oldest record into `settled` past
    /// [`MARKS`]. A record already held moves last among those of its time instead, so a step
    /// its call ran again counts where it last ran, and replaying every record of that time
    /// restores the same order.
    fn place(&mut self, activity: &Activity) -> Placed {
        let same_at = self.window.partition_point(|mark| mark.at < activity.at);
        let end = self.window.partition_point(|mark| mark.at <= activity.at);
        if let Some(held_index) =
            (same_at..end).find(|&index| redelivers(&self.window[index], activity))
        {
            if held_index + 1 == end {
                return Placed::Repeat;
            }

            self.window.make_contiguous()[held_index..end].rotate_left(1);
            return Placed::Late;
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

/// Whether `again` delivers `held` again. A commit's files are looked up on each delivery, so
/// one whose lookup failed this time still matches.
fn redelivers(held: &Activity, again: &Activity) -> bool {
    let unread_commit = again.git_action == Some(GitAction::Commit) && again.paths.is_empty();

    held == again
        || unread_commit
            && *held
                == Activity {
                    paths: held.paths.clone(),
                    ..again.clone()
                }
}

/// A kind of thing the family did to a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Badge {
    Read,
    Edited,
    Created,
    Deleted,
    Committed,
    Pushed,
}

/// What succeeded calls did to a file, and when they last touched it. Times are epoch
/// milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FileBadge {
    /// The one badge that sums up the file. A read never replaces another, and an edit keeps a
    /// created file `Created`; `done` has them all.
    pub badge: Badge,
    /// The last touch, a read included.
    pub at: u64,
    /// The last touch that wrote, created or deleted the file; `None` while none did.
    pub changed_at: Option<u64>,
    /// Where the last touch moved the file; `None` when it did anything else.
    pub moved_to: Option<PathBuf>,
    /// Each kind of thing calls did to the file. A push takes the place of the commit it sends.
    pub done: Done,
}

/// Each kind of thing done, once, with when it was last done in epoch milliseconds, the last one
/// last.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Done(Vec<(Badge, u64)>);

impl Done {
    /// Notes that `badge` was done at `at`, after what was noted at the same time.
    pub fn note(&mut self, badge: Badge, at: u64) {
        let known = self.0.iter().position(|&(known, _)| known == badge);
        let at = known.map_or(at, |index| self.0.remove(index).1.max(at));

        let end = self.0.partition_point(|&(_, noted)| noted <= at);
        self.0.insert(end, (badge, at));
    }

    /// Puts a push at `at` in the place of the commit it sends, if there is one by then.
    fn push_commit(&mut self, at: u64) {
        let is_sent = |&(badge, noted): &(Badge, u64)| badge == Badge::Committed && noted <= at;
        if let Some(index) = self.0.iter().position(is_sent) {
            self.0.remove(index);
            self.note(Badge::Pushed, at);
        }
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = (Badge, u64)> + '_ {
        self.0.iter().copied()
    }
}

/// One call's touch of a row, from the call's first record of the row to its end. Times are
/// epoch milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Touch {
    /// When the call first touched the row.
    pub at: u64,
    pub call_id: String,
    /// The badge the call leaves on the row, by the rule the badges fold with: what it would
    /// leave while it runs, and `None` once it fails, is denied, or is still running when its
    /// turn ends, or for a call that badges nothing, such as a search, a shell command that only
    /// runs the files it names, or a push, switch, checkout or PR call.
    pub badge: Option<Badge>,
    /// Whether a closed folder opens to show the row: the call read, changed or committed the file,
    /// even if it failed, or [`Store::files_changed`] added it, or it is among the first
    /// [`FOUND_REVEALED`] the call found or named.
    pub reveals: bool,
    /// Where the call moved the file; `None` when it did anything else.
    pub moved_to: Option<PathBuf>,
    /// The call's latest end record's time, or the touch's start once a Gap or a switch to
    /// another family ended it, or the turn's end once a turn end ended it.
    ended: Option<u64>,
}

impl Touch {
    /// A touch of `call_id` from `at`, running until its call ends.
    #[must_use]
    pub fn started(at: u64, call_id: String) -> Self {
        Self {
            at,
            call_id,
            badge: None,
            reveals: false,
            moved_to: None,
            ended: None,
        }
    }

    /// When the touch's call ends, in epoch milliseconds: its recorded end, or [`RUN_CAP`]
    /// after its start while it has none.
    #[must_use]
    pub fn ended_at(&self) -> u64 {
        self.ended
            .unwrap_or_else(|| self.at.saturating_add(RUN_CAP_MS))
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
    /// The first subagent type any phase reported, such as `explore`.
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
    /// The first SHA the call's commits printed; `None` when it made none or the SHA is unknown.
    pub commit: Option<String>,
    /// The badge the call leaves, folded in arrival order as if every path it names were one
    /// file: a patch that edits one file, then deletes another reads `Deleted`, and a commit the
    /// same call pushes reads `Pushed`. While the call runs, the badge it would leave. `None` for
    /// a call that badges nothing, fails, is denied, or is cut off by its turn's end; a Gap or a
    /// switch to another family leaves it. It is the call's own, so a read is `Read` on a file
    /// whose badge stays `Edited`.
    pub badge: Option<Badge>,
    pub outcome: Outcome,
    /// The earliest phase's time, in epoch milliseconds: when the call started, or when it ended
    /// if no start was seen.
    pub started_at: u64,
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
    /// A Gap, a switch to another family, or the end of its turn came before the call finished.
    Unknown,
}

impl Store {
    /// Folds one Activity into its root session's family. A new root first evicts the least
    /// recently used family other than the shown one once [`FAMILIES`] are held.
    ///
    /// Records may arrive out of time order: a succeeded record older than one already folded
    /// refolds its family's badges in time order, within the newest `MARKS` succeeded
    /// records. A new feed line still goes to the back, so the feed keeps the order calls are
    /// first seen. Folding a family's records again, in order, changes nothing, so history the
    /// store already holds can be replayed.
    pub fn apply(&mut self, activity: &Activity) {
        let root = &activity.root_session_id;
        if !self.families.contains_key(root) && self.families.len() == FAMILIES {
            self.evict();
        }

        self.uses += 1;
        let family = self.families.entry(root.clone()).or_insert_with(|| Family {
            badges: BTreeMap::new(),
            touches: BTreeMap::new(),
            feed: VecDeque::new(),
            truncated: false,
            turn_ends: BTreeSet::new(),
            agent: activity.agent,
            used: 0,
            marks: Marks::default(),
        });
        family.used = self.uses;

        family.record(activity);
        family.light(activity);
        family.mark(activity);
        family.end_late_start(activity);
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

    /// Adds `files`, seen to change at `at` while the shown family's call `call_id` ran or just
    /// after it, to that call. Each gets a touch with no badge, since something else may have changed
    /// it, which ends with the call, or at once when that has ended. A closed folder opens to show
    /// each.
    pub fn files_changed(&mut self, call_id: &str, files: &[PathBuf], at: u64) {
        let shown = self.shown.as_ref();
        if let Some(family) = shown.and_then(|root| self.families.get_mut(root)) {
            family.files_changed(call_id, files, at);
        }
    }

    /// Adds a change at or below each of `paths`, seen as [`Store::files_changed`]'s are, to the
    /// call `call_id`: a touch that opens no folder, and that the call's line does not name.
    pub fn changed_below(&mut self, call_id: &str, paths: &BTreeSet<PathBuf>, at: u64) {
        let shown = self.shown.as_ref();
        if let Some(family) = shown.and_then(|root| self.families.get_mut(root)) {
            family.changed_below(call_id, paths, at);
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

    /// Records that a turn of the family rooted at `root_session_id` ended at `at`, in epoch
    /// milliseconds, and ends the calls a Claude Code turn left running; a no-op until the family
    /// has activity.
    pub fn turn_ended(&mut self, root_session_id: &str, at: u64) {
        if let Some(family) = self.families.get_mut(root_session_id) {
            family.end_turn(at);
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
    /// When the turn of the root session's newest call began: at the last turn end before that
    /// call, in epoch milliseconds, so the last turn's work still counts while the agent is idle.
    /// `None` while that turn is the family's first. A subagent can work past the end of the turn
    /// that started it, so its calls count only while the feed holds none of the root's.
    #[must_use]
    pub fn turn_start(&self) -> Option<u64> {
        let newest_call = self
            .feed
            .iter()
            .max_by_key(|line| (line.subagent.is_none(), line.started_at))?;

        self.turn_ends
            .range(..newest_call.started_at)
            .next_back()
            .copied()
    }

    /// When the family's last turn ended, in epoch milliseconds.
    #[must_use]
    pub fn last_turn_end(&self) -> Option<u64> {
        self.turn_ends.last().copied()
    }

    /// Sets every call still in progress to `Unknown`, and ends each running touch at its start.
    fn end_calls(&mut self) {
        for line in &mut self.feed {
            if line.outcome == Outcome::InProgress {
                line.outcome = Outcome::Unknown;
            }
        }

        for touch in self.touches.values_mut().flatten() {
            touch.ended = touch.ended.or(Some(touch.at));
        }
    }

    /// Records the turn's end, and ends the calls it left running.
    fn end_turn(&mut self, at: u64) {
        self.turn_ends.insert(at);
        self.end_running(at);
    }

    /// Ends a call whose start is folded after its turn's end, because [`Self::end_turn`] ends only
    /// the calls folded before it.
    // ponytail: scans every line and touch per late start, and misses a start stamped after its
    // turn's end or first in its session; the next turn end closes those.
    fn end_late_start(&mut self, activity: &Activity) {
        if activity.phase != Phase::Started {
            return;
        }

        if let Some(&ended) = self.turn_ends.range(activity.at..).next() {
            self.end_running(ended);
        }
    }

    /// In a Claude Code family, sets every call still in progress that started by `at` to
    /// `Unknown` with no badge, and ends each touch with no recorded end that started by `at` and
    /// still runs at `at`, at `at`, with no badge: a call with no end record by its turn's end is
    /// taken as refused or interrupted; a late end record still sets its outcome and badge.
    // ponytail: also ends a background subagent's call in flight at the boundary; scope it by
    // agent if that shows.
    fn end_running(&mut self, at: u64) {
        // OpenCode ends a refused or interrupted call itself, so one still running at its root's
        // turn end is a background subagent's.
        if self.agent == Agent::Opencode {
            return;
        }

        for line in &mut self.feed {
            if line.outcome == Outcome::InProgress && line.at <= at {
                line.outcome = Outcome::Unknown;
                line.badge = None;
            }
        }

        for touch in self.touches.values_mut().flatten() {
            if touch.ended.is_none() && touch.at <= at && touch.is_running(at) {
                touch.ended = Some(at);
                touch.badge = None;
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
                agent_type: activity.agent_type.clone(),
                subagent: activity.agent_id.clone().or_else(|| {
                    (activity.session_id != activity.root_session_id)
                        .then(|| activity.session_id.clone())
                }),
                write_kind: activity.write_kind,
                git_actions: activity.git_action.into_iter().collect(),
                paths: activity.paths.clone(),
                commands: activity.commands.clone(),
                commit: activity.commit.clone(),
                badge: call_badge(None, activity),
                outcome: outcome(activity).unwrap_or(Outcome::InProgress),
                started_at: activity.at,
                at: activity.at,
            });
            if self.feed.len() > FEED_LINES {
                self.feed.pop_front();
                self.truncated = true;
            }
            return;
        };

        let line = &mut self.feed[index];
        if let Some(outcome) = outcome(activity) {
            line.outcome = outcome;
        }

        // A replayed start must not change the badge a finished call left.
        let replayed_start =
            activity.phase == Phase::Started && line.outcome != Outcome::InProgress;
        if !replayed_start {
            line.badge = call_badge(line.badge, activity);
        }

        line.started_at = line.started_at.min(activity.at);
        line.at = line.at.max(activity.at);

        line.write_kind = line.write_kind.or(activity.write_kind);
        if line.agent_type.is_none() {
            line.agent_type.clone_from(&activity.agent_type);
        }
        if line.commit.is_none() {
            line.commit.clone_from(&activity.commit);
        }

        append_missing(&mut line.git_actions, activity.git_action.as_slice());
        append_missing(&mut line.paths, &activity.paths);
        append_missing(&mut line.commands, &activity.commands);
    }

    /// Lights the rows a record names, one touch per call. A record of a call the row already
    /// holds keeps the earlier start and may refine its badge, though a start record only fills
    /// an empty one, and only while the touch runs. Another call's record adds its own touch,
    /// unless it starts a call that already finished, as a replayed start does. A succeeded,
    /// failed or denied record then ends every touch of its call, and each row the record names
    /// drops the touches [too old to be lit](drop_dark).
    fn light(&mut self, activity: &Activity) {
        let replayed_start =
            activity.phase == Phase::Started && self.has_finished(&activity.call_id);
        for (index, path) in activity.paths.iter().enumerate() {
            let badge = badge_on(activity, index);
            let moved_to = moved_to(activity, index);
            let reveals = badge.is_some() || index < FOUND_REVEALED;
            let held = self
                .touches
                .get_mut(path)
                .into_iter()
                .flatten()
                .find(|touch| touch.call_id == activity.call_id);
            match held {
                Some(touch) => {
                    touch.at = touch.at.min(activity.at);
                    touch.reveals |= reveals;
                    if activity.phase != Phase::Started && badge.is_some() {
                        touch.moved_to = moved_to.cloned();
                    }
                    touch.badge = if activity.phase == Phase::Started {
                        if touch.ended.is_none() {
                            touch.badge.or(badge)
                        } else {
                            touch.badge
                        }
                    } else {
                        badge.or(touch.badge)
                    };
                }
                None if replayed_start => {}
                None => self.touches.entry(path.clone()).or_default().push(Touch {
                    badge,
                    reveals,
                    moved_to: moved_to.cloned(),
                    ..Touch::started(activity.at, activity.call_id.clone())
                }),
            }
        }

        if activity.phase != Phase::Started {
            self.end_call(activity);
        }

        for path in &activity.paths {
            if let Some(row) = self.touches.get_mut(path) {
                drop_dark(row);
            }
        }
    }

    /// See [`Store::files_changed`].
    fn files_changed(&mut self, call_id: &str, files: &[PathBuf], at: u64) {
        let Some(line) = newest_line(&mut self.feed, call_id) else {
            return;
        };

        let ended = late_end(line, at);
        for file in files {
            if line.paths.contains(file) {
                continue;
            }
            line.paths.push(file.clone());

            let row = self.touches.entry(file.clone()).or_default();
            row.push(Touch {
                reveals: true,
                ended,
                ..Touch::started(at, call_id.to_owned())
            });
            drop_dark(row);
        }
    }

    /// See [`Store::changed_below`].
    fn changed_below(&mut self, call_id: &str, paths: &BTreeSet<PathBuf>, at: u64) {
        let Some(line) = newest_line(&mut self.feed, call_id) else {
            return;
        };

        let ended = late_end(line, at);
        for path in paths {
            let row = self.touches.entry(path.clone()).or_default();
            if row.iter().any(|touch| touch.call_id == call_id) {
                continue;
            }
            row.push(Touch {
                ended,
                ..Touch::started(at, call_id.to_owned())
            });
            drop_dark(row);
        }
    }

    // ponytail: scans up to FEED_LINES lines per start record, and a call whose line has fallen
    // off the feed counts as unfinished; index lines by call id if that matters.
    /// Whether the feed holds `call_id`'s line with an outcome other than `InProgress`.
    fn has_finished(&self, call_id: &str) -> bool {
        self.feed
            .iter()
            .rev()
            .find(|line| line.call_id == call_id)
            .is_some_and(|line| line.outcome != Outcome::InProgress)
    }

    /// Ends every touch of the end record's call at its time, unless a later end already came,
    /// and clears their badges when the call failed or was denied.
    fn end_call(&mut self, end: &Activity) {
        // ponytail: scans every touch per end record; index touches by call id if profiling
        // shows it.
        for touch in self
            .touches
            .values_mut()
            .flatten()
            .filter(|touch| touch.call_id == end.call_id)
        {
            touch.ended = touch.ended.max(Some(end.at));
            if matches!(end.phase, Phase::Failed | Phase::Denied) {
                touch.badge = None;
            }
        }
    }

    /// The files and folders that `call_id` started to delete.
    // shortcut: scans every touch, index touches by call id if profiling shows it.
    fn started_deletes(&self, call_id: &str) -> Vec<PathBuf> {
        let is_started_delete = |touch: &Touch| {
            // A file the call moved away has the badge too, but was not deleted.
            touch.call_id == call_id
                && touch.badge == Some(Badge::Deleted)
                && touch.moved_to.is_none()
        };

        self.touches
            .iter()
            .filter(|(_, row)| row.iter().any(is_started_delete))
            .map(|(path, _)| path.clone())
            .collect()
    }

    /// Folds a succeeded record into the badges, one that [says its call's started deletes
    /// happened](Activity::ends_started_deletes) with their paths. A record older than the newest
    /// mark, or one that moves a mark already held, refolds every mark in time order; one already
    /// marked last among its time's records changes nothing.
    fn mark(&mut self, activity: &Activity) {
        if activity.phase != Phase::Succeeded {
            return;
        }

        let delete_with_paths;
        let activity = if activity.ends_started_deletes() {
            delete_with_paths = Activity {
                paths: self.started_deletes(&activity.call_id),
                ..activity.clone()
            };
            &delete_with_paths
        } else {
            activity
        };

        match self.marks.place(activity) {
            Placed::Repeat => {}
            Placed::Late => self.badges = self.marks.refold(),
            // ponytail: a record older than the whole window folds against the newer badges
            // rather than in time order; widen MARKS if hooks lag further.
            Placed::Newest | Placed::BeforeWindow => apply_mark(&mut self.badges, activity),
        }
    }
}

/// The newest line of the call `call_id`. It takes the feed alone, so a caller can still change the
/// family's touches while it holds the line.
fn newest_line<'a>(feed: &'a mut VecDeque<FeedLine>, call_id: &str) -> Option<&'a mut FeedLine> {
    feed.iter_mut().rev().find(|line| line.call_id == call_id)
}

/// When a touch seen at `at` ends if its call, whose line is `line`, is already over: at once.
/// `None` while the call runs.
fn late_end(line: &FeedLine, at: u64) -> Option<u64> {
    (line.outcome != Outcome::InProgress).then_some(at)
}

/// Applies a succeeded record to the badges it changes: its own paths, or every committed
/// file for a push. A record older than a badge leaves it.
fn apply_mark(badges: &mut BTreeMap<PathBuf, FileBadge>, activity: &Activity) {
    if is_push(activity) {
        for file in badges.values_mut() {
            file.done.push_commit(activity.at);
            if file.badge == Badge::Committed && file.at <= activity.at {
                file.badge = Badge::Pushed;
                file.at = activity.at;
            }
        }
        return;
    }

    for index in 0..activity.paths.len() {
        set(badges, activity, index);
    }
}

/// Whether the record is a push, which badges no path of its own but promotes what was committed.
fn is_push(activity: &Activity) -> bool {
    (activity.write_kind, activity.git_action) == (None, Some(GitAction::Push))
}

/// The badge `activity` leaves on its `index`th path when the file has none: what a succeeded
/// record folds into the badges, what the record's touch carries, and what [`call_badge`] folds
/// into its feed line.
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

/// Where a call that has moved a file put it, when `activity`'s `index`th path is where it was.
fn moved_to(activity: &Activity, index: usize) -> Option<&PathBuf> {
    let has_moved =
        activity.write_kind == Some(WriteKind::Moved) && activity.phase == Phase::Succeeded;

    match activity.paths.as_slice() {
        [_, to] if has_moved && index == 0 => Some(to),
        _ => None,
    }
}

/// The badge a call holding `old` leaves once `activity` joins it, by [`kept`]'s precedence
/// across every path the record names; a push promotes the call's own commit. `None` once it
/// fails or is denied.
fn call_badge(old: Option<Badge>, activity: &Activity) -> Option<Badge> {
    if matches!(activity.phase, Phase::Failed | Phase::Denied) {
        return None;
    }

    if is_push(activity) && old == Some(Badge::Committed) {
        return Some(Badge::Pushed);
    }

    (0..activity.paths.len())
        .filter_map(|index| badge_on(activity, index))
        .fold(old, |old, new| Some(kept(old, new)))
}

/// The badge a file keeps when a record leaves `new` on it, by [`FileBadge::badge`]'s precedence.
fn kept(old: Option<Badge>, new: Badge) -> Badge {
    match (old, new) {
        (Some(old), Badge::Read) => old,
        (Some(Badge::Created), Badge::Edited) => Badge::Created,
        _ => new,
    }
}

/// Leaves [`badge_on`]'s badge on `activity`'s `index`th path by [`kept`]'s precedence, unless the
/// path's badge is newer.
fn set(badges: &mut BTreeMap<PathBuf, FileBadge>, activity: &Activity, index: usize) {
    let Some(new) = badge_on(activity, index) else {
        return;
    };
    let (path, at) = (&activity.paths[index], activity.at);
    let old = badges.get(path);
    if old.is_some_and(|old| old.at > at) {
        return;
    }

    let mut file = FileBadge {
        badge: kept(old.map(|old| old.badge), new),
        at,
        changed_at: match new {
            Badge::Edited | Badge::Created | Badge::Deleted => Some(at),
            Badge::Read | Badge::Committed | Badge::Pushed => old.and_then(|old| old.changed_at),
        },
        moved_to: moved_to(activity, index).cloned(),
        done: old.map_or_default(|old| old.done.clone()),
    };
    file.done.note(new, at);
    badges.insert(path.clone(), file);
}

/// Drops the touches of a row that can no longer be lit once its newest call starts: those that
/// ended more than [`LIT_FOR`] before, and all but the last [`ENDED_TOUCHES`] of the rest.
fn drop_dark(row: &mut Vec<Touch>) {
    let newest = row.iter().map(|touch| touch.at).max().unwrap_or_default();
    row.retain(|touch| newest <= touch.ended_at().saturating_add(LIT_FOR_MS));

    // By end and then call, so a record delivered again never changes which ones stay.
    let mut ended: Vec<(u64, &str)> = row
        .iter()
        .filter(|touch| !touch.is_running(newest))
        .map(|touch| (touch.ended_at(), touch.call_id.as_str()))
        .collect();
    let Some(last_dropped) = ended.len().checked_sub(ENDED_TOUCHES + 1) else {
        return;
    };
    ended.sort_unstable();

    let (at, call_id) = ended[last_dropped];
    let call_id = call_id.to_owned();
    row.retain(|touch| {
        touch.is_running(newest)
            || (touch.ended_at(), touch.call_id.as_str()) > (at, call_id.as_str())
    });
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

fn append_missing<T: Clone + Eq + Hash>(into: &mut Vec<T>, from: &[T]) {
    // A set, because a commit can name thousands of files.
    let mut seen: HashSet<&T> = into.iter().collect();
    let missing: Vec<T> = from
        .iter()
        .filter(|&item| seen.insert(item))
        .cloned()
        .collect();

    into.extend(missing);
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::hash::Hasher;

    use super::*;

    /// A path that counts how often one is compared with another.
    #[derive(Debug, Clone)]
    struct Counted<'a>(usize, &'a Cell<usize>);

    impl PartialEq for Counted<'_> {
        fn eq(&self, other: &Self) -> bool {
            self.1.set(self.1.get() + 1);
            self.0 == other.0
        }
    }

    impl Eq for Counted<'_> {}

    impl Hash for Counted<'_> {
        fn hash<H: Hasher>(&self, state: &mut H) {
            self.0.hash(state);
        }
    }

    #[test]
    fn a_call_that_names_thousands_of_files_compares_each_a_few_times() {
        const FILES: usize = 3_000;
        let compared = Cell::new(0);
        let files: Vec<_> = (0..FILES).map(|file| Counted(file, &compared)).collect();
        let mut line = Vec::new();

        append_missing(&mut line, &files);
        append_missing(&mut line, &files);

        assert!(line.iter().map(|file| file.0).eq(0..FILES));
        assert!(compared.get() < 10 * FILES, "{}", compared.get());
    }
}
