//! The companion's async loop and the producers that feed it events.

use std::io;
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use agent_filetree::commits;
use agent_filetree::follow::Followed;
use agent_filetree::git_status::GitReader;
use agent_filetree::grep::Grepper;
use agent_filetree::guards;
use agent_filetree::launch::Launcher;
use agent_filetree::opencode::{self, ContextJob};
use agent_filetree::preview::Previewer;
use agent_filetree::recent::Recent;
use agent_filetree::search::Searcher;
use agent_filetree::tree::{RealFs, ScanDone, Scanner};
use agent_filetree::watch::Watcher;
use anyhow::Context;
use crossterm::event::Event;
use futures_util::{Stream, StreamExt};
use nix::errno::Errno;
use nix::unistd::Pid;
use ratatui::DefaultTerminal;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::{mpsc, watch};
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
    pub git: GitReader,
    pub context: watch::Sender<Option<ContextJob>>,
    /// Where `guards::open` finds guard files.
    pub state_home: PathBuf,
}

impl Workers {
    /// Queues what `app` asked for since the last call: the tree's new scans, the preview's
    /// file, the name search's new walk, the content search's job and the recent-folder work,
    /// points the watcher at the folders whose listings show, and queues the launch and the
    /// context send or clear a key asked for.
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
        if let Some(job) = app.take_context_job() {
            self.context.send_replace(Some(job));
        }
    }

    /// Queues the git read `app` asked for. Outside `submit`, which runs only before a draw,
    /// because a request changes nothing on screen until its read arrives.
    fn submit_git(&self, app: &mut App) {
        if let Some(root) = app.take_git_request() {
            self.git.submit(root);
        }
    }

    /// Opens the guards `app` asked for and writes the toggle it queued, here on the loop.
    // ponytail: one small file write, and one `git rev-parse` per re-root, block the loop; move
    // both to a worker thread if a slow disk or git stalls the UI.
    fn submit_guards(&self, app: &mut App) {
        if let Some(root) = app.take_guards_request() {
            app.guards_opened(guards::open(&root, &self.state_home, commits::run_git));
        }
        if let Some(job) = app.take_guard_toggle() {
            app.guards_toggled(guards::toggle(&job));
        }
    }
}

/// Draws `app`, then redraws only when input, an event, an animation frame or a due
/// auto-collapse asks for it, until one of them asks to quit, a producer in `producers`
/// fails, or the terminal hangs up mid-draw. Before each draw, `App::advance` brings reveal,
/// follow and auto-collapse up to the frame's time, then the app's new requests, a reveal's
/// included, are queued on `workers`; a git read request goes out, and guards are opened
/// and toggled, at the top of every turn. A yank goes to the terminal as OSC 52 as soon as
/// the input that made it.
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
    // The tick keys off the last drawn frame's time, not the clock's, so a frame that showed a
    // flash or a lit row always gets one more tick to clear it.
    let mut drawn_at = SystemTime::now();
    loop {
        workers.submit_git(app);
        workers.submit_guards(app);
        if needs_redraw {
            drawn_at = SystemTime::now();
            app.advance(drawn_at, &RealFs);
            workers.submit(app);
            match terminal.draw(|frame| ui::draw(frame, app, drawn_at)) {
                Ok(_) => {}
                Err(error) if hung_up(io::stdout()) => {
                    tracing::info!(%error, "terminal gone");
                    return Ok(());
                }
                Err(error) => return Err(error).context("drawing the frame"),
            }
            needs_redraw = false;
        }
        let collapse_in = app.next_collapse(SystemTime::now());
        let flow = tokio::select! {
            input = input.next() => match input {
                Some(input) => {
                    let input = input.context("reading terminal input")?;
                    app.note_input(&input, SystemTime::now());
                    match input {
                        Event::Mouse(mouse) => flow_for_mouse(app, mouse, &RealFs, Instant::now()),
                        input => flow_for_input(app, &input, &RealFs),
                    }
                }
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
                    AppEvent::GitRead(read) => tracing::debug!(
                        root = %read.root.display(),
                        repo = read.repo.is_some(),
                        "git status read"
                    ),
                    AppEvent::Followed(Followed::Activity(batch)) => {
                        tracing::debug!(activity = batch.len(), "followed activity");
                    }
                    _ => tracing::info!(?event, "app event"),
                }
                flow_for_event(app, event, &RealFs)
            }
            Some(Err(failed)) = producers.join_next() => {
                return Err(failed).context("an event producer failed");
            }
            _ = frame_tick.tick(), if app.is_animating(drawn_at) => Flow::Redraw,
            () = tokio::time::sleep(collapse_in.unwrap_or_default()), if collapse_in.is_some() => {
                Flow::Redraw
            }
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

/// Reads terminal input on a thread of its own, never joined: once the terminal hangs up,
/// crossterm's read spins without returning, which on the loop's thread would starve the
/// SIGHUP and parent-exit events that end it.
// ponytail: that thread spins a core from a hang-up until the process exits; read the tty
// without crossterm if a companion outlives its terminal for long.
pub fn spawn_input() -> impl Stream<Item = io::Result<Event>> + Unpin {
    let (sender, mut input) = mpsc::channel(16);
    std::thread::spawn(move || while sender.blocking_send(crossterm::event::read()).is_ok() {});

    futures_util::stream::poll_fn(move |cx| input.poll_recv(cx))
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
            if !agent_filetree::is_running(parent) {
                let _ = events.send(AppEvent::ParentExited).await;
                return;
            }
        }
    });
}

