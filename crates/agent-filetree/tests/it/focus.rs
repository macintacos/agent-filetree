use std::fs;
use std::path::Path;
use std::time::Duration;

use agent_filetree::focus::{PaneChannel, follow_pane};
use agent_filetree_core::{Focus, channel_paths};
use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::support::FakeReporter;

const PANE: &str = "block:1";
const RECONNECT: Duration = Duration::from_millis(50);
const QUIET: Duration = Duration::from_millis(500);

fn focus_line(session: &str, pid: u32) -> String {
    format!(
        r#"{{"agent":"opencode","pane":"{PANE}","sessionId":"{session}","rootSessionId":"{session}","directory":"/work/repo","pid":{pid},"at":1,"multiplexer":"rex"}}"#
    )
}

fn claude_line(session: &str, pid: u32) -> String {
    format!(
        r#"{{"agent":"claude-code","pane":"{PANE}","sessionId":"{session}","rootSessionId":"{session}","directory":"/work/repo","pid":{pid},"at":1,"multiplexer":"rex","source":"startup"}}"#
    )
}

fn parse(line: &str) -> Focus {
    serde_json::from_str(line).unwrap()
}

/// `PANE`'s channel under `dir`, and the pair `follow_pane` sends each Focus through.
fn follow(dir: &Path) -> (PaneChannel, mpsc::Receiver<Focus>, mpsc::Sender<Focus>) {
    let channel = PaneChannel {
        pane: PANE.to_owned(),
        paths: channel_paths(dir, PANE).unwrap(),
    };
    let (tx, rx) = mpsc::channel(8);
    (channel, rx, tx)
}

async fn next(focus: &mut mpsc::Receiver<Focus>) -> Focus {
    timeout(Duration::from_secs(5), focus.recv())
        .await
        .expect("a Focus should arrive")
        .unwrap()
}

async fn assert_quiet(focus: &mut mpsc::Receiver<Focus>) {
    assert!(timeout(QUIET, focus.recv()).await.is_err());
}

fn scratch() -> tempfile::TempDir {
    // macOS's `$TMPDIR` pushes socket paths past the 103-byte limit.
    tempfile::Builder::new().tempdir_in("/tmp").unwrap()
}

#[tokio::test]
async fn follows_each_published_focus() {
    let dir = scratch();
    let (channel, mut focus, tx) = follow(dir.path());
    let reporter = FakeReporter::bind(&channel.paths.socket);
    reporter.publish(&focus_line("ses_a", 1));
    tokio::spawn(follow_pane(channel, RECONNECT, tx));

    assert_eq!(next(&mut focus).await, parse(&focus_line("ses_a", 1)));

    reporter.publish(&focus_line("ses_b", 1));
    assert_eq!(next(&mut focus).await, parse(&focus_line("ses_b", 1)));

    reporter.publish(&focus_line("ses_b", 1));
    assert_quiet(&mut focus).await;
}

#[tokio::test]
async fn reconnects_after_a_hot_reload() {
    let dir = scratch();
    let (channel, mut focus, tx) = follow(dir.path());
    let socket = channel.paths.socket.clone();
    let reporter = FakeReporter::bind(&socket);
    reporter.publish(&focus_line("ses_a", 1));
    tokio::spawn(follow_pane(channel, RECONNECT, tx));
    assert_eq!(next(&mut focus).await, parse(&focus_line("ses_a", 1)));

    reporter.close();
    let reloaded = FakeReporter::bind(&socket);
    reloaded.publish(&focus_line("ses_b", 1));

    assert_eq!(next(&mut focus).await, parse(&focus_line("ses_b", 1)));
}

