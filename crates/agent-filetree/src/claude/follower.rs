//! Follows the Claude Code session the pane's Focus names by tailing its session file.

use std::cmp::Reverse;
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

use agent_filetree_core::{Activity, Focus, Prompted, Replied, SessionLine};
use tokio::sync::mpsc::{self, error::SendError};
use tokio::task::spawn_blocking;
use tokio::time::MissedTickBehavior;

use crate::claude::{SessionId, session_file};
use crate::follow::{self, ConnectionState, Followed, Target};

/// How often the followed session file is checked for new lines.
// ponytail: polls the session file every POLL; watch it with notify if the latency or the
// wake-ups matter.
pub const POLL: Duration = Duration::from_millis(200);

/// What [`follow_session`] follows, and the poll, git lookup and attach cap it uses.
#[derive(Debug)]
pub struct FollowConfig {
    /// [`crate::claude::sessions_dir`] of the state home outside tests.
    pub sessions_dir: PathBuf,
    /// The pane's Focus, while it names Claude Code.
    pub focus: mpsc::Receiver<Focus>,
    /// [`POLL`] outside tests.
    pub poll: Duration,
    /// `commits::git_commit_files` outside tests.
    pub commit_files: fn(&Path, &str) -> anyhow::Result<Vec<PathBuf>>,
    /// The most calls an attach folds; [`crate::follow::BACKFILL_CAP`] outside tests.
    pub backfill_cap: usize,
}

type Sent = Result<(), SendError<Followed>>;

/// Follows the session the Focus names, tailing its session file, until `out` or the Focus
/// closes. Sends `Target` per Focus, `Connection(Tailing | NoSessionFile)` on change, each
/// read's Activity sorted by `at`, then one `TurnEnds` holding the turn ends it read, if any,
/// one `Prompts` holding the files its prompts named, if any, one `Replies` holding the lines its
/// replies named, if any, and `Truncated` after a capped attach. A Focus with no session drops
/// the tail.
pub async fn follow_session(config: FollowConfig, out: mpsc::Sender<Followed>) {
    Follower {
        config,
        out,
        tail: None,
        state: None,
    }
    .run()
    .await;
}

struct Follower {
    config: FollowConfig,
    out: mpsc::Sender<Followed>,
    tail: Option<Tail>,
    state: Option<ConnectionState>,
}

impl Follower {
    async fn run(mut self) {
        let mut tick = tokio::time::interval(self.config.poll);
        tick.set_missed_tick_behavior(MissedTickBehavior::Delay);

        loop {
            tokio::select! {
                focus = self.config.focus.recv() => {
                    let Some(focus) = focus else { return };
                    if self.switch(focus).await.is_err() {
                        return;
                    }
                }
                _ = tick.tick() => {}
                () = self.out.closed() => return,
            }

            if self.poll().await.is_err() {
                return;
            }
        }
    }

    async fn switch(&mut self, focus: Focus) -> Sent {
        let target = follow::canonical(Target::from(focus)).await;
        let root = target.session.as_ref().map(|session| session.root.clone());
        self.out.send(Followed::Target(target)).await?;

        self.tail = retarget(self.tail.take(), root, &self.config.sessions_dir);

        Ok(())
    }

    /// Reads what the session file gained since the last read, off the loop, and forwards it.
    async fn poll(&mut self) -> Sent {
        let Some(mut tail) = self.tail.take() else {
            return self.report(ConnectionState::NoSessionFile).await;
        };

        let cap = self.config.backfill_cap;
        let (tail, polled) = match spawn_blocking(move || {
            let polled = tail.poll(cap);
            (tail, polled)
        })
        .await
        {
            Ok(done) => done,
            Err(error) => std::panic::resume_unwind(error.into_panic()),
        };
        let root = tail.root.clone();
        self.tail = Some(tail);

        let Polled::Read(read) = polled else {
            return self.report(ConnectionState::NoSessionFile).await;
        };
        self.report(ConnectionState::Tailing).await?;

        follow::forward(&self.out, &root, read.batch, self.config.commit_files).await?;
        if !read.turn_ends.is_empty() {
            let (root, ats) = (root.clone(), read.turn_ends);
            self.out.send(Followed::TurnEnds { root, ats }).await?;
        }
        if !read.prompts.is_empty() {
            let (root, prompts) = (root.clone(), read.prompts);
            self.out.send(Followed::Prompts { root, prompts }).await?;
        }
        if !read.replies.is_empty() {
            let (root, replies) = (root.clone(), read.replies);
            self.out.send(Followed::Replies { root, replies }).await?;
        }
        if read.truncated {
            self.out.send(Followed::Truncated(root)).await?;
        }

        Ok(())
    }

