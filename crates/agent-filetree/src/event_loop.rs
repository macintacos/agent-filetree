//! The companion's async loop and the producers that feed it events.

use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use agent_filetree::grep::Grepper;
use agent_filetree::launch::Launcher;
use agent_filetree::opencode::{self, StreamLimits, Update};
use agent_filetree::preview::Previewer;
use agent_filetree::recent::Recent;
use agent_filetree::search::Searcher;
use agent_filetree::tree::{RealFs, ScanDone, Scanner};
use agent_filetree::watch::Watcher;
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

use crate::app::{App, AppEvent, Flow, flow_for_event, flow_for_input, flow_for_mouse};
use crate::{clipboard, ui};

const FRAME: Duration = Duration::from_millis(33);
const PARENT_POLL: Duration = Duration::from_millis(500);

/// The background workers the loop queues the app's requests on.
#[derive(Debug)]
pub struct Workers {
    pub scanner: Scanner,
    pub previewer: Previewer,
    pub searcher: Searcher,
    pub grepper: Grepper,
    pub recent: Recent,
    pub watcher: Watcher,
    pub launcher: Launcher,
}

impl Workers {
    /// Queues what `app` asked for since the last call: the tree's new scans, the preview's
    /// file, the name search's new walk, the content search's job and the recent-folder work,
    /// points the watcher at the folders whose listings show, and queues the launch a key
    /// asked for.
    fn submit(&mut self, app: &mut App) {
        // ponytail: walks every visible row per redraw; queue jobs where rows change if slow.
        for job in app.take_scan_requests() {
            self.scanner.submit(job);
        }
        if let Some(job) = app.take_preview_request() {
            self.previewer.submit(job);
        }
        if let Some(job) = app.take_search_job() {
            self.searcher.submit(job);
        }
        if let Some(job) = app.take_grep_job() {
            self.grepper.submit(job);
        }
        for job in app.take_recent_jobs() {
            self.recent.submit(job);
        }
        self.watcher
            .set_folders(app.root(), app.tree().shown_folders());
        if let Some(launch) = app.take_launch() {
            self.launcher.submit(&launch);
        }
    }
}

/// Draws `app`, then redraws only when input, an event or an animation frame asks for it,
/// until one of them asks to quit, a producer in `producers` fails, or the terminal hangs up
/// mid-draw. Before each draw, the app's new requests are queued on `workers`. A yank goes to
/// the terminal as OSC 52 as soon as the input that made it.
pub async fn run(
    terminal: &mut DefaultTerminal,
    app: &mut App,
    mut input: impl Stream<Item = io::Result<Event>> + Unpin,
    events: &mut mpsc::Receiver<AppEvent>,
    producers: &mut JoinSet<()>,
    workers: &mut Workers,
) -> anyhow::Result<()> {
    let mut frame_tick = interval(FRAME);
    frame_tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut needs_redraw = true;
    loop {
        if needs_redraw {
            workers.submit(app);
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
                Some(input) => match input.context("reading terminal input")? {
                    Event::Mouse(mouse) => flow_for_mouse(app, mouse, &RealFs, Instant::now()),
                    input => flow_for_input(app, &input, &RealFs),
                },
                None => Flow::Quit,
            },
            Some(event) = events.recv() => {
                match &event {
                    AppEvent::Scanned(batch) => tracing::debug!(scans = batch.len(), "scans finished"),
                    AppEvent::Previewed(done) => tracing::debug!(path = %done.path.display(), "preview loaded"),
                    AppEvent::Found(found) => tracing::debug!(
                        generation = found.generation,
                        paths = found.paths.len(),
                        done = found.done,
                        "search found"
                    ),
                    AppEvent::Grepped(grepped) => tracing::debug!(
                        generation = grepped.generation,
                        ok = grepped.outcome.is_ok(),
                        "content search finished"
                    ),
                    // ponytail: with the root at or above the log dir, each debug line about a
                    // batch is itself an outside change; ignore the log dir in `note` as the
                    // git dir is if that loop matters.
                    AppEvent::Changed(changes) => {
                        tracing::debug!(
                            folders = changes.folders.len(),
                            git = changes.git,
                            rescan = changes.rescan,
                            "outside changes"
                        );
                        workers.watcher.rewatch(&changes.folders);
                    }
                    _ => tracing::info!(?event, "app event"),
                }
                flow_for_event(app, event, &RealFs)
            }
            Some(Err(failed)) = producers.join_next() => {
                return Err(failed).context("an event producer failed");
            }
            _ = frame_tick.tick(), if app.is_animating() => Flow::Redraw,
        };
        if let Some(text) = app.take_clipboard() {
            clipboard::copy(terminal.backend_mut(), &text);
        }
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
                // TODO: feed events through opencode::Adapter and commits::resolve into the store (EXC-2468).
                // Keep logging each type at debug: tests/it/lifecycle.rs waits for event
                // types in the log.
                Update::Event(event) => {
                    tracing::debug!(event_type = event["type"].as_str(), "OpenCode event");
                }
            }
        }
    });
}

