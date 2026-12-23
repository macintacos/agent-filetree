//! Following a pane's Focus over its reporter's socket, or its state file, which is all a
//! Claude Code pane has.

use std::time::Duration;

use agent_filetree_core::{ChannelPaths, Focus};
use nix::unistd::Pid;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::mpsc;

use crate::file_watch::FileWatch;
use crate::is_running;

/// The shortest wait between attempts to reach the reporter without an event.
pub const RECONNECT: Duration = Duration::from_millis(300);

/// The pane the companion follows, and where its reporter publishes.
#[derive(Debug, Clone)]
pub struct PaneChannel {
    pub pane: String,
    pub paths: ChannelPaths,
}

/// Sends each new valid Focus for `channel.pane` until `focus` closes. Between connections
/// to the reporter's socket, and always for a Claude Code pane, which has none, it reads the
/// state file: its Focus while that file's `pid` runs, or an ended one whatever the `pid`.
pub async fn follow_pane(channel: PaneChannel, reconnect: Duration, focus: mpsc::Sender<Focus>) {
    // Returns once the receiver is gone; that is how a caller stops it.
    let _ = follow_until_closed(&channel, reconnect, &focus).await;
}

/// The Focus receiver is gone.
#[derive(Debug)]
struct Closed;

async fn follow_until_closed(
    channel: &PaneChannel,
    reconnect: Duration,
    focus: &mpsc::Sender<Focus>,
) -> Result<(), Closed> {
    let mut last_sent = None;
    let ChannelPaths { socket, state_file } = &channel.paths;
    let mut published = FileWatch::new(&[socket, state_file], reconnect);
    loop {
        if let Ok(stream) = UnixStream::connect(&channel.paths.socket).await {
            let mut lines = BufReader::new(stream).lines();
            loop {
                let line = tokio::select! {
                    line = lines.next_line() => line,
                    () = focus.closed() => return Ok(()),
                };
                let Ok(Some(line)) = line else { break };
                match accept(&line, &channel.pane) {
                    Ok(next) => send_new(focus, &mut last_sent, next).await?,
                    Err(reason) => tracing::warn!(%reason, "ignoring a malformed Focus"),
                }
            }
        }

        if let Some(saved) = read_state_file(channel).await {
            send_new(focus, &mut last_sent, saved).await?;
        }

        tokio::select! {
            () = published.changed() => {}
            () = focus.closed() => return Ok(()),
        }
    }
}

/// The Focus `line` holds, when it keeps the contract and names `pane`.
fn accept(line: &str, pane: &str) -> Result<Focus, String> {
    let focus: Focus = serde_json::from_str(line).map_err(|error| error.to_string())?;
    if focus.pane != pane {
        return Err("another pane's Focus".to_owned());
    }

    Ok(focus)
}

/// The state file's Focus while its agent runs, or once it has ended whatever its pid; `None`
/// when missing, unreadable or stale.
async fn read_state_file(channel: &PaneChannel) -> Option<Focus> {
    let line = tokio::fs::read_to_string(&channel.paths.state_file)
        .await
        .ok()?;
    let saved = accept(line.trim(), &channel.pane).ok()?;
    let pid = Pid::from_raw(i32::try_from(saved.pid).expect("decoding bounds the pid to i32"));

    (saved.ended || is_running(pid)).then_some(saved)
}

/// Sends `next` unless it is the Focus sent last.
async fn send_new(
    focus: &mpsc::Sender<Focus>,
    last_sent: &mut Option<Focus>,
    next: Focus,
) -> Result<(), Closed> {
    if last_sent.as_ref() == Some(&next) {
        return Ok(());
    }
    *last_sent = Some(next.clone());
    focus.send(next).await.map_err(|_| Closed)
}
