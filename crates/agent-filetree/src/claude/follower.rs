//! Follows the Claude Code session the pane's Focus names by tailing its session file.

use std::cmp::Reverse;
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

use agent_filetree_core::{Activity, Focus, Phase, Prompted, Replied, SessionLine};
use tokio::sync::mpsc::{self, error::SendError};
use tokio::task::spawn_blocking;

use crate::claude::{SessionId, session_file};
use crate::file_watch::FileWatch;
use crate::follow::{self, ConnectionState, Followed, Target};

/// How soon the followed session file is checked again when no event tells of new lines.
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

/// The most bytes read at once.
const PIECE: usize = 1 << 20;

type Sent = Result<(), SendError<Followed>>;

/// Follows the session the Focus names, tailing its session file, until `out` or the Focus
/// closes. Sends `Target` per Focus, `Exited` after an ended one's,
/// `Connection(Tailing | NoSessionFile)` on change, each read's Activity sorted by `at` within
/// each piece, then one `TurnEnds` holding the turn ends it read, if any, one `Prompts` holding
/// the files its prompts named, if any, one `Replies` holding the lines its replies named, if
/// any, and `Truncated` after a capped attach. A Focus with no session drops the tail.
pub async fn follow_session(config: FollowConfig, out: mpsc::Sender<Followed>) {
    Follower {
        config,
        out,
        tail: None,
        file_watch: None,
        state: None,
    }
    .run()
    .await;
}

struct Follower {
    config: FollowConfig,
    out: mpsc::Sender<Followed>,
    tail: Option<Tail>,
    /// Hears of writes to `tail`'s file.
    file_watch: Option<FileWatch>,
    state: Option<ConnectionState>,
}

impl Follower {
    async fn run(mut self) {
        loop {
            tokio::select! {
                focus = self.config.focus.recv() => {
                    let Some(focus) = focus else { return };
                    if self.switch(focus).await.is_err() {
                        return;
                    }
                }
                () = written(self.file_watch.as_mut()) => {}
                () = self.out.closed() => return,
            }

            if self.poll().await.is_err() {
                return;
            }
        }
    }

    async fn switch(&mut self, focus: Focus) -> Sent {
        let exited = focus.ended.then_some(focus.agent);
        let target = follow::canonical(Target::from(focus)).await;
        let root = target.session.as_ref().map(|session| session.root.clone());
        self.out.send(Followed::Target(target)).await?;
        if let Some(agent) = exited {
            self.out.send(Followed::Exited(agent)).await?;
        }

        self.retarget(root);

        Ok(())
    }

