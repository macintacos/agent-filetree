//! The companion's async loop and the producers that feed it events.

use std::io;
use std::iter;
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::pin::Pin;
use std::process::Stdio;
use std::time::{Duration, SystemTime};

use agent_filetree::claude::{self, context::ContextFile};
use agent_filetree::corners::Corners;
use agent_filetree::follow::Followed;
use agent_filetree::git_status::{Attention, GitReader};
use agent_filetree::grep::{Grepper, Progress};
use agent_filetree::launch::Launcher;
use agent_filetree::nvim::{self, CursorShape};
use agent_filetree::opencode::{self, ContextJob};
use agent_filetree::pane_paste::Paster;
use agent_filetree::preview::Previewer;
use agent_filetree::recent::Recent;
use agent_filetree::rex::{HostMouse, Link, News, Request, Visibility};
use agent_filetree::search::Searcher;
use agent_filetree::terminal_colours::{self, ReplyFilter};
use agent_filetree::theme::Ground;
use agent_filetree::tree::{RealFs, ScanDone, Scanner};
use agent_filetree::watch::Watcher;
use agent_filetree_core::Agent;
use anyhow::Context;
use crossterm::cursor::SetCursorStyle;
use crossterm::event::{self, Event, MouseButton, MouseEvent, MouseEventKind};
use crossterm::style::Print;
use crossterm::terminal::{
    BeginSynchronizedUpdate, EndSynchronizedUpdate, SetTitle, WindowSize, window_size,
};
use crossterm::{execute, queue};
use futures_util::stream::Peekable;
use futures_util::{FutureExt, Stream, StreamExt};
use nix::errno::Errno;
use nix::unistd::Pid;
use ratatui::DefaultTerminal;
use ratatui::layout::Position;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use tokio::time::{MissedTickBehavior, interval, timeout};

use crate::app::{App, AppEvent, Flow, TAP_SPAN, flow_for_event, flow_for_input, flow_for_mouse};
use crate::{clipboard, ui};

const FRAME: Duration = Duration::from_millis(33);
/// A glide's frame, and that of a light's stroke: at `FRAME`'s length each would show in a few
/// steps.
const GLIDE_FRAME: Duration = Duration::from_millis(16);
const PARENT_POLL: Duration = Duration::from_secs(2);
/// How often a pane without the focus asks for the terminal's colours, which can change with the
/// system's appearance at any moment.
const COLOUR_POLL: Duration = Duration::from_secs(5);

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
    pub context: ContextSinks,
    pub paster: Paster,
    pub rex: Link,
    /// Last, because it can take the longest to end. When the others use up the time to exit, Neovim
    /// gets no signal, but it also keeps its swap files when its input closes.
    pub nvim: nvim::Link,
}

impl Workers {
    /// Queues what `app` asked for since the last call: the tree's new scans, the file or diff
    /// a peek or a page waits on, the name search's new walk, the content search's job
    /// and the recent-folder work, points the watcher at the folders whose listings show, and
    /// queues the launch, the context send or clear and the paste a key asked for, and what `app`
    /// asks of Rex, and tells the context sinks which session shows.
    fn submit(&mut self, app: &mut App) {
        // ponytail: walks every visible row per redraw; queue jobs where rows change if slow.
        for job in app.take_scan_requests() {
            self.scanner.submit(job);
        }
        self.submit_preview(app);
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
            self.context.send(job);
        }
        if let Some(text) = app.take_paste() {
            self.paster.submit(text);
        }
        self.submit_rex(app);
        self.context.show(app.session());
    }

    /// Queues the file or diff the peek or the page waits on.
    fn submit_preview(&self, app: &mut App) {
        if let Some(job) = app.take_preview_request() {
            self.previewer.submit(job);
        }
    }

    /// Queues what `app` asks of Neovim.
    fn submit_nvim(&self, app: &mut App) {
        for request in app.take_nvim_requests() {
            self.nvim.submit(request);
        }
    }

    /// Queues what `app` asks of Rex.
    pub fn submit_rex(&self, app: &mut App) {
        for request in app.take_rex_requests() {
            self.rex.submit(request);
        }
        if app.take_device_question() {
            self.rex.submit(Request::FindDevice);
        }
    }

    /// Starts a turn of the loop: hands Neovim the keys typed in it, takes the tree to the agent's
    /// directory when that is due, then queues the git read a re-root asked for. Returns whether the
    /// tree moved.
    fn start_turn(&mut self, app: &mut App) -> bool {
        // Here and not only before a draw, because Neovim draws what a key does.
        self.submit_nvim(app);
        let has_moved = app.make_agent_move(SystemTime::now(), &RealFs);
        self.submit_git(app);

        has_moved
    }

    /// Queues the git read `app` asked for, or, after an agent's call, only makes sure of a poll
    /// when the watcher reports each file the call changed. Outside `submit`, which runs only
    /// before a draw, because a request changes nothing on screen until its read arrives.
    fn submit_git(&mut self, app: &mut App) {
        let is_watched = self.watcher.sees_work_tree() && !app.is_watcher_silent();
        self.git.attend(Attention {
            is_focused: !app.is_focus_elsewhere(),
            is_watched,
        });

        let is_change_expected = app.take_expected_git_change();
        if let Some(root) = app.take_git_request() {
            self.git.submit(root);
        } else if is_change_expected && is_watched {
            self.git.expect_change();
        } else if is_change_expected {
            self.git.submit(app.root().to_path_buf());
        }
    }
}