#[tokio::test]
async fn ignores_a_state_file_whose_pid_is_dead() {
    let dir = scratch();
    let (channel, mut focus, tx) = follow(dir.path());
    let state_file = channel.paths.state_file.clone();
    let mut child = std::process::Command::new("true").spawn().unwrap();
    let dead = child.id();
    child.wait().unwrap();
    fs::write(&state_file, focus_line("ses_a", dead)).unwrap();
    tokio::spawn(follow_pane(channel, RECONNECT, tx));

    assert_quiet(&mut focus).await;

    let alive = focus_line("ses_a", std::process::id());
    fs::write(&state_file, &alive).unwrap();
    assert_eq!(next(&mut focus).await, parse(&alive));
}

#[tokio::test]
async fn takes_an_ended_state_file_whose_pid_is_dead() {
    let dir = scratch();
    let (channel, mut focus, tx) = follow(dir.path());
    let mut child = std::process::Command::new("true").spawn().unwrap();
    let dead = child.id();
    child.wait().unwrap();
    let ended = claude_line("s1", dead).replace(r#""source":"startup""#, r#""ended":true"#);
    fs::write(&channel.paths.state_file, &ended).unwrap();
    tokio::spawn(follow_pane(channel, RECONNECT, tx));

    assert_eq!(next(&mut focus).await, parse(&ended));
}

#[tokio::test]
async fn ignores_malformed_focus_lines() {
    let dir = scratch();
    let (channel, mut focus, tx) = follow(dir.path());
    let reporter = FakeReporter::bind(&channel.paths.socket);
    reporter.publish(&focus_line("ses_a", 1));
    tokio::spawn(follow_pane(channel, RECONNECT, tx));
    assert_eq!(next(&mut focus).await, parse(&focus_line("ses_a", 1)));

    reporter.publish("not json");
    reporter
        .publish(&focus_line("ses_a", 1).replace(r#""sessionId":"ses_a""#, r#""sessionId":null"#));
    reporter.publish(&focus_line("ses_a", 1).replace(PANE, "block:2"));
    reporter.publish(&focus_line("ses_b", 1));

    assert_eq!(next(&mut focus).await, parse(&focus_line("ses_b", 1)));
}

#[tokio::test]
async fn follows_a_claude_code_state_file_without_a_socket() {
    let dir = scratch();
    let (channel, mut focus, tx) = follow(dir.path());
    let line = claude_line("s1", std::process::id());
    fs::write(&channel.paths.state_file, &line).unwrap();
    tokio::spawn(follow_pane(channel, RECONNECT, tx));

    assert_eq!(next(&mut focus).await, parse(&line));
}

#[tokio::test]
async fn the_newest_write_wins_after_opencode() {
    let dir = scratch();
    let (channel, mut focus, tx) = follow(dir.path());
    let state_file = channel.paths.state_file.clone();
    let opencode = focus_line("ses_a", std::process::id());
    fs::write(&state_file, &opencode).unwrap();
    tokio::spawn(follow_pane(channel, RECONNECT, tx));
    assert_eq!(next(&mut focus).await, parse(&opencode));

    let claude = claude_line("s1", std::process::id());
    fs::write(&state_file, &claude).unwrap();

    assert_eq!(next(&mut focus).await, parse(&claude));
}

#[tokio::test]
async fn a_focus_shows_when_it_is_written_not_at_the_next_attempt() {
    let dir = scratch();
    let (channel, mut focus, tx) = follow(dir.path());
    let paths = channel.paths.clone();
    let pid = std::process::id();
    fs::write(&paths.state_file, claude_line("ses_a", pid)).unwrap();
    tokio::spawn(follow_pane(channel, Duration::from_hours(1), tx));
    assert_eq!(next(&mut focus).await, parse(&claude_line("ses_a", pid)));

    let tmp = dir.path().join("next.tmp");
    fs::write(&tmp, claude_line("ses_b", pid)).unwrap();
    fs::rename(&tmp, &paths.state_file).unwrap();
    assert_eq!(next(&mut focus).await, parse(&claude_line("ses_b", pid)));

    let reporter = FakeReporter::bind(&paths.socket);
    reporter.publish(&focus_line("ses_c", pid));
    assert_eq!(next(&mut focus).await, parse(&focus_line("ses_c", pid)));
}
