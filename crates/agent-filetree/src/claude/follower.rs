//! Follows the Claude Code session the pane's Focus names by tailing its session file.

use std::cmp::Reverse;
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

use agent_filetree_core::{Activity, Focus};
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
    /// `claude::sessions_dir` of the state home outside tests.
    pub sessions_dir: PathBuf,
    /// The pane's Focus, while it names Claude Code.
    pub focus: mpsc::Receiver<Focus>,
    /// [`POLL`] outside tests.
    pub poll: Duration,
    /// `commits::git_commit_files` outside tests.
    pub commit_files: fn(&Path, &str) -> anyhow::Result<Vec<PathBuf>>,
    /// The most calls an attach folds; `follow::BACKFILL_CAP` outside tests.
    pub backfill_cap: usize,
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
}

impl Tail {
    fn new(root: String, path: PathBuf) -> Self {
        Self {
            root,
            path,
            offset: 0,
            partial: Vec::new(),
            attached: false,
        }
    }
}

/// The bytes of a session file from `from` to its end.
#[derive(Debug)]
struct Chunk {
    from: u64,
    bytes: Vec<u8>,
}

/// Follows the session the Focus names, tailing its session file, until `out` or the Focus
/// closes.
pub async fn follow_session(mut config: FollowConfig, out: mpsc::Sender<Followed>) {
    let mut tail: Option<Tail> = None;
    let mut state: Option<ConnectionState> = None;
    let mut tick = tokio::time::interval(config.poll);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            focus = config.focus.recv() => {
                let Some(focus) = focus else { return };
                let target = follow::canonical(Target::from(focus)).await;
                let root = target.session.as_ref().map(|session| session.root.clone());
                if out.send(Followed::Target(target)).await.is_err() {
                    return;
                }
                tail = retarget(tail, root, &config.sessions_dir);
            }
            _ = tick.tick() => {}
            () = out.closed() => return,
        }

        if poll(&mut tail, &mut state, &config, &out).await.is_err() {
            return;
        }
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

/// Reads what the session file gained since the last read and forwards it.
async fn poll(
    tail: &mut Option<Tail>,
    state: &mut Option<ConnectionState>,
    config: &FollowConfig,
    out: &mpsc::Sender<Followed>,
) -> Result<(), SendError<Followed>> {
    let Some(tail) = tail else {
        return report(state, ConnectionState::NoSessionFile, out).await;
    };
    let Ok(metadata) = tokio::fs::metadata(&tail.path).await else {
        return report(state, ConnectionState::NoSessionFile, out).await;
    };
    report(state, ConnectionState::Tailing, out).await?;
    if metadata.len() == tail.offset {
        return Ok(());
    }

    let (path, offset) = (tail.path.clone(), tail.offset);
    let chunk = match spawn_blocking(move || read_from(&path, offset)).await {
        Ok(Ok(Some(chunk))) => chunk,
        Ok(Ok(None)) => return Ok(()),
        Ok(Err(error)) => {
            tracing::warn!(%error, path = %tail.path.display(), "reading a session file failed");
            return Ok(());
        }
        Err(error) => std::panic::resume_unwind(error.into_panic()),
    };
    if chunk.from < tail.offset {
        *tail = Tail::new(tail.root.clone(), tail.path.clone());
    }
    tail.offset = chunk.from + chunk.bytes.len() as u64;

    let mut batch = complete_lines(&mut tail.partial, &chunk.bytes);
    let mut truncated = false;
    if !tail.attached && !chunk.bytes.is_empty() {
        tail.attached = true;
        (batch, truncated) = newest_calls(batch, config.backfill_cap);
    }
    batch.sort_by_key(|activity| activity.at);

    follow::forward(out, &tail.root, batch, config.commit_files).await?;
    if truncated {
        out.send(Followed::Truncated(tail.root.clone())).await?;
    }

    Ok(())
}

/// Sends `now` unless it is already the reported state.
async fn report(
    state: &mut Option<ConnectionState>,
    now: ConnectionState,
    out: &mpsc::Sender<Followed>,
) -> Result<(), SendError<Followed>> {
    if state.as_ref() == Some(&now) {
        return Ok(());
    }

    *state = Some(now.clone());
    out.send(Followed::Connection(now)).await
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
/// in `partial`. A line that isn't an Activity is skipped.
fn complete_lines(partial: &mut Vec<u8>, bytes: &[u8]) -> Vec<Activity> {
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
                    tracing::warn!(%error, "skipping a session file line that isn't an Activity");
                })
                .ok()
        })
        .collect()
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

    firsts.sort_by_key(|&(at, _)| Reverse(at));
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

    fn ids(lines: &[Activity]) -> Vec<&str> {
        lines.iter().map(|a| a.call_id.as_str()).collect()
    }

    #[test]
    fn keeps_an_unterminated_line_until_its_end_arrives() {
        let whole = line(&activity("c1", 1));
        let (head, tail) = whole.split_at(10);
        let mut partial = Vec::new();

        assert_eq!(ids(&complete_lines(&mut partial, head)), [] as [&str; 0]);
        assert_eq!(ids(&complete_lines(&mut partial, tail)), ["c1"]);
        assert_eq!(partial, [] as [u8; 0]);
    }

    #[test]
    fn skips_a_line_that_is_not_an_activity() {
        let mut bytes = b"not json\n".to_vec();
        bytes.extend(line(&activity("c1", 1)));

        assert_eq!(ids(&complete_lines(&mut Vec::new(), &bytes)), ["c1"]);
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
}
