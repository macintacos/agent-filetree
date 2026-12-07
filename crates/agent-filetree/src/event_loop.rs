//! The companion's async loop and the producers that feed it events.

use std::io;
use std::time::Duration;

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
/// until one of them asks to quit or a producer in `sources` fails.
pub async fn run(
    terminal: &mut DefaultTerminal,
    app: &App,
    mut input: impl Stream<Item = io::Result<Event>> + Unpin,
    events: &mut mpsc::Receiver<AppEvent>,
    sources: &mut JoinSet<()>,
) -> anyhow::Result<()> {
    let mut frame = interval(FRAME);
    frame.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut dirty = true;
    loop {
        if dirty {
            terminal
                .draw(|f| ui::draw(f, app))
                .context("drawing the frame")?;
            dirty = false;
        }
        let flow = tokio::select! {
            input = input.next() => match input {
                Some(input) => flow_for_input(&input.context("reading terminal input")?),
                None => Flow::Quit,
            },
            Some(event) = events.recv() => {
                tracing::info!(?event, "app event");
                flow_for_event(&event)
            }
            Some(Err(failed)) = sources.join_next() => {
                return Err(failed).context("an event producer failed");
            }
            _ = frame.tick(), if app.is_animating() => Flow::Redraw,
        };
        match flow {
            Flow::Quit => return Ok(()),
            Flow::Redraw => dirty = true,
            Flow::Continue => {}
        }
    }
}

/// Registers SIGTERM and SIGHUP handlers now, then sends `Terminated` when either arrives.
pub fn spawn_termination_signals(
    sources: &mut JoinSet<()>,
    events: mpsc::Sender<AppEvent>,
) -> anyhow::Result<()> {
    let mut terminate = signal(SignalKind::terminate()).context("handling SIGTERM")?;
    let mut hangup = signal(SignalKind::hangup()).context("handling SIGHUP")?;
    sources.spawn(async move {
        tokio::select! {
            _ = terminate.recv() => {}
            _ = hangup.recv() => {}
        }
        let _ = events.send(AppEvent::Terminated).await;
    });
    Ok(())
}

/// Sends `ParentExited` once `parent` no longer exists, checking every `PARENT_POLL`.
pub fn spawn_parent_watch(sources: &mut JoinSet<()>, parent: Pid, events: mpsc::Sender<AppEvent>) {
    sources.spawn(async move {
        let mut every = interval(PARENT_POLL);
        loop {
            every.tick().await;
            if parent_gone(kill(parent, None)) {
                let _ = events.send(AppEvent::ParentExited).await;
                return;
            }
        }
    });
}

/// Only `ESRCH` means gone: `EPERM` means the process exists under another user.
fn parent_gone(probe: nix::Result<()>) -> bool {
    probe == Err(Errno::ESRCH)
}

#[cfg(test)]
mod tests {
    use nix::errno::Errno;

    use super::parent_gone;

    #[test]
    fn only_esrch_means_the_parent_is_gone() {
        assert!(parent_gone(Err(Errno::ESRCH)));
        assert!(!parent_gone(Err(Errno::EPERM)));
        assert!(!parent_gone(Ok(())));
    }
}