/// Runs the follower `follow` builds around its sender, sending what it hears as `Followed`.
pub fn spawn_session<F: Future<Output = ()> + Send + 'static>(
    producers: &mut JoinSet<()>,
    follow: impl FnOnce(mpsc::Sender<Followed>) -> F,
    events: mpsc::Sender<AppEvent>,
) {
    let (followed_tx, mut followed) = mpsc::channel(64);
    producers.spawn(follow(followed_tx));
    producers.spawn(async move {
        while let Some(news) = followed.recv().await {
            if events.send(AppEvent::Followed(news)).await.is_err() {
                return;
            }
        }
    });
}

/// Runs [`opencode::send_context`] on the jobs queued on the returned sender, sending the
/// latest once `debounce` passes with no newer one, and forwards each outcome as
/// `AppEvent::Context`.
pub fn spawn_context(
    producers: &mut JoinSet<()>,
    service_file: PathBuf,
    debounce: Duration,
    events: mpsc::Sender<AppEvent>,
) -> watch::Sender<Option<ContextJob>> {
    let (jobs_tx, jobs) = watch::channel(None);
    let (done_tx, mut done) = mpsc::channel(8);
    producers.spawn(opencode::send_context(
        service_file,
        debounce,
        jobs,
        done_tx,
    ));
    producers.spawn(async move {
        while let Some(outcome) = done.recv().await {
            if events.send(AppEvent::Context(outcome)).await.is_err() {
                return;
            }
        }
    });
    jobs_tx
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

/// Whether `terminal` has hung up: an empty write fails with `EIO` once it has, and writes
/// nothing while it is live. A failed draw's own error can't tell, as a draw racing the
/// hang-up may fail with `EAGAIN` or `ENOENT`.
fn hung_up(terminal: impl AsFd) -> bool {
    nix::unistd::write(terminal, &[]) == Err(Errno::EIO)
}

#[cfg(test)]
mod tests {
    use std::assert_matches;
    use std::path::PathBuf;
    use std::sync::Arc;

    use agent_filetree::preview::{Content, PreviewDone, PreviewKind};
    use agent_filetree::search::Found;
    use agent_filetree::tree::ScanDone;
    use nix::pty::openpty;
    use tokio::sync::mpsc;
    use tokio::task::JoinSet;

    use super::{forward, hung_up, spawn_scan_results};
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
                kind: PreviewKind::File,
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
    fn a_pty_hangs_up_once_its_terminal_end_closes() {
        let pty = openpty(None, None).unwrap();
        assert!(!hung_up(&pty.slave));

        drop(pty.master);

        assert!(hung_up(&pty.slave));
    }
}