    /// Tails `root`'s file, from its start unless it is the one already tailed.
    fn retarget(&mut self, root: Option<String>) {
        if self.tail.as_ref().map(|tail| &tail.root) == root.as_ref() {
            return;
        }

        self.tail = root.and_then(|root| tail_of(root, &self.config.sessions_dir));
        self.file_watch = self
            .tail
            .as_ref()
            .map(|tail| FileWatch::new(&[&tail.path], self.config.poll));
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

/// Waits for a write to the followed file, for ever while there is none.
async fn written(file: Option<&mut FileWatch>) {
    match file {
        Some(file) => file.changed().await,
        None => std::future::pending().await,
    }
}

/// A tail at the start of `root`'s session file; `None` when `root` cannot name one.
fn tail_of(root: String, sessions_dir: &Path) -> Option<Tail> {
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
    /// The new Activity, sorted by `at` within each [`PIECE`] of the read.
    batch: Vec<Activity>,
    /// Each turn end's `at`, in file order; the attach cap keeps them all.
    turn_ends: Vec<u64>,
    /// The files each prompt named, in file order; the attach cap keeps them all.
    prompts: Vec<Prompted>,
    /// The lines each reply named, in file order; the attach cap keeps them all.
    replies: Vec<Replied>,
    /// Whether the attach cap dropped any call.
    truncated: bool,
    /// The calls it dropped before their end, which a later piece may hold.
    unended: HashSet<String>,
}

impl Gained {
    /// Adds what a later piece of the same read gained.
    fn append(&mut self, later: Gained) {
        self.batch.extend(later.batch);
        self.turn_ends.extend(later.turn_ends);
        self.prompts.extend(later.prompts);
        self.replies.extend(later.replies);
        self.truncated |= later.truncated;
        self.unended.extend(later.unended);
    }

    /// Drops all but the newest `cap` calls.
    fn keep_newest(&mut self, cap: usize) {
        self.batch
            .retain(|activity| !self.unended.contains(&activity.call_id));
        let (kept, dropped) = newest_calls(std::mem::take(&mut self.batch), cap);

        self.batch = kept;
        self.truncated |= !dropped.is_empty();
        for activity in dropped {
            if activity.phase == Phase::Started {
                self.unended.insert(activity.call_id);
            } else {
                self.unended.remove(&activity.call_id);
            }
        }
    }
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

    /// Reads and folds what the file gained, a piece at a time, so that a long session never sits
    /// in memory whole. Blocking: runs off the UI loop.
    fn poll(&mut self, cap: usize) -> Polled {
        let is_attach = !self.attached;
        let mut gained = Gained::default();
        loop {
            let chunk = match self.next_chunk() {
                Ok(Some(chunk)) => chunk,
                Ok(None) => return Polled::NoSessionFile,
                Err(error) => {
                    self.note_failure(&error);
                    return Polled::Read(gained);
                }
            };
            self.failure = None;

            let is_last = chunk.bytes.len() < PIECE;
            gained.append(self.take(&chunk, cap));
            if is_attach {
                gained.keep_newest(cap);
            }
            if is_last {
                return Polled::Read(gained);
            }
        }
    }

    /// The next piece of the file, empty when it gained nothing; `None` when there is no file.
    fn next_chunk(&self) -> io::Result<Option<Chunk>> {
        let metadata = match std::fs::metadata(&self.path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        if metadata.len() == self.offset {
            return Ok(Some(Chunk {
                from: self.offset,
                bytes: Vec::new(),
            }));
        }

        read_from(&self.path, self.offset)
    }

    fn note_failure(&mut self, error: &io::Error) {
        if self.failure != Some(error.kind()) {
            self.failure = Some(error.kind());
            tracing::warn!(%error, path = %self.path.display(), "reading a session file failed");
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

        let mut gained = split(complete_lines(&mut self.partial, &chunk.bytes));
        if !self.attached && !chunk.bytes.is_empty() {
            self.attached = true;
            gained.keep_newest(cap);
        }
        gained.batch.sort_by_key(|activity| activity.at);

        gained
    }
}

/// The bytes of a session file from `from` on, at most a [`PIECE`].
#[derive(Debug)]
struct Chunk {
    from: u64,
    bytes: Vec<u8>,
}

/// The next [`PIECE`] of the file at `path` from `offset`, or from 0 when it is now shorter than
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
    file.by_ref().take(PIECE as u64).read_to_end(&mut bytes)?;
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

/// Session lines sorted by what they record, each kind in file order, before the attach cap.
fn split(lines: Vec<SessionLine>) -> Gained {
    let mut gained = Gained::default();
    for line in lines {
        match line {
            SessionLine::Activity(one) => gained.batch.push(*one),
            SessionLine::TurnEnded(end) => gained.turn_ends.push(end.at),
            SessionLine::Prompted(prompted) => gained.prompts.push(prompted),
            SessionLine::Replied(replied) => gained.replies.push(replied),
        }
    }

    gained
}

/// The lines of the `cap` calls whose first line is newest, and the others, each in file order.
fn newest_calls(lines: Vec<Activity>, cap: usize) -> (Vec<Activity>, Vec<Activity>) {
    let mut seen = HashSet::new();
    let mut firsts: Vec<(u64, &str)> = lines
        .iter()
        .filter(|activity| seen.insert(activity.call_id.as_str()))
        .map(|activity| (activity.at, activity.call_id.as_str()))
        .collect();
    if firsts.len() <= cap {
        return (lines, Vec::new());
    }

    firsts.select_nth_unstable_by_key(cap, |&(at, _)| Reverse(at));
    let kept: HashSet<String> = firsts[..cap]
        .iter()
        .map(|&(_, call)| call.to_owned())
        .collect();

    lines
        .into_iter()
        .partition(|activity| kept.contains(&activity.call_id))
}

#[cfg(test)]
mod tests {
    use std::assert_matches;

    use agent_filetree_core::{Agent, Kind};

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
        split(lines).batch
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
        assert_eq!(ids(&dropped), [] as [&str; 0]);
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
        assert_eq!(ids(&dropped), ["old", "old"]);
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

    /// A session file of `calls` whose every line is a tenth of a piece.
    fn long_session(calls: &[(&str, Phase)]) -> tempfile::NamedTempFile {
        let long = "x".repeat(PIECE / 10);
        let activities: Vec<Activity> = (1..)
            .zip(calls)
            .map(|(at, &(call, phase))| Activity {
                phase,
                commands: vec![long.clone()],
                ..activity(call, at)
            })
            .collect();
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(&file, lines(&activities)).unwrap();

        file
    }

    #[test]
    fn a_read_holds_the_lock_for_one_piece_of_a_long_file() {
        let file = long_session(&[("c", Phase::Started); 25]);

        let chunk = read_from(file.path(), 0).unwrap().unwrap();

        assert_eq!(chunk.bytes.len(), PIECE);
    }

    #[test]
    fn an_attach_keeps_the_newest_calls_across_pieces() {
        let mut calls = vec![("background", Phase::Started)];
        calls.extend([("older", Phase::Succeeded); 12]);
        calls.extend([("old", Phase::Succeeded); 13]);
        calls.extend([
            ("a", Phase::Started),
            ("background", Phase::Succeeded),
            ("b", Phase::Started),
        ]);
        let file = long_session(&calls);
        let mut tail = Tail::new("s".into(), file.path().to_path_buf());

        let polled = tail.poll(2);

        assert_matches!(polled, Polled::Read(gained) if {
            assert_eq!(ids(&gained.batch), ["a", "b"]);
            gained.truncated
        });
        assert_eq!(tail.offset, file.as_file().metadata().unwrap().len());
    }
}