/// Draws `app`, then redraws only when input, an event, an animation frame, the end of a tap's wait
/// or anything else due by `App::next_wake` asks for it, until one of them asks to
/// quit, a producer in `producers` fails, or the terminal hangs up mid-draw. Before each draw,
/// `App::advance` brings reveal, follow and auto-collapse up to the frame's time, then the
/// app's new requests, a reveal's included, are queued on `workers`; at the top of every turn
/// a due move re-roots the tree, then a git read request goes out. A yank goes to the terminal as
/// OSC 52, and a request for its colours as queries, as soon as the input that made it; the colours
/// are also asked for every `COLOUR_POLL` while the pane is out of focus. The pane's title is
/// `App::pane_title`, set after the frame that first shows its root. A build of the companion a key
/// asked for runs beside the loop, which its success ends. `corners` is `None` where the terminal
/// can't round them. While the pane is off screen, events still reach `app` and `workers`, but
/// nothing is drawn or timed; the frame that brings it back shows all of it.
pub async fn run(
    terminal: &mut DefaultTerminal,
    app: &mut App,
    input: impl Stream<Item = io::Result<Event>> + Unpin,
    events: &mut mpsc::Receiver<AppEvent>,
    producers: &mut JoinSet<()>,
    workers: &mut Workers,
    mut corners: Option<&mut Corners>,
) -> anyhow::Result<()> {
    let mut input = input.peekable();
    let mut frame_tick = interval(FRAME);
    frame_tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut glide_tick = interval(GLIDE_FRAME);
    glide_tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut colour_tick = interval(COLOUR_POLL);
    colour_tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    // Kept between resizes, because asking for it opens the terminal's device.
    let mut window = window_size().ok();
    let mut title = String::new();
    let mut cursor = None;
    let mut builds = JoinSet::new();
    let mut needs_redraw = true;
    // The tick keys off the last drawn frame's time, not the clock's, so a frame that showed a
    // lit row always gets one more tick to clear it.
    let mut drawn_at = SystemTime::now();
    loop {
        needs_redraw |= workers.start_turn(app);
        if needs_redraw {
            drawn_at = SystemTime::now();
            app.advance(drawn_at, &RealFs);
            workers.submit(app);
            if app.is_shown() {
                let corners = corners.as_deref_mut().zip(window.as_ref());
                match draw(terminal, app, corners, drawn_at) {
                    Ok(()) => {}
                    Err(error) if hung_up(io::stdout()) => {
                        tracing::info!(%error, "terminal gone");
                        return Ok(());
                    }
                    Err(error) => return Err(error).context("drawing the frame"),
                }
                // A page drawn wide enough for the pager only now asks for its diff.
                workers.submit_preview(app);
                workers.submit_nvim(app);
                show_cursor(terminal.backend_mut(), &mut cursor, app.cursor_shape());
            }
            needs_redraw = false;
            show_title(terminal.backend_mut(), &mut title, app.pane_title());
        }
        let wake_in = app.next_wake(SystemTime::now());
        let is_fast = app.is_gliding() || app.is_stroking(drawn_at);
        let flow = tokio::select! {
            first = input.next() => match first {
                Some(first) => {
                    let first = first.context("reading terminal input")?;
                    if matches!(first, Event::Resize(..)) {
                        window = window_size().ok();
                    }
                    flow_for_gesture(app, first, &mut input).await
                }
                None => Flow::Quit,
            },
            Some(event) = events.recv() => {
                log_event(&event);
                if let AppEvent::Changed(changes) = &event {
                    workers.watcher.rewatch(changes);
                }
                flow_for_event(app, event, &RealFs)
            }
            Some(Err(failed)) = producers.join_next() => {
                return Err(failed).context("an event producer failed");
            }
            Some(built) = builds.join_next() => {
                app.rebuilt(built.context("waiting for the build").flatten())
            }
            _ = frame_tick.tick(), if !is_fast && app.is_animating(drawn_at) => Flow::Redraw,
            _ = glide_tick.tick(), if is_fast => Flow::Redraw,
            () = tokio::time::sleep(wake_in.unwrap_or_default()), if wake_in.is_some() => {
                // Not in `App::advance`, which runs after the clipboard is taken below.
                app.finish_tap(SystemTime::now(), &RealFs).max(Flow::Redraw)
            }
            _ = colour_tick.tick(), if app.polls_colours() => {
                app.request_colours();
                Flow::Continue
            }
        };
        if let Some(text) = app.take_clipboard() {
            clipboard::copy(terminal.backend_mut(), &text);
        }
        if app.take_colour_request() {
            terminal_colours::ask_again(terminal.backend_mut());
        }
        if let Some(checkout) = app.take_rebuild() {
            builds.spawn(install(checkout));
        }
        match flow {
            Flow::Quit => return Ok(()),
            Flow::Redraw => needs_redraw = true,
            Flow::Continue => {}
        }
    }
}