/// Forwards finished scans as one `Scanned` batch per wake-up, on the blocking pool
/// because `done` blocks; it ends when either channel closes.
pub fn spawn_scan_results(
    producers: &mut JoinSet<()>,
    done: std::sync::mpsc::Receiver<ScanDone>,
    events: mpsc::Sender<AppEvent>,
) {
    producers.spawn_blocking(move || {
        while let Ok(first) = done.recv() {
            let batch = std::iter::once(first).chain(done.try_iter()).collect();
            if events.blocking_send(AppEvent::Scanned(batch)).is_err() {
                return;
            }
        }
    });
}

/// The loop that sends each message from `results` on as `wrap(message)` until either
/// channel closes. Run it with `JoinSet::spawn_blocking`, because `results` blocks.
pub fn forward<T: Send + 'static>(
    results: std::sync::mpsc::Receiver<T>,
    events: mpsc::Sender<AppEvent>,
    wrap: fn(T) -> AppEvent,
) -> impl FnOnce() + Send + 'static {
    move || {
        while let Ok(message) = results.recv() {
            if events.blocking_send(wrap(message)).is_err() {
                return;
            }
        }
    }
}

/// A hung-up pty fails writes with `EIO`; a redraw that races the hang-up ends the loop
/// cleanly, as the hang-up itself would.
fn terminal_gone(error: &io::Error) -> bool {
    error.raw_os_error().map(Errno::from_raw) == Some(Errno::EIO)
}

/// Only `ESRCH` means gone: `EPERM` means the process exists under another user.
fn parent_gone(probe: nix::Result<()>) -> bool {
    probe == Err(Errno::ESRCH)
}

#[cfg(test)]
mod tests {
    use std::assert_matches;
    use std::io;
    use std::path::PathBuf;
    use std::sync::Arc;

    use agent_filetree::preview::{Content, PreviewDone};
    use agent_filetree::search::Found;
    use agent_filetree::tree::ScanDone;
    use nix::errno::Errno;
    use tokio::sync::mpsc;
    use tokio::task::JoinSet;

    use super::{forward, parent_gone, spawn_scan_results, terminal_gone};
    use crate::app::AppEvent;

    #[tokio::test]
    async fn forwards_finished_scans_in_one_batch_then_stops() {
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

        let mut producers = JoinSet::new();
        spawn_scan_results(&mut producers, done, events_tx);

        assert_matches!(events.recv().await, Some(AppEvent::Scanned(batch)) if batch == scans);
        assert!(events.recv().await.is_none());
        assert!(producers.join_next().await.unwrap().is_ok());
    }

    #[tokio::test]
    async fn forwards_each_preview_then_stops() {
        let (done_tx, done) = std::sync::mpsc::channel();
        let previews: Vec<PreviewDone> = ["a", "b"]
            .into_iter()
            .map(|name| PreviewDone {
                path: PathBuf::from(name),
                content: Arc::new(Content::Binary { len: 1 }),
            })
            .collect();
        for preview in &previews {
            done_tx.send(preview.clone()).unwrap();
        }
        drop(done_tx);
        let (events_tx, mut events) = mpsc::channel(4);

        let mut producers = JoinSet::new();
        producers.spawn_blocking(forward(done, events_tx, AppEvent::Previewed));

        for preview in &previews {
            assert_matches!(events.recv().await, Some(AppEvent::Previewed(got)) if got == *preview);
        }
        assert!(events.recv().await.is_none());
        assert!(producers.join_next().await.unwrap().is_ok());
    }

    #[tokio::test]
    async fn forwards_search_results_then_stops() {
        let (found_tx, found) = std::sync::mpsc::channel();
        let batch = Found {
            generation: 3,
            paths: vec![PathBuf::from("a")],
            done: true,
        };
        found_tx.send(batch.clone()).unwrap();
        drop(found_tx);
        let (events_tx, mut events) = mpsc::channel(4);

        let mut producers = JoinSet::new();
        producers.spawn_blocking(forward(found, events_tx, AppEvent::Found));

        assert_matches!(events.recv().await, Some(AppEvent::Found(found)) if found == batch);
        assert!(events.recv().await.is_none());
        assert!(producers.join_next().await.unwrap().is_ok());
    }

    #[test]
    fn only_eio_means_the_terminal_is_gone() {
        assert!(terminal_gone(&io::Error::from(Errno::EIO)));
        assert!(!terminal_gone(&io::Error::from(Errno::EINTR)));
        assert!(!terminal_gone(&io::Error::other("boom")));
    }

    #[test]
    fn only_esrch_means_the_parent_is_gone() {
        assert!(parent_gone(Err(Errno::ESRCH)));
        assert!(!parent_gone(Err(Errno::EPERM)));
        assert!(!parent_gone(Ok(())));
    }
}
