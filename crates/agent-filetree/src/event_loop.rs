//! The companion's async loop and the producers that feed it events.

use std::io;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use agent_filetree::opencode::{self, StreamLimits, Update};
use agent_filetree::tree::ScanDone;
use anyhow::Context;
use crossterm::event::Event;
use futures_util::{Stream, StreamExt};
use nix::errno::Errno;
use nix::sys::signal::kill;
use nix::unistd::Pid;
use ratatui::DefaultTerminal;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use tokio::time::{MissedTickBehavior, interval};

use crate::app::{App, AppEvent, Flow, flow_for_event, flow_for_input};
use crate::ui;

const FRAME: Duration = Duration::from_millis(33);
const PARENT_POLL: Duration = Duration::from_millis(500);

/// Draws `app`, then redraws only when input, an event or an animation frame asks for it,
/// until one of them asks to quit or a producer in `producers` fails.
pub async fn run(
    terminal: &mut DefaultTerminal,
    app: &mut App,
    mut input: impl Stream<Item = io::Result<Event>> + Unpin,
    events: &mut mpsc::Receiver<AppEvent>,
    producers: &mut JoinSet<()>,
) -> anyhow::Result<()> {
    let mut frame_tick = interval(FRAME);
    frame_tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut needs_redraw = true;
    loop {
        if needs_redraw {
            match terminal.draw(|frame| ui::draw(frame, app, SystemTime::now())) {
                Ok(_) => {}
                Err(error) if terminal_gone(&error) => {
                    tracing::info!("terminal gone");
                    return Ok(());
                }
                Err(error) => return Err(error).context("drawing the frame"),
            }
            needs_redraw = false;
        }
        let flow = tokio::select! {
            input = input.next() => match input {
                Some(input) => flow_for_input(&input.context("reading terminal input")?, app.keymap()),
                None => Flow::Quit,
            },
            Some(event) = events.recv() => {
                if let AppEvent::Scanned(batch) = &event {
                    tracing::debug!(scans = batch.len(), "scans finished");
                } else {
                    tracing::info!(?event, "app event");
                }
                flow_for_event(app, event)
            }
            Some(Err(failed)) = producers.join_next() => {
                return Err(failed).context("an event producer failed");
            }
            _ = frame_tick.tick(), if app.is_animating() => Flow::Redraw,
        };
        match flow {
            Flow::Quit => return Ok(()),
            Flow::Redraw => needs_redraw = true,
            Flow::Continue => {}
        }
    }
}

/// Registers SIGTERM and SIGHUP handlers now, then sends `Terminated` when either arrives.
pub fn spawn_termination_signals(
    producers: &mut JoinSet<()>,
    events: mpsc::Sender<AppEvent>,
) -> anyhow::Result<()> {
    let mut terminate = signal(SignalKind::terminate()).context("handling SIGTERM")?;
    let mut hangup = signal(SignalKind::hangup()).context("handling SIGHUP")?;
    producers.spawn(async move {
        tokio::select! {
            _ = terminate.recv() => {}
            _ = hangup.recv() => {}
        }
        let _ = events.send(AppEvent::Terminated).await;
    });
    Ok(())
}

/// Sends `ParentExited` once `parent` no longer exists, checking every `PARENT_POLL`.
pub fn spawn_parent_watch(
    producers: &mut JoinSet<()>,
    parent: Pid,
    events: mpsc::Sender<AppEvent>,
) {
    producers.spawn(async move {
        let mut poll = interval(PARENT_POLL);
        loop {
            poll.tick().await;
            if parent_gone(kill(parent, None)) {
                let _ = events.send(AppEvent::ParentExited).await;
                return;
            }
        }
    });
}

/// Follows the `OpenCode` service `service_file` names, sending each connection change as
/// `Connection`, and logs each event's type at debug; `tests/it/lifecycle.rs` waits for
/// those log lines.
pub fn spawn_opencode(
    producers: &mut JoinSet<()>,
    service_file: PathBuf,
    events: mpsc::Sender<AppEvent>,
) {
    let (updates_tx, mut updates) = mpsc::channel(64);
    producers.spawn(opencode::follow(
        service_file,
        StreamLimits::DEFAULT,
        updates_tx,
    ));
    producers.spawn(async move {
        while let Some(update) = updates.recv().await {
            match update {
                Update::State(state) => {
                    if events.send(AppEvent::Connection(state)).await.is_err() {
                        return;
                    }
                }
                // TODO: map events to Activity (EXC-2459). Keep logging each type at debug:
                // tests/it/lifecycle.rs waits for event types in the log.
                Update::Event(event) => {
                    tracing::debug!(event_type = event["type"].as_str(), "OpenCode event");
                }
            }
        }
    });
}

/// Forwards finished scans as one `Scanned` batch per wake-up, on a plain thread because
/// `done` blocks; it ends when either channel closes.
pub fn spawn_scan_results(
    done: std::sync::mpsc::Receiver<ScanDone>,
    events: mpsc::Sender<AppEvent>,
) {
    std::thread::spawn(move || {
        while let Ok(first) = done.recv() {
            let batch = std::iter::once(first).chain(done.try_iter()).collect();
            if events.blocking_send(AppEvent::Scanned(batch)).is_err() {
                return;
            }
        }
    });
}

/// A hung-up pty fails writes with `EIO`; a scan landing after the pane closed must not
/// turn the exit into an error.
fn terminal_gone(error: &io::Error) -> bool {
    error.raw_os_error() == Some(Errno::EIO as i32)
}

/// Only `ESRCH` means gone: `EPERM` means the process exists under another user.
fn parent_gone(probe: nix::Result<()>) -> bool {
    probe == Err(Errno::ESRCH)
}

#[cfg(test)]
mod tests {
    use nix::errno::Errno;

    use std::path::PathBuf;

    use agent_filetree::tree::ScanDone;
    use tokio::sync::mpsc;

    use super::{parent_gone, spawn_scan_results, terminal_gone};
    use crate::app::AppEvent;

    #[test]
    fn forwards_finished_scans_in_one_batch_then_stops() {
        let (done_tx, done) = std::sync::mpsc::channel();
        let scans: Vec<ScanDone> = ["a", "b", "c"]
            .into_iter()
            .map(|name| ScanDone {
                path: PathBuf::from(name),
                totals: None,
            })
            .collect();
        for scan in &scans {
            done_tx.send(scan.clone()).unwrap();
        }
        drop(done_tx);
        let (events_tx, mut events) = mpsc::channel(4);

        spawn_scan_results(done, events_tx);

        assert!(matches!(events.blocking_recv(), Some(AppEvent::Scanned(batch)) if batch == scans));
        assert!(events.blocking_recv().is_none());
    }

    #[test]
    fn only_eio_means_the_terminal_is_gone() {
        assert!(terminal_gone(&std::io::Error::from_raw_os_error(
            Errno::EIO as i32
        )));
        assert!(!terminal_gone(&std::io::Error::from_raw_os_error(
            Errno::EINTR as i32
        )));
        assert!(!terminal_gone(&std::io::Error::other("boom")));
    }

    #[test]
    fn only_esrch_means_the_parent_is_gone() {
        assert!(parent_gone(Err(Errno::ESRCH)));
        assert!(!parent_gone(Err(Errno::EPERM)));
        assert!(!parent_gone(Ok(())));
    }
}