/// Does what `first` asks, with the release that comes with it when it is a finger's press, then
/// what the wheel turns right behind that in `input` ask.
async fn flow_for_gesture(
    app: &mut App,
    first: Event,
    input: &mut Peekable<impl Stream<Item = io::Result<Event>> + Unpin>,
) -> Flow {
    let is_timed = first.as_mouse_event().is_some_and(|mouse| {
        mouse.kind == MouseEventKind::Down(MouseButton::Left)
            && app.is_press_timed(Position::new(mouse.column, mouse.row))
    });
    if !is_timed {
        return flow_with_ready_turns(app, first, input);
    }
    let Some(release) = next_release_of_tap(input).await else {
        app.hold_press();
        return flow_with_ready_turns(app, first, input);
    };

    flow_for_terminal(app, first).max(flow_with_ready_turns(app, release, input))
}

/// The left button's release, when it is the next input and comes within `TAP_SPAN`.
async fn next_release_of_tap(
    input: &mut Peekable<impl Stream<Item = io::Result<Event>> + Unpin>,
) -> Option<Event> {
    let is_release = |input: &io::Result<Event>| {
        input
            .as_ref()
            .is_ok_and(|event| is_mouse(event, MouseEventKind::Up(MouseButton::Left)))
    };

    timeout(TAP_SPAN, Pin::new(input).next_if(is_release))
        .await
        .ok()??
        .ok()
}

/// Whether `event` is a mouse's, of `kind`.
fn is_mouse(event: &Event, kind: MouseEventKind) -> bool {
    event
        .as_mouse_event()
        .is_some_and(|mouse| mouse.kind == kind)
}

/// Does what `first` asks, then what the wheel turns right behind it in `input` ask.
fn flow_with_ready_turns(
    app: &mut App,
    first: Event,
    input: &mut Peekable<impl Stream<Item = io::Result<Event>> + Unpin>,
) -> Flow {
    let mut flow = flow_for_terminal(app, first);
    while let Some(turn) = next_ready_turn(input) {
        flow = flow.max(flow_for_terminal(app, turn));
    }

    flow
}

/// The wheel's next turn, when it is the next input and already here. A flick can send many between
/// two frames, and one frame can show them all.
fn next_ready_turn(
    input: &mut Peekable<impl Stream<Item = io::Result<Event>> + Unpin>,
) -> Option<Event> {
    let is_turn = |input: &io::Result<Event>| {
        matches!(
            input,
            Ok(Event::Mouse(MouseEvent {
                kind: MouseEventKind::ScrollDown | MouseEventKind::ScrollUp,
                ..
            }))
        )
    };

    Pin::new(input)
        .next_if(is_turn)
        .now_or_never()
        .flatten()?
        .ok()
}