    /// Sends `now` unless it is already the reported state.
    async fn report(&mut self, now: ConnectionState) -> Sent {
        if self.state.as_ref() == Some(&now) {
            return Ok(());
        }

        self.state = Some(now.clone());
        self.out.send(Followed::Connection(now)).await
    }
}

/// The tail for `root`: `tail` itself while its root is unchanged, a fresh one otherwise.
fn retarget(tail: Option<Tail>, root: Option<String>, sessions_dir: &Path) -> Option<Tail> {
    let root = root?;
    if let Some(tail) = tail.filter(|tail| tail.root == root) {
        return Some(tail);
    }

    match SessionId::try_from(root.clone()) {
        Ok(id) => Some(Tail::new(root, session_file(sessions_dir, &id))),
        Err(error) => {
            tracing::warn!(%error, "not following a Claude Code session");
            None
        }
    }
}

/// What one poll of the session file found.
#[derive(Debug)]
enum Polled {
    NoSessionFile,
    Read(Gained),
}

/// What one read of the session file gained.
#[derive(Debug, Default)]
struct Gained {
    /// The new Activity, sorted by `at`.
    batch: Vec<Activity>,
    /// Each turn end's `at`, in file order; the attach cap keeps them all.
    turn_ends: Vec<u64>,
    /// The files each prompt named, in file order; the attach cap keeps them all.
    prompts: Vec<Prompted>,
    /// The lines each reply named, in file order; the attach cap keeps them all.
    replies: Vec<Replied>,
    /// Whether the attach cap dropped any call.
    truncated: bool,
}

/// Where the followed session file has been read to.
#[derive(Debug)]
struct Tail {
    root: String,
    path: PathBuf,
    offset: u64,
    /// The unterminated end of the last read.
    partial: Vec<u8>,
    /// Whether a read has found bytes since the last reset; only the first is capped.
    attached: bool,
    /// The kind of the last I/O error logged, so a lasting one is logged once.
    failure: Option<io::ErrorKind>,
}

impl Tail {
    fn new(root: String, path: PathBuf) -> Self {
        Self {
            root,
            path,
            offset: 0,
            partial: Vec::new(),
            attached: false,
            failure: None,
        }
    }

    /// Reads and folds what the file gained. Blocking: runs off the UI loop.
    fn poll(&mut self, cap: usize) -> Polled {
        let read = std::fs::metadata(&self.path).and_then(|metadata| {
            if metadata.len() == self.offset {
                return Ok(Some(None));
            }
            read_from(&self.path, self.offset).map(|chunk| chunk.map(Some))
        });

        match read {
            Ok(None) => Polled::NoSessionFile,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Polled::NoSessionFile,
            Ok(Some(chunk)) => {
                self.failure = None;
                Polled::Read(chunk.map_or_else(Gained::default, |chunk| self.take(&chunk, cap)))
            }
            Err(error) => {
                if self.failure != Some(error.kind()) {
                    self.failure = Some(error.kind());
                    tracing::warn!(%error, path = %self.path.display(), "reading a session file failed");
                }
                Polled::Read(Gained::default())
            }
        }
    }

    /// Folds a chunk read from the file into the tail: restarts on a shrink, keeps the
    /// unterminated line, and caps the first non-empty read's calls.
    fn take(&mut self, chunk: &Chunk, cap: usize) -> Gained {
        if chunk.from < self.offset {
            self.offset = 0;
            self.partial.clear();
            self.attached = false;
        }
        self.offset = chunk.from + chunk.bytes.len() as u64;

        let Split {
            activity: mut batch,
            turn_ends,
            prompts,
            replies,
        } = split(complete_lines(&mut self.partial, &chunk.bytes));
        let mut truncated = false;
        if !self.attached && !chunk.bytes.is_empty() {
            self.attached = true;
            (batch, truncated) = newest_calls(batch, cap);
        }
        batch.sort_by_key(|activity| activity.at);

        Gained {
            batch,
            turn_ends,
            prompts,
            replies,
            truncated,
        }
    }
}

/// The bytes of a session file from `from` to its end.
#[derive(Debug)]
struct Chunk {
    from: u64,
    bytes: Vec<u8>,
}