/// Does what `input` asks, and what the click that gave the pane the focus asks with it.
fn flow_for_terminal(app: &mut App, input: Event) -> Flow {
    let now = SystemTime::now();
    if matches!(input, Event::Mouse(_) | Event::FocusGained) {
        app.set_host_mouse(HostMouse::read());
    }
    let click = (input == Event::FocusGained)
        .then(|| app.focusing_click(now))
        .flatten();

    iter::once(input)
        .chain(click.into_iter().flatten().map(Event::Mouse))
        .fold(Flow::Continue, |flow, input| {
            flow.max(flow_after_noting(app, input, now))
        })
}

fn flow_after_noting(app: &mut App, input: Event, now: SystemTime) -> Flow {
    // These reach only a pane in use, and can come before Rex's word that it is on screen again.
    let is_in_use = matches!(input, Event::Key(_) | Event::Mouse(_) | Event::FocusGained);
    let seen = if is_in_use {
        app.set_visibility(Visibility::Shown)
    } else {
        Flow::Continue
    };
    let noted = app.note_input(&input, now);
    let flow = match input {
        Event::Mouse(mouse) => flow_for_mouse(app, mouse, &RealFs, now),
        input => flow_for_input(app, &input, &RealFs),
    };

    seen.max(noted).max(flow)
}

/// Installs the companion from `checkout` with its own build task, run by path because mise refuses
/// the config of a checkout nobody has trusted yet. Fails with what the build wrote to stderr.
async fn install(checkout: PathBuf) -> anyhow::Result<()> {
    let output = tokio::process::Command::new(checkout.join(".mise/tasks/build"))
        .current_dir(&checkout)
        .stdin(Stdio::null())
        .output()
        .await
        .with_context(|| format!("starting the build in {}", checkout.display()))?;

    anyhow::ensure!(
        output.status.success(),
        "{}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(())
}

/// Draws a frame that the terminal shows only once it is whole, because a new size wipes the screen
/// before the frame is laid out. Its round corners come in the same update, so neither shows without
/// the other. They stay square while the terminal's colours are unknown.
fn draw(
    terminal: &mut DefaultTerminal,
    app: &mut App,
    corners: Option<(&mut Corners, &WindowSize)>,
    now: SystemTime,
) -> io::Result<()> {
    queue!(terminal.backend_mut(), BeginSynchronizedUpdate)?;
    let drawn = terminal
        .draw(|frame| {
            ui::draw(frame, app, now);
            // Lets tests/it/lifecycle.rs force a panic in the middle of a frame.
            #[cfg(debug_assertions)]
            assert!(
                std::env::var_os("AGENT_FILETREE_TEST_PANIC").is_none(),
                "AGENT_FILETREE_TEST_PANIC is set"
            );
        })
        .map(drop);

    let knows_colours = app.shades().colour(Ground::Plain, Ground::Plain).is_some();
    let pictures = corners
        .filter(|_| knows_colours)
        .map(|(corners, window)| corners.show(app.rounded(), &app.shades(), window));
    execute!(
        terminal.backend_mut(),
        Print(pictures.unwrap_or_default()),
        EndSynchronizedUpdate
    )?;

    drawn
}

/// Gives the terminal's cursor the shape `wanted`, or its own back for `None`, when that is not the
/// shape `shown`.
fn show_cursor(
    out: &mut impl io::Write,
    shown: &mut Option<CursorShape>,
    wanted: Option<CursorShape>,
) {
    if *shown == wanted {
        return;
    }

    let style = match wanted {
        None => SetCursorStyle::DefaultUserShape,
        Some(CursorShape::Block) => SetCursorStyle::SteadyBlock,
        Some(CursorShape::Bar) => SetCursorStyle::SteadyBar,
        Some(CursorShape::Underline) => SetCursorStyle::SteadyUnderScore,
    };
    if let Err(error) = execute!(out, style) {
        tracing::warn!(%error, "cursor not shaped");
    }
    *shown = wanted;
}

/// Titles the pane `title`, when that is not the title `shown`.
fn show_title(out: &mut impl io::Write, shown: &mut String, title: String) {
    if *shown == title {
        return;
    }

    if let Err(error) = execute!(out, SetTitle(&title)) {
        tracing::warn!(%error, "pane not titled");
    }
    *shown = title;
}

/// Logs that `event` came: its size where it holds many things, and never what a user wrote.
fn log_event(event: &AppEvent) {
    match event {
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
            ok = !matches!(grepped.progress, Progress::Done(Err(_))),
            done = matches!(grepped.progress, Progress::Done(_)),
            "content search found"
        ),
        // ponytail: with the root at or above the log dir, each debug line about a
        // batch is itself an outside change; ignore the log dir in `note` as the
        // git dir is if that loop matters.
        AppEvent::Changed(changes) => {
            tracing::debug!(
                paths = changes.paths.len(),
                git = changes.git,
                rescan = changes.rescan,
                "outside changes"
            );
        }
        AppEvent::GitRead(read) => tracing::debug!(
            root = %read.root.display(),
            repo = read.repo.is_some(),
            "git status read"
        ),
        AppEvent::Followed(followed) => log_followed(followed),
        // Its message can quote the user's prompt.
        AppEvent::Rex(News::Agent(_)) => tracing::debug!("agent status changed"),
        // It holds the user's text.
        AppEvent::Nvim(nvim::News::Screen(_)) => tracing::trace!("nvim drew"),
        AppEvent::Nvim(news) => tracing::debug!(?news, "nvim told"),
        AppEvent::TerminalColours(_) => tracing::debug!("terminal colours reported"),
        _ => tracing::info!(?event, "app event"),
    }
}