/// The file at `path` from `offset` to its end, or from 0 when it is now shorter than
/// `offset`; `None` when there is no file. Holds a shared lock only while reading, since the
/// hook's `append` waits on the exclusive lock in Claude Code's synchronous `PreToolUse`.
fn read_from(path: &Path, offset: u64) -> io::Result<Option<Chunk>> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    file.lock_shared()?;

    let from = if file.metadata()?.len() < offset {
        0
    } else {
        offset
    };
    file.seek(SeekFrom::Start(from))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    drop(file);

    Ok(Some(Chunk { from, bytes }))
}

/// Appends `bytes` to `partial` and parses each complete line, leaving the unterminated rest
/// in `partial`. A line that is not a [`SessionLine`] is skipped.
fn complete_lines(partial: &mut Vec<u8>, bytes: &[u8]) -> Vec<SessionLine> {
    partial.extend_from_slice(bytes);
    let Some(end) = partial.iter().rposition(|&byte| byte == b'\n') else {
        return Vec::new();
    };
    let rest = partial.split_off(end + 1);
    let complete = std::mem::replace(partial, rest);

    complete
        .split(|&byte| byte == b'\n')
        .filter(|line| !line.is_empty())
        .filter_map(|line| {
            serde_json::from_slice(line)
                .inspect_err(|error| {
                    tracing::warn!(%error, "skipping a session file line it can't read");
                })
                .ok()
        })
        .collect()
}

/// Session lines sorted by what they record, each kind in file order.
#[derive(Debug, Default)]
struct Split {
    activity: Vec<Activity>,
    /// Each turn end's `at`.
    turn_ends: Vec<u64>,
    prompts: Vec<Prompted>,
    replies: Vec<Replied>,
}

fn split(lines: Vec<SessionLine>) -> Split {
    let mut split = Split::default();
    for line in lines {
        match line {
            SessionLine::Activity(one) => split.activity.push(*one),
            SessionLine::TurnEnded(end) => split.turn_ends.push(end.at),
            SessionLine::Prompted(prompted) => split.prompts.push(prompted),
            SessionLine::Replied(replied) => split.replies.push(replied),
        }
    }

    split
}

/// The lines of the `cap` calls whose first line is newest, in file order, and whether any
/// call was dropped.
fn newest_calls(lines: Vec<Activity>, cap: usize) -> (Vec<Activity>, bool) {
    let mut seen = HashSet::new();
    let mut firsts: Vec<(u64, &str)> = lines
        .iter()
        .filter(|activity| seen.insert(activity.call_id.as_str()))
        .map(|activity| (activity.at, activity.call_id.as_str()))
        .collect();
    if firsts.len() <= cap {
        return (lines, false);
    }

    firsts.select_nth_unstable_by_key(cap, |&(at, _)| Reverse(at));
    let kept: HashSet<String> = firsts[..cap]
        .iter()
        .map(|&(_, call)| call.to_owned())
        .collect();

    let lines = lines
        .into_iter()
        .filter(|activity| kept.contains(&activity.call_id))
        .collect();

    (lines, true)
}

#[cfg(test)]
mod tests {
    use agent_filetree_core::{Agent, Kind, Phase};

    use super::*;

    fn activity(call: &str, at: u64) -> Activity {
        Activity {
            agent: Agent::ClaudeCode,
            session_id: "s".into(),
            root_session_id: "s".into(),
            parent_session_id: None,
            agent_id: None,
            agent_type: None,
            call_id: call.into(),
            tool: "Read".into(),
            kind: Kind::Read,
            write_kind: None,
            git_action: None,
            commit: None,
            paths: vec![],
            location: PathBuf::from("/w"),
            commands: vec![],
            phase: Phase::Started,
            reason: None,
            error: None,
            truncated: None,
            at,
        }
    }

    fn line(activity: &Activity) -> Vec<u8> {
        let mut line = serde_json::to_vec(activity).unwrap();
        line.push(b'\n');
        line
    }

    fn lines(activities: &[Activity]) -> Vec<u8> {
        activities.iter().flat_map(line).collect()
    }

    fn activities(lines: Vec<SessionLine>) -> Vec<Activity> {
        split(lines).activity
    }

    fn ids(lines: &[Activity]) -> Vec<&str> {
        lines
            .iter()
            .map(|activity| activity.call_id.as_str())
            .collect()
    }

    fn chunk(from: u64, bytes: Vec<u8>) -> Chunk {
        Chunk { from, bytes }
    }

    fn tail() -> Tail {
        Tail::new("s".into(), PathBuf::from("/s.jsonl"))
    }

    #[test]
    fn keeps_an_unterminated_line_until_its_end_arrives() {
        let whole = line(&activity("c1", 1));
        let (head, tail) = whole.split_at(10);
        let mut partial = Vec::new();

        assert_eq!(
            ids(&activities(complete_lines(&mut partial, head))),
            [] as [&str; 0]
        );
        assert_eq!(ids(&activities(complete_lines(&mut partial, tail))), ["c1"]);
        assert_eq!(partial, [] as [u8; 0]);
    }

    #[test]
    fn skips_a_line_that_is_not_an_activity() {
        let mut bytes = b"not json\n".to_vec();
        bytes.extend(line(&activity("c1", 1)));

        assert_eq!(
            ids(&activities(complete_lines(&mut Vec::new(), &bytes))),
            ["c1"]
        );
    }

    #[test]
    fn reads_a_turn_end_line() {
        let mut tail = tail();

        let read = tail.take(&chunk(0, b"{\"turnEndedAt\":5}\n".to_vec()), 9);

        assert_eq!(read.turn_ends, [5]);
        assert_eq!(ids(&read.batch), [] as [&str; 0]);
    }

    #[test]
    fn the_attach_cap_keeps_every_turn_end() {
        let mut tail = tail();
        let mut bytes = lines(&[activity("old", 1)]);
        bytes.extend_from_slice(b"{\"turnEndedAt\":2}\n");
        bytes.extend(lines(&[activity("new", 3)]));
        bytes.extend_from_slice(b"{\"turnEndedAt\":4}\n");

        let read = tail.take(&chunk(0, bytes), 1);

        assert_eq!(ids(&read.batch), ["new"]);
        assert_eq!(read.turn_ends, [2, 4]);
        assert!(read.truncated);
    }

    #[test]
    fn keeps_every_call_within_the_cap() {
        let lines = vec![activity("a", 1), activity("b", 2)];

        let (kept, dropped) = newest_calls(lines, 2);

        assert_eq!(ids(&kept), ["a", "b"]);
        assert!(!dropped);
    }

    #[test]
    fn keeps_the_calls_whose_first_line_is_newest_in_file_order() {
        let lines = vec![
            activity("old", 1),
            activity("late", 5),
            activity("mid", 3),
            activity("old", 9),
        ];

        let (kept, dropped) = newest_calls(lines, 2);

        assert_eq!(ids(&kept), ["late", "mid"]);
        assert!(dropped);
    }

    #[test]
    fn caps_only_the_first_read_and_sorts_by_at() {
        let mut tail = tail();

        let first = chunk(
            0,
            lines(&[activity("a", 2), activity("b", 1), activity("c", 3)]),
        );
        let Gained {
            batch, truncated, ..
        } = tail.take(&first, 2);
        assert_eq!((ids(&batch), truncated), (vec!["a", "c"], true));

        let second = chunk(
            first.bytes.len() as u64,
            lines(&[activity("d", 5), activity("e", 4)]),
        );
        let Gained {
            batch, truncated, ..
        } = tail.take(&second, 1);
        assert_eq!((ids(&batch), truncated), (vec!["e", "d"], false));
    }

    #[test]
    fn a_first_read_of_only_a_partial_line_still_attaches() {
        let mut tail = tail();
        let whole = line(&activity("c1", 1));
        let (head, rest) = whole.split_at(10);

        let Gained { batch, .. } = tail.take(&chunk(0, head.to_vec()), 0);
        assert_eq!(ids(&batch), [] as [&str; 0]);

        let Gained {
            batch, truncated, ..
        } = tail.take(&chunk(10, rest.to_vec()), 0);
        assert_eq!((ids(&batch), truncated), (vec!["c1"], false));
    }

    #[test]
    fn a_shrunk_file_drops_the_partial_line_and_recaps() {
        let mut tail = tail();
        let mut first = lines(&[activity("a", 1), activity("b", 2)]);
        first.extend_from_slice(b"{\"half");
        tail.take(&chunk(0, first), 9);

        let shorter = chunk(0, lines(&[activity("x", 3), activity("y", 4)]));
        let Gained {
            batch, truncated, ..
        } = tail.take(&shorter, 1);

        assert_eq!((ids(&batch), truncated), (vec!["y"], true));
        assert_eq!(tail.offset, shorter.bytes.len() as u64);
        assert_eq!(tail.partial, [] as [u8; 0]);
    }
}