/// Logs what the follower sent, and only the size of a batch.
fn log_followed(followed: &Followed) {
    match followed {
        Followed::Activity(batch) => tracing::debug!(activity = batch.len(), "followed activity"),
        Followed::TurnEnds { ats, .. } => {
            tracing::debug!(turn_ends = ats.len(), "followed turn ends");
        }
        Followed::Prompts { prompts, .. } => {
            tracing::debug!(prompts = prompts.len(), "followed prompts");
        }
        Followed::Replies { replies, .. } => {
            tracing::debug!(replies = replies.len(), "followed replies");
        }
        Followed::Connection(_)
        | Followed::Target(_)
        | Followed::Exited(_)
        | Followed::EventsLost(_)
        | Followed::GitRescan
        | Followed::Truncated(_) => tracing::info!(event = ?followed, "app event"),
    }
}

/// Reads terminal input on a thread of its own, never joined: once the terminal hangs up,
/// crossterm's read spins without returning, which on the loop's thread would starve the
/// SIGHUP and parent-exit events that end it. The terminal's colour replies stay out of the
/// input, and the colours they carry go to `events`.
// ponytail: that thread spins a core from a hang-up until the process exits; read the tty
// without crossterm if a companion outlives its terminal for long.
pub fn spawn_input(
    events: mpsc::Sender<AppEvent>,
) -> impl Stream<Item = io::Result<Event>> + Unpin {
    let (input_tx, mut input) = mpsc::channel(16);
    std::thread::spawn(move || send_filtered(&input_tx, &events));

    futures_util::stream::poll_fn(move |cx| input.poll_recv(cx))
}

/// Sends the input a [`ReplyFilter`] lets through, and the colours it reads to `events`, until
/// the input's receiver is gone.
fn send_filtered(input_tx: &mpsc::Sender<io::Result<Event>>, events: &mpsc::Sender<AppEvent>) {
    let mut reply_filter = ReplyFilter::default();
    loop {
        let sent = match next_events(&mut reply_filter, event::poll, event::read) {
            Ok(input) => input
                .into_iter()
                .try_for_each(|event| input_tx.blocking_send(Ok(event))),
            Err(error) => input_tx.blocking_send(Err(error)),
        };
        if sent.is_err() {
            return;
        }

        if let Some(colours) = reply_filter.take_colours() {
            // Once the loop is gone, the next input send ends the thread.
            let _ = events.blocking_send(AppEvent::TerminalColours(colours));
        }
    }
}

/// The events `reply_filter` lets through once `read` returns the next one, or once `poll`
/// says its patience ran out.
fn next_events(
    reply_filter: &mut ReplyFilter,
    poll: impl FnOnce(Duration) -> io::Result<bool>,
    read: impl FnOnce() -> io::Result<Event>,
) -> io::Result<Vec<Event>> {
    if let Some(wait) = reply_filter.patience()
        && !poll(wait)?
    {
        return Ok(reply_filter.give_up());
    }

    Ok(reply_filter.filter(read()?))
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

/// Forwards what a follower sends on the returned sender as `AppEvent::Followed`.
pub fn spawn_followed(
    producers: &mut JoinSet<()>,
    events: mpsc::Sender<AppEvent>,
) -> mpsc::Sender<Followed> {
    let (followed_tx, mut followed) = mpsc::channel(64);
    producers.spawn(async move {
        while let Some(news) = followed.recv().await {
            if events.send(AppEvent::Followed(news)).await.is_err() {
                return;
            }
        }
    });

    followed_tx
}

/// What [`spawn_context`] needs to start both agents' context sinks.
#[derive(Debug)]
pub struct ContextConfig {
    pub service_file: PathBuf,
    /// Where the Claude Code context files go.
    pub sessions_dir: PathBuf,
    /// How long `OpenCode` sends rest before the latest goes out; Claude Code writes at once.
    pub debounce: Duration,
    /// The agent the pane's Focus names; `OpenCode` without `--pane`.
    pub agent: watch::Receiver<Agent>,
    /// The companion's own pid, which the Claude Code context file carries.
    pub pid: u32,
}

/// Routes context jobs, and the shown session, to the sink of the agent the pane focuses.
#[derive(Debug)]
pub struct ContextSinks {
    agent: watch::Receiver<Agent>,
    opencode: watch::Sender<Option<ContextJob>>,
    claude: watch::Sender<Option<ContextJob>>,
    shown: watch::Sender<Option<String>>,
}

impl ContextSinks {
    fn send(&self, job: ContextJob) {
        match *self.agent.borrow() {
            Agent::Opencode => self.opencode.send_replace(Some(job)),
            Agent::ClaudeCode => self.claude.send_replace(Some(job)),
        };
    }

    /// While the pane focuses Claude Code, tells its sink which session the companion shows.
    fn show(&self, session: Option<&str>) {
        if *self.agent.borrow() != Agent::ClaudeCode {
            return;
        }
        self.shown.send_if_modified(|shown| {
            let changed = shown.as_deref() != session;
            if changed {
                *shown = session.map(str::to_owned);
            }
            changed
        });
    }
}

/// Starts both context sinks — [`opencode::send_context`], which sends the latest job once
/// `debounce` passes with no newer one, and [`claude::context::write_context`] — and
/// forwards each outcome as `AppEvent::Context`.
pub fn spawn_context(
    producers: &mut JoinSet<()>,
    config: ContextConfig,
    events: mpsc::Sender<AppEvent>,
) -> ContextSinks {
    let (opencode_tx, opencode_jobs) = watch::channel(None);
    let (claude_tx, claude_jobs) = watch::channel(None);
    let (shown_tx, shown) = watch::channel(None);
    let (done_tx, mut done) = mpsc::channel(8);
    producers.spawn(opencode::send_context(
        config.service_file,
        config.debounce,
        opencode_jobs,
        done_tx.clone(),
    ));
    producers.spawn(claude::context::write_context(
        ContextFile::new(config.sessions_dir, config.pid),
        claude_jobs,
        shown,
        done_tx,
    ));
    producers.spawn(async move {
        while let Some(outcome) = done.recv().await {
            if events.send(AppEvent::Context(outcome)).await.is_err() {
                return;
            }
        }
    });

    ContextSinks {
        agent: config.agent,
        opencode: opencode_tx,
        claude: claude_tx,
        shown: shown_tx,
    }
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
    use std::mem::DropGuard;
    use std::path::PathBuf;
    use std::process::Command;
    use std::sync::Arc;
    use std::thread;
    use std::time::{Duration, Instant};

    use agent_filetree::preview::{Content, Outcome, PreviewDone, PreviewKind};
    use agent_filetree::rex::{Device, News};
    use agent_filetree::search::Found;
    use agent_filetree::terminal_colours::ReplyFilter;
    use agent_filetree::theme::GlyphSet;
    use agent_filetree::tree::ScanDone;
    use crossterm::event::{
        Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    use futures_util::{FutureExt, StreamExt, stream};
    use nix::pty::openpty;
    use nix::unistd::Pid;
    use ratatui::layout::Rect;
    use tokio::sync::mpsc;
    use tokio::task::JoinSet;
    use tokio::time::{sleep, timeout};

    use agent_filetree::opencode::ContextJob;
    use agent_filetree_core::Agent;
    use tokio::sync::watch;

    use super::{
        ContextSinks, PARENT_POLL, Visibility, flow_for_gesture, flow_for_terminal,
        flow_with_ready_turns, forward, hung_up, next_events, spawn_parent_watch,
        spawn_scan_results,
    };
    use crate::app::touch::tests::start_on_computer;
    use crate::app::{App, AppEvent, Flow, TAP_SPAN, flow_for_event};
    use crate::test_fs;

    struct Rig {
        sinks: ContextSinks,
        agent: watch::Sender<Agent>,
        opencode: watch::Receiver<Option<ContextJob>>,
        claude: watch::Receiver<Option<ContextJob>>,
        shown: watch::Receiver<Option<String>>,
    }

    fn rig() -> Rig {
        let (agent, agent_rx) = watch::channel(Agent::Opencode);
        let (opencode_tx, opencode) = watch::channel(None);
        let (claude_tx, claude) = watch::channel(None);
        let (shown_tx, shown) = watch::channel(None);
        Rig {
            sinks: ContextSinks {
                agent: agent_rx,
                opencode: opencode_tx,
                claude: claude_tx,
                shown: shown_tx,
            },
            agent,
            opencode,
            claude,
            shown,
        }
    }

    fn remove(session: &str) -> ContextJob {
        ContextJob::Remove {
            session: session.to_owned(),
        }
    }

    #[test]
    fn sends_each_job_to_the_focused_agents_sink() {
        let mut rig = rig();

        rig.sinks.send(remove("a"));
        assert_matches!(&*rig.opencode.borrow_and_update(), Some(ContextJob::Remove { session }) if session == "a");
        assert!(!rig.claude.has_changed().unwrap());

        rig.agent.send_replace(Agent::ClaudeCode);
        rig.sinks.send(remove("b"));
        assert_matches!(&*rig.claude.borrow_and_update(), Some(ContextJob::Remove { session }) if session == "b");
        assert!(!rig.opencode.has_changed().unwrap());
    }

    #[test]
    fn shows_the_session_only_while_claude_code_is_focused() {
        let mut rig = rig();

        rig.sinks.show(Some("a"));
        assert!(!rig.shown.has_changed().unwrap());

        rig.agent.send_replace(Agent::ClaudeCode);
        rig.sinks.show(Some("a"));
        assert_eq!(rig.shown.borrow_and_update().as_deref(), Some("a"));

        rig.sinks.show(Some("a"));
        assert!(!rig.shown.has_changed().unwrap());
    }

    #[test]
    fn a_held_escape_comes_back_when_no_key_follows() {
        let escape = Event::Key(KeyEvent::from(KeyCode::Esc));
        let mut reply_filter = ReplyFilter::default();

        let held = next_events(
            &mut reply_filter,
            |_| panic!("nothing is held yet, so there is nothing to wait for"),
            || Ok(escape.clone()),
        );
        assert_eq!(held.unwrap(), []);

        let given_back = next_events(
            &mut reply_filter,
            |_| Ok(false),
            || panic!("a read would block until the next key"),
        );
        assert_eq!(given_back.unwrap(), [escape]);
    }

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
                outcome: Outcome::Loaded(Arc::new(Content::Binary { len: 1 })),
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

    #[tokio::test(start_paused = true)]
    async fn reports_a_dead_parent_within_one_poll() {
        let child = Command::new("sleep").arg("30").spawn().unwrap();
        let mut parent = DropGuard::new(child, |mut child| {
            let _ = child.kill();
            let _ = child.wait();
        });
        let pid = Pid::from_raw(i32::try_from(parent.id()).unwrap());
        let (events_tx, mut events) = mpsc::channel(4);
        let mut producers = JoinSet::new();
        spawn_parent_watch(&mut producers, pid, events_tx);

        // Ends midway between two polls, so the next one falls clear of the deadline below.
        let while_alive = timeout(PARENT_POLL * 5 / 2, events.recv()).await;
        assert!(while_alive.is_err(), "{while_alive:?}");

        parent.kill().unwrap();
        parent.wait().unwrap();

        let once_dead = timeout(PARENT_POLL, events.recv()).await;
        assert_matches!(once_dead, Ok(Some(AppEvent::ParentExited)));
    }

    const WHEEL_TURN: Event = Event::Mouse(MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: 5,
        row: 2,
        modifiers: KeyModifiers::NONE,
    });

    /// The fixture app, five tree rows tall.
    fn drawn_app() -> App {
        let mut app = App::new(test_fs::fixture(), GlyphSet::Text, test_fs::sections(""));
        app.set_viewport(5);
        app.set_areas(Rect::new(0, 1, 40, 5), None);
        app
    }

    #[test]
    fn wheel_turns_that_wait_share_a_frame_up_to_the_next_key() {
        let mut app = drawn_app();
        let key = Event::Key(KeyCode::Char('j').into());
        let waiting = [WHEEL_TURN, WHEEL_TURN, key.clone(), WHEEL_TURN];
        let mut input = stream::iter(waiting.map(Ok)).peekable();

        let flow = flow_with_ready_turns(&mut app, WHEEL_TURN, &mut input);

        assert_eq!(flow, Flow::Redraw);
        assert_eq!(app.offset(), 3);
        let next = input.next().now_or_never().flatten();
        assert_matches!(next, Some(Ok(event)) if event == key);
    }

    #[tokio::test(start_paused = true)]
    async fn a_press_on_a_touchscreen_is_a_mouses_unless_its_release_comes_with_it() {
        let on_last_row = |kind| {
            Event::Mouse(MouseEvent {
                kind,
                column: 20,
                row: 5,
                modifiers: KeyModifiers::NONE,
            })
        };
        let press = on_last_row(MouseEventKind::Down(MouseButton::Left));
        let release = on_last_row(MouseEventKind::Up(MouseButton::Left));

        // The quickest click of an iPad's mouse took 51 ms.
        for (held_for, cursor_after) in [(0, 0), (51, 4)] {
            let mut app = drawn_app();
            let on_tablet = AppEvent::Rex(News::Device(Device::Touchscreen));
            flow_for_event(&mut app, on_tablet, &test_fs::fixture_fs());
            let released = async {
                sleep(Duration::from_millis(held_for)).await;
                Ok(release.clone())
            };
            let mut input = Box::pin(stream::once(released)).peekable();

            flow_for_gesture(&mut app, press.clone(), &mut input).await;
            if let Some(release) = input.next().await {
                flow_for_gesture(&mut app, release.unwrap(), &mut input).await;
            }

            assert_eq!(app.cursor(), cursor_after, "held for {held_for} ms");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_press_on_a_computer_waits_for_its_release_only_in_rex_with_no_move_before_it() {
        for (is_in_rex, moved_to, waits) in [
            (true, None, true),
            (true, Some(4), true),
            (true, Some(5), false),
            (false, None, false),
        ] {
            let on_row = |kind, row| {
                Event::Mouse(MouseEvent {
                    kind,
                    column: 20,
                    row,
                    modifiers: KeyModifiers::NONE,
                })
            };
            let mut app = drawn_app();
            if is_in_rex {
                start_on_computer(&mut app);
            }
            let mut input = stream::pending().peekable();
            if let Some(row) = moved_to {
                let moved = on_row(MouseEventKind::Moved, row);
                flow_for_gesture(&mut app, moved, &mut input).await;
            }

            let pressed_at = tokio::time::Instant::now();
            let press = on_row(MouseEventKind::Down(MouseButton::Left), 5);
            flow_for_gesture(&mut app, press, &mut input).await;

            let has_waited = pressed_at.elapsed() >= TAP_SPAN;
            assert_eq!(has_waited, waits, "in Rex: {is_in_rex}, {moved_to:?}");
        }
    }

    #[test]
    fn only_input_that_needs_the_pane_on_screen_shows_a_hidden_one() {
        for (input, is_shown) in [
            (Event::Key(KeyCode::Char('j').into()), true),
            (WHEEL_TURN, true),
            (Event::FocusGained, true),
            (Event::FocusLost, false),
            (Event::Resize(40, 20), false),
        ] {
            let mut app = drawn_app();
            app.set_visibility(Visibility::Hidden);

            let flow = flow_for_terminal(&mut app, input.clone());

            assert_eq!(app.is_shown(), is_shown, "{input:?}");
            assert!(!is_shown || flow == Flow::Redraw, "{input:?}");
        }
    }

    #[test]
    fn a_wheel_turn_behind_the_quit_key_leaves_it_a_quit() {
        let mut app = drawn_app();
        let mut input = stream::iter([Ok(WHEEL_TURN)]).peekable();

        let quit = Event::Key(KeyCode::Char('q').into());
        let flow = flow_with_ready_turns(&mut app, quit, &mut input);

        assert_eq!(flow, Flow::Quit);
    }

    #[test]
    fn a_pty_hangs_up_once_its_terminal_end_closes() {
        let pty = openpty(None, None).unwrap();
        assert!(!hung_up(&pty.slave));

        drop(pty.master);

        // A child another test spawned meanwhile may hold a copy of the master until it exits.
        let deadline = Instant::now() + Duration::from_secs(30);
        while !hung_up(&pty.slave) {
            assert!(Instant::now() < deadline, "the terminal never hung up");
            thread::sleep(Duration::from_millis(10));
        }
    }
}
