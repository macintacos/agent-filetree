//! The companion binary: a file tree that follows a coding agent's session.

mod app;
mod cli;
mod clipboard;
mod event_loop;
mod logging;
#[cfg(test)]
mod test_fs;
mod ui;

use std::env;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, IsTerminal, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{ExitCode, Stdio};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant, SystemTime};

use agent_filetree::config::{self, Config};
use agent_filetree::corners::Corners;
use agent_filetree::focus::{self, PaneChannel};
use agent_filetree::follow::BACKFILL_CAP;
use agent_filetree::git_status::GitReader;
use agent_filetree::grep::Grepper;
use agent_filetree::keymap::Keymap;
use agent_filetree::launch::Launcher;
use agent_filetree::nvim::{self, Colours};
use agent_filetree::opencode::{Follow, StreamLimits};
use agent_filetree::pane_paste::{AgentPane, PasteError, Paster};
use agent_filetree::preview::{DiffConfig, DiffGroups, DiffReader, PAGER_TIMEOUT, Previewer};
use agent_filetree::recent::{self, Recent, RecentJob, Sources};
use agent_filetree::rex::{self, OwnBlock};
use agent_filetree::search::{SearchLimits, Searcher};
use agent_filetree::theme::{Glyphs, TerminalColours};
use agent_filetree::tree::{RealFs, ScanLimits, Scanner, SortOrder, Tree};
use agent_filetree::version::Version;
use agent_filetree::watch::{Backend, Watcher};
use agent_filetree::{claude, commits, follow, opencode, setup, terminal_colours};
use agent_filetree_core::Agent;
use anyhow::Context;
use clap::Parser;
use crossterm::cursor::SetCursorStyle;
use crossterm::event::{
    DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
    EnableFocusChange, EnableMouseCapture,
};
use crossterm::execute;
use crossterm::style::{Colored, Print};
use crossterm::terminal::SetTitle;
use futures_util::future::FutureExt;
use jiff::tz::TimeZone;
use nix::unistd::Pid;
use ratatui::DefaultTerminal;
use ratatui_image::picker::cap_parser::QueryStdioOptions;
use ratatui_image::picker::{Picker, ProtocolType};
use tokio::sync::mpsc;
use tokio::task::JoinSet;

use crate::app::{App, AppEvent, ColourOutput, Sections};
use crate::cli::{Cli, Command};

/// How long after one file is read another waits for the cursor to rest, so a held key reads only
/// the first and the last.
const PREVIEW_PAUSE: Duration = Duration::from_millis(100);
/// How often git status is read again with no request, at the most; the backstop for missed
/// changes.
const GIT_POLL: Duration = Duration::from_secs(5);
/// How long `OpenCode` context sends rest before the latest goes out; each one adds a session
/// history item.
const CONTEXT_DEBOUNCE: Duration = Duration::from_secs(1);
/// How often a look reads the status of the agent it covers.
const STATUS_POLL: Duration = Duration::from_secs(1);
/// How long after Rex stops saying whether the pane is on screen it is asked again.
const VISIBILITY_RETRY: Duration = Duration::from_secs(30);
/// How long the terminal has to report its colours.
const COLOUR_QUERY_TIMEOUT: Duration = Duration::from_millis(200);
/// How long the terminal has to say which image protocol it speaks.
const IMAGE_QUERY_TIMEOUT_MS: i32 = 500;

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        // clap exits 2 on a usage error, but `hook` must always exit 0.
        Err(e) if e.use_stderr() && env::args_os().nth(1).is_some_and(|arg| arg == "hook") => {
            let _ = e.print();
            return hook();
        }
        Err(e) => e.exit(),
    };
    let (name, result) = match cli.command {
        Some(Command::Hook) => return hook(),
        Some(Command::Setup) => ("agent-filetree setup", setup()),
        None => (
            "agent-filetree",
            run(&cli).and_then(|end| match end {
                End::Quit => Ok(()),
                End::Rebuilt => Err(start_again()),
            }),
        ),
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // Not eprintln!, which panics when the pane, and so stderr, is gone.
            let _ = writeln!(io::stderr(), "{name}: {e:#}");
            ExitCode::FAILURE
        }
    }
}

/// Why the companion's run ended.
enum End {
    Quit,
    /// A rebuild installed a new build, to start in this one's place.
    Rebuilt,
}

/// Runs the program at the path this process was started from in its place, with the same
/// arguments, pid and pane, so it follows the same session. Returns only why it could not.
fn start_again() -> anyhow::Error {
    let mut args = env::args_os();
    let program = args.next().unwrap_or_else(|| "agent-filetree".into());
    let error = std::process::Command::new(&program).args(args).exec();

    anyhow::Error::new(error).context(format!("starting {} again", program.display()))
}

/// Runs `agent-filetree setup` on the user's terminal and environment.
fn setup() -> anyhow::Result<()> {
    let (stdin, stdout) = (io::stdin(), io::stdout());
    anyhow::ensure!(
        stdin.is_terminal() && stdout.is_terminal(),
        "setup asks questions, so run it in a terminal"
    );

    let exe = env::current_exe().context("finding the running binary")?;
    let env = setup::Env::new(|key| env::var_os(key), Version::OWN, exe);

    setup::run(
        &env,
        &|program, args| {
            std::process::Command::new(program)
                .args(args)
                // git asks for a login on the terminal itself, not stdin.
                .env("GIT_TERMINAL_PROMPT", "0")
                // Without a limit, git waits forever on a server that stops answering.
                .env("GIT_HTTP_LOW_SPEED_LIMIT", "1")
                .env("GIT_HTTP_LOW_SPEED_TIME", "30")
                .stdin(Stdio::null())
                .output()
        },
        &mut setup::Terminal {
            input: &mut stdin.lock(),
            output: &mut stdout.lock(),
        },
    )
}

/// Runs `agent-filetree hook`. Always exits 0: the plugin of 0.0.2 and earlier, which stays
/// installed until `setup` runs again, runs `PreToolUse` with `onFailure: "block"`, so any
/// non-zero exit blocks Claude Code's tool call.
fn hook() -> ExitCode {
    let mut input = Vec::new();
    if let Err(e) = io::stdin().read_to_end(&mut input) {
        let _ = writeln!(io::stderr(), "agent-filetree hook: reading stdin: {e}");
        return ExitCode::SUCCESS;
    }

    let state_home = agent_filetree::state_home(env::var_os("XDG_STATE_HOME"), env::var_os("HOME"));
    let project_dir = env::var_os("CLAUDE_PROJECT_DIR")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute());
    let handled = agent_filetree::claude::hook::handle(
        &input,
        &agent_filetree::claude::hook::Env {
            state_home: state_home.as_deref(),
            project_dir: project_dir.as_deref(),
            now: SystemTime::now(),
        },
    );

    if let Err(e) = handled {
        let _ = writeln!(io::stderr(), "agent-filetree hook: {e:#}");
    }

    ExitCode::SUCCESS
}

fn run(cli: &Cli) -> anyhow::Result<End> {
    let root = resolve_root(&cli.root)?;

    let sections = load_config_file(
        config::path(env::var_os("XDG_CONFIG_HOME"), env::var_os("HOME")).as_deref(),
    )?;

    let state_home = agent_filetree::state_home(env::var_os("XDG_STATE_HOME"), env::var_os("HOME"))
        .context("set XDG_STATE_HOME or HOME so agent-filetree has somewhere to write its log")?;
    let _log_guard = logging::init(&logging::log_dir(&state_home), cli.log_level)?;
    let sources = Sources {
        zoxide: "zoxide".into(),
        history: recent::history_file(&state_home),
        home: env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|home| home.is_absolute()),
    };

    let service_file = cli
        .service_file
        .clone()
        .or_else(|| opencode::default_service_file(env::var_os("XDG_STATE_HOME"), env::var_os("HOME")))
        .context("set XDG_STATE_HOME or HOME, or pass --service-file, so agent-filetree can find OpenCode")?;

    let _span = tracing::info_span!(
        "companion",
        pid = std::process::id(),
        pane = cli.pane.as_deref()
    )
    .entered();
    tracing::info!(
        version = %Version::OWN,
        root = %root.display(),
        parent_pid = cli.parent_pid,
        service_file = %service_file.display(),
        "starting"
    );

    let tree = Tree::new(&root, SortOrder::default(), &RealFs)
        .with_context(|| format!("--root {}", root.display()))?;
    let glyphs = sections.theme.glyphs.resolve(|key| env::var(key).ok());

    let pane = cli
        .pane
        .as_ref()
        .map(|pane| {
            let paths =
                agent_filetree_core::channel_paths(&state_home.join("agent-filetree"), pane)
                    .context("the state directory is too long for the reporter's socket")?;
            anyhow::Ok(PaneChannel {
                pane: pane.clone(),
                paths,
            })
        })
        .transpose()?;

    let mut app = App::new(tree, glyphs, sections);
    app.set_version(Version::OWN);
    app.note_project(&RealFs);

    let result = run_tui(
        cli,
        &mut app,
        Session {
            service_file,
            sessions_dir: claude::sessions_dir(&state_home),
            pane,
        },
        sources,
    );
    match &result {
        Ok(()) => tracing::info!("exiting"),
        Err(e) => tracing::error!(error = format!("{e:#}"), "exiting on error"),
    }

    result.map(|()| {
        if app.is_rebuilt() {
            End::Rebuilt
        } else {
            End::Quit
        }
    })
}

/// Where the companion learns which session to follow.
struct Session {
    service_file: PathBuf,
    /// Claude Code's session files.
    sessions_dir: PathBuf,
    /// `--pane`'s reporter channel; `None` follows the latest root session under `--root`.
    pane: Option<PaneChannel>,
}

/// Follows the agent `session`'s pane Focus names, or the latest `OpenCode` root session
/// under `root` when it has no pane, and returns the sinks its context jobs go to, which
/// follow the agent the pane focuses.
fn spawn_follower(
    producers: &mut JoinSet<()>,
    session: Session,
    root: &Path,
    events: &mpsc::Sender<AppEvent>,
) -> event_loop::ContextSinks {
    let (agent_tx, agent) = tokio::sync::watch::channel(Agent::Opencode);
    let context = event_loop::spawn_context(
        producers,
        event_loop::ContextConfig {
            service_file: session.service_file.clone(),
            sessions_dir: session.sessions_dir.clone(),
            debounce: CONTEXT_DEBOUNCE,
            agent,
            pid: std::process::id(),
        },
        events.clone(),
    );
    let service_file = session.service_file;
    let opencode_config = move |follow| opencode::FollowConfig {
        service_file: service_file.clone(),
        limits: StreamLimits::DEFAULT,
        follow,
        now: epoch_ms,
        commit_files: commits::git_commit_files,
        backfill_cap: BACKFILL_CAP,
    };

    let out = event_loop::spawn_followed(producers, events.clone());
    let Some(channel) = session.pane else {
        producers.spawn(opencode::follow_session(
            opencode_config(Follow::Under(root.to_path_buf())),
            out,
        ));
        return context;
    };

    let (focus_tx, focus_rx) = mpsc::channel(16);
    producers.spawn(focus::follow_pane(channel, focus::RECONNECT, focus_tx));
    let sessions_dir = session.sessions_dir;
    producers.spawn(follow::by_agent(focus_rx, move |agent, focus| {
        // by_agent calls this on the first Focus and whenever the pane's agent changes.
        agent_tx.send_replace(agent);
        match agent {
            Agent::Opencode => {
                opencode::follow_session(opencode_config(Follow::Pane(focus)), out.clone()).boxed()
            }
            Agent::ClaudeCode => claude::follower::follow_session(
                claude::follower::FollowConfig {
                    sessions_dir: sessions_dir.clone(),
                    focus,
                    poll: claude::follower::POLL,
                    commit_files: commits::git_commit_files,
                    backfill_cap: BACKFILL_CAP,
                },
                out.clone(),
            )
            .boxed(),
        }
    }));

    context
}

fn run_tui(cli: &Cli, app: &mut App, session: Session, sources: Sources) -> anyhow::Result<()> {
    // Current-thread: tasks poll inside the entered companion span, so their lines carry pid and pane.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("building the async runtime")?;
    let runtime_guard = runtime.enter();

    // Before ratatui::try_init: no signal meets a raw terminal without a handler, and a failure here exits before the terminal changes.
    let (events_tx, mut events) = mpsc::channel(64);
    let mut producers = JoinSet::new();
    event_loop::spawn_termination_signals(&mut producers, events_tx.clone())?;
    let context = spawn_follower(&mut producers, session, app.root(), &events_tx);

    let (scanner, scan_results) = Scanner::spawn(ScanLimits::DEFAULT, Instant::now);
    event_loop::spawn_scan_results(&mut producers, scan_results, events_tx.clone());
    let diffs = DiffReader::new(diff_config(env::var("GIT_PAGER").ok(), app.diff_groups()));
    let (previewer, preview_results) = Previewer::spawn(PREVIEW_PAUSE, diffs);
    producers.spawn_blocking(event_loop::forward(
        preview_results,
        events_tx.clone(),
        AppEvent::Previewed,
    ));
    let (searcher, search_results) = Searcher::spawn(SearchLimits::DEFAULT, Instant::now);
    producers.spawn_blocking(event_loop::forward(
        search_results,
        events_tx.clone(),
        AppEvent::Found,
    ));
    let (grepper, grep_results) = Grepper::spawn(env::var_os("PATH").unwrap_or_default());
    producers.spawn_blocking(event_loop::forward(
        grep_results,
        events_tx.clone(),
        AppEvent::Grepped,
    ));
    let (recent, ranked) = Recent::spawn(sources);
    producers.spawn_blocking(event_loop::forward(
        ranked,
        events_tx.clone(),
        AppEvent::Ranked,
    ));
    recent.submit(RecentJob::Record(app.root().to_path_buf()));
    let (watcher, changes) = Watcher::spawn(Backend::Native, Instant::now);
    producers.spawn_blocking(event_loop::forward(
        changes,
        events_tx.clone(),
        AppEvent::Changed,
    ));
    let git = spawn_git_reader(&mut producers, events_tx.clone());
    let own_block = OwnBlock::new(env::var_os("REX_BLOCK"));
    if let Some(own) = own_block.clone() {
        spawn_visibility_watch(&mut producers, own, events_tx.clone());
    }
    let agent_pane = AgentPane::new(cli.pane.clone(), own_block.as_ref());
    // Lives until the terminal is restored; dropping it stops each worker, which ends its
    // forwarder.
    let mut workers = event_loop::Workers {
        scanner,
        previewer,
        searcher,
        grepper,
        recent,
        watcher,
        launcher: Launcher::new(own_block.clone()),
        git,
        context,
        paster: spawn_paster(&mut producers, agent_pane, events_tx.clone()),
        rex: spawn_rex_link(
            &mut producers,
            own_block,
            cli.pane.clone(),
            events_tx.clone(),
        ),
        nvim: spawn_nvim_link(&mut producers, app.editor(), events_tx.clone()),
    };

    if let Some(pid) = cli.parent_pid {
        event_loop::spawn_parent_watch(&mut producers, Pid::from_raw(pid), events_tx.clone());
    }

    let mut terminal = ratatui::try_init().context("setting up the terminal")?;
    logging::log_panics();
    // Before the image query, whose own late DA1 reply would end this read early. The image
    // query drops colour replies that miss this read, so their band waits for the next focus
    // gain.
    start_reading_colours(app);
    // After try_init: on a timeout ratatui-image's query leaves ICANON and ECHO off, which raw
    // mode already has off and the exit restore turns back on. Before the input thread, which
    // would eat the replies.
    let picker = query_image_picker();
    let mut corners = can_round(&picker, app.glyphs()).then(Corners::default);
    app.set_image_picker(picker);

    app.set_time_zone(system_time_zone());
    enable_reports(&mut terminal);
    // After focus reporting is on, so a change of focus after Rex answers is always heard.
    workers.rex.submit(rex::Request::Locate);

    let result = runtime.block_on(event_loop::run(
        &mut terminal,
        app,
        event_loop::spawn_input(events_tx),
        &mut events,
        &mut producers,
        &mut workers,
        corners.as_mut(),
    ));

    restore_terminal(terminal, corners);
    hand_back_rex(app, &workers);

    // Dropping the runtime would wait for its blocking tasks, which end with the workers and the
    // events they send.
    drop((events, producers, runtime_guard));
    let deadline = Instant::now() + rex::CALL_LIMIT;
    stop_workers(workers, deadline);
    runtime.shutdown_timeout(deadline.saturating_duration_since(Instant::now()));

    result
}

/// Puts back the layout an open look changed, then, after a quit the user asked for, gives the
/// focus to the pane the companion was opened from. `workers` does both in that order once it
/// is dropped, at the latest.
fn hand_back_rex(app: &mut App, workers: &event_loop::Workers) {
    app.close_look();
    workers.submit_rex(app);

    if app.quit_by_user() {
        workers.rex.submit(rex::Request::GoToAgent);
    }
}

/// Drops `workers`, which finishes their queued calls of `rex` and ends Neovim, and waits for that
/// until `deadline`: a stuck Rex server would take its limit for each call.
fn stop_workers(workers: event_loop::Workers, deadline: Instant) {
    let (stopped, workers_done) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        drop(workers);
        drop(stopped);
    });

    let left = deadline.saturating_duration_since(Instant::now());
    if workers_done.recv_timeout(left) == Err(RecvTimeoutError::Timeout) {
        tracing::warn!("exiting with workers unfinished");
    }
}

/// The colours the terminal says it draws, for Neovim to use.
fn colours() -> Colours {
    let is_true = env::var_os("COLORTERM").is_some_and(|it| it == "truecolor" || it == "24bit");
    if is_true {
        Colours::True
    } else {
        Colours::Indexed
    }
}

/// Asks the terminal to report the mouse and changes of focus, and to tell pasted text from typed.
fn enable_reports(terminal: &mut DefaultTerminal) {
    if let Err(error) = execute!(
        terminal.backend_mut(),
        EnableMouseCapture,
        EnableFocusChange,
        EnableBracketedPaste
    ) {
        tracing::warn!(%error, "mouse, focus and paste reporting not enabled");
    }
}

/// Gives the shell its terminal back on a normal exit, without the pictures of `corners`;
/// `logging::log_panics` does it on a panic.
fn restore_terminal(mut terminal: DefaultTerminal, corners: Option<Corners>) {
    let pictures = corners.map(|mut corners| corners.clear());
    if let Err(error) = execute!(
        terminal.backend_mut(),
        Print(pictures.unwrap_or_default()),
        SetCursorStyle::DefaultUserShape,
        DisableBracketedPaste,
        DisableFocusChange,
        DisableMouseCapture,
        SetTitle("")
    )
    .and(terminal.show_cursor())
    .and(ratatui::try_restore())
    {
        tracing::debug!(%error, "terminal not restored");
    }
    // Terminal's Drop re-shows a cursor it still thinks hidden and eprintln!s on failure, which panics on a dead tty.
    std::mem::forget(terminal);
}

/// Starts the git worker and forwards its reads into the loop's events.
fn spawn_git_reader(producers: &mut JoinSet<()>, events: mpsc::Sender<AppEvent>) -> GitReader {
    let (git, reads) = GitReader::spawn(GIT_POLL, commits::run_git, Instant::now);
    producers.spawn_blocking(event_loop::forward(reads, events, AppEvent::GitRead));

    git
}

/// Starts the Rex worker for the companion's `own` block and the agent's `pane`, and forwards what
/// Rex answers into the loop's events.
fn spawn_rex_link(
    producers: &mut JoinSet<()>,
    own: Option<OwnBlock>,
    pane: Option<String>,
    events: mpsc::Sender<AppEvent>,
) -> rex::Link {
    let blocks = rex::Blocks {
        own,
        agent: pane.filter(|pane| !pane.is_empty()),
    };
    let (link, news) = rex::Link::spawn("rex".into(), blocks, STATUS_POLL);
    producers.spawn_blocking(event_loop::forward(news, events, AppEvent::Rex));

    link
}

/// Starts the thread that runs `editor` when a look first asks for Neovim, and forwards what it tells
/// into the loop's events.
fn spawn_nvim_link(
    producers: &mut JoinSet<()>,
    editor: &OsStr,
    events: mpsc::Sender<AppEvent>,
) -> nvim::Link {
    let (link, news) = nvim::Link::spawn(editor.to_owned(), colours());
    producers.spawn_blocking(event_loop::forward(news, events, AppEvent::Nvim));

    link
}

/// Watches whether the pane `own` is on screen, and forwards each answer into the loop's events.
fn spawn_visibility_watch(
    producers: &mut JoinSet<()>,
    own: OwnBlock,
    events: mpsc::Sender<AppEvent>,
) {
    let (news, mut seen) = mpsc::channel(4);
    producers.spawn(rex::watch_visibility(
        "rex".into(),
        own,
        VISIBILITY_RETRY,
        news,
    ));
    producers.spawn(async move {
        while let Some(visibility) = seen.recv().await {
            let news = rex::News::Visibility(visibility);
            if events.send(AppEvent::Rex(news)).await.is_err() {
                return;
            }
        }
    });
}

/// Starts the paste worker and forwards its failures into the loop's events.
fn spawn_paster(
    producers: &mut JoinSet<()>,
    pane: Result<AgentPane, PasteError>,
    events: mpsc::Sender<AppEvent>,
) -> Paster {
    let (paster, failures) = Paster::spawn("rex".into(), pane);
    producers.spawn_blocking(event_loop::forward(failures, events, AppEvent::PasteFailed));

    paster
}

/// The preview's diffs: read with the real git and clock, a folder's files in the order
/// `groups` gives, and drawn through `git_pager`, the `GIT_PAGER` the companion started with.
fn diff_config(git_pager: Option<String>, groups: DiffGroups) -> DiffConfig {
    DiffConfig {
        git: commits::run_git,
        git_pager,
        timeout: PAGER_TIMEOUT,
        now: Instant::now,
        groups,
    }
}

/// Sets the cursor band from the terminal's colours, and has `app` ask again on each focus gain,
/// even if the terminal didn't answer now. Does neither when stdin or stdout isn't a terminal,
/// or under `NO_COLOR`, when crossterm writes no colours.
fn start_reading_colours(app: &mut App) {
    if Colored::ansi_color_disabled_memoized() {
        app.set_colour_output(ColourOutput::None);
        return;
    }
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return;
    }

    if let Some(colours) = query_terminal_colours() {
        app.recolour(&colours);
    }
    app.reread_colours_on_focus();
}

/// Asks the terminal for its colours. `None` when it doesn't give them all in time.
fn query_terminal_colours() -> Option<TerminalColours> {
    let mut stdout = io::stdout();
    let request = terminal_colours::request();
    if let Err(error) = stdout
        .write_all(request.as_bytes())
        .and_then(|()| stdout.flush())
    {
        tracing::warn!(%error, "terminal colours not asked for");
        return None;
    }

    match terminal_colours::read(io::stdin(), COLOUR_QUERY_TIMEOUT, Instant::now) {
        Ok(colours) => {
            tracing::info!(answered = colours.is_some(), "terminal colours");
            colours
        }
        Err(error) => {
            tracing::warn!(%error, "terminal colours not read");
            None
        }
    }
}

/// Asks the terminal which image protocol it speaks, falling back to half-blocks.
fn query_image_picker() -> Picker {
    let options = QueryStdioOptions {
        timeout_ms: IMAGE_QUERY_TIMEOUT_MS,
        ..QueryStdioOptions::default()
    };
    let picker = Picker::from_query_stdio_with_options(options).unwrap_or_else(|error| {
        tracing::warn!(%error, "image protocol query failed");
        Picker::halfblocks()
    });
    tracing::info!(protocol = ?picker.protocol_type(), "image protocol");

    picker
}

/// Whether corners can be pictures over the ends of the grounds that `glyphs` draw: the terminal
/// takes Kitty's, and not through tmux, which passes on only what is wrapped for it.
fn can_round(picker: &Picker, glyphs: &Glyphs) -> bool {
    picker.protocol_type() == ProtocolType::Kitty
        && !picker.tmux_detected()
        && !glyphs.ground_start.is_empty()
}

/// The system's time zone, or UTC when it can't be read.
fn system_time_zone() -> TimeZone {
    TimeZone::try_system().unwrap_or_else(|error| {
        tracing::warn!(%error, "no system time zone; showing UTC");
        TimeZone::UTC
    })
}

/// Loads the config file at `path`, taking every default when there's no path or no file there.
fn load_config_file(path: Option<&Path>) -> anyhow::Result<Sections> {
    let Some(path) = path else {
        return Ok(load_config("")?);
    };

    let text = match fs::read_to_string(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        result => result.with_context(|| format!("reading {}", path.display()))?,
    };

    load_config(&text).with_context(|| path.display().to_string())
}

/// Takes every section from `text`, so a bad key anywhere stops startup.
fn load_config(text: &str) -> Result<Sections, toml::de::Error> {
    let mut config = Config::new(text);
    let sections = Sections {
        keymap: Keymap::load(&mut config, &app::actions(), app::FEED_ONLY)?,
        theme: config.section()?,
        tree: config.section()?,
        activity: config.section()?,
        feed: config.section()?,
        preview: config.section()?,
        editor: config.section()?,
        shimmer: config.section()?,
        auto_collapse: config.section()?,
        footer: config.section()?,
        branch_row: config.section()?,
        palette: config.section()?,
        pane: config.section()?,
    };
    config.finish()?;

    Ok(sections)
}

/// Milliseconds since the Unix epoch; 0 for a clock set before it.
fn epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

fn resolve_root(root: &Path) -> anyhow::Result<PathBuf> {
    let resolved = fs::canonicalize(root).with_context(|| format!("--root {}", root.display()))?;

    anyhow::ensure!(
        resolved.is_dir(),
        "--root {}: not a directory",
        root.display()
    );

    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    use agent_filetree::config::{Config, Section};
    use agent_filetree::theme;

    use super::{app, load_config, resolve_root};

    const CONFIG_DOC: &str = include_str!("../../../docs/config.md");
    const REFERENCE: &str = include_str!("../../../docs/reference.md");
    const GUIDE: &str = include_str!("../../../docs/guide.md");

    /// The toml block under `## Defaults` in docs/config.md.
    fn documented_defaults() -> &'static str {
        let (_, rest) = CONFIG_DOC
            .split_once("## Defaults")
            .and_then(|(_, rest)| rest.split_once("```toml\n"))
            .expect("a toml block under ## Defaults");
        let (defaults, _) = rest.split_once("```").expect("a closed toml block");

        defaults
    }

    #[test]
    fn the_documented_config_is_the_default() {
        let defaults = documented_defaults();

        let tables: Vec<String> = defaults
            .parse::<toml::Table>()
            .unwrap()
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        let mut expected = [
            "keymap",
            app::Feed::NAME,
            theme::Theme::NAME,
            app::TreeSection::NAME,
            app::ActivitySection::NAME,
            app::Shimmer::NAME,
            app::AutoCollapse::NAME,
            app::FooterSection::NAME,
            app::BranchRowSection::NAME,
            app::PaletteSection::NAME,
            app::PaneSection::NAME,
            agent_filetree::preview::Preview::NAME,
            agent_filetree::launch::Editor::NAME,
        ];
        expected.sort_unstable();
        assert_eq!(tables, expected);

        assert_eq!(load_config(defaults).unwrap(), load_config("").unwrap());
        assert_default::<theme::Theme>(defaults);
        assert_default::<app::TreeSection>(defaults);
        assert_default::<app::ActivitySection>(defaults);
        assert_default::<app::Shimmer>(defaults);
        assert_default::<app::AutoCollapse>(defaults);
        assert_default::<app::FooterSection>(defaults);
        assert_default::<app::BranchRowSection>(defaults);
        assert_default::<app::PaletteSection>(defaults);
        assert_default::<app::PaneSection>(defaults);
        assert_default::<agent_filetree::preview::Preview>(defaults);
        assert_default::<agent_filetree::launch::Editor>(defaults);
    }

    #[test]
    fn every_action_has_a_documented_default() {
        let defaults = documented_defaults().parse::<toml::Table>().unwrap();
        let keymap = defaults["keymap"].as_table().expect("a [keymap] table");

        for action in app::actions() {
            let name = action.name;
            assert!(keymap.contains_key(name), "[keymap] lacks {name}");
        }
    }

    /// `docs/reference.md` holds exactly one `| Keys | Does | Action |` row per key action, as
    /// the code defines it, and no other row that starts with a backticked cell.
    #[test]
    fn every_action_is_in_the_reference() {
        let actions = app::actions();
        for action in &actions {
            let keys: Vec<String> = action
                .default_keys
                .iter()
                .map(|key| format!("`{key}`"))
                .collect();
            let row = format!(
                "| {} | {} | `{}` |",
                keys.join(", "),
                action.description,
                action.name
            );

            let found = REFERENCE.lines().filter(|line| *line == row).count();
            assert_eq!(found, 1, "docs/reference.md needs exactly one row\n{row}");
        }

        let rows = REFERENCE
            .lines()
            .filter(|line| line.starts_with("| `"))
            .count();
        assert_eq!(rows, actions.len(), "docs/reference.md's action row count");
    }

    /// Each key `docs/guide.md` names, with the action its step relies on.
    const GUIDE_KEYS: &[(&str, &str)] = &[
        ("j", "down"),
        ("k", "up"),
        ("l", "open"),
        ("h", "close_node"),
        ("w", "next_changed"),
        ("b", "prev_changed"),
        ("f", "go_to_agent_file"),
        ("T", "toggle_touched"),
        ("?", "help"),
        ("/", "search"),
        ("m", "menu"),
        ("A", "toggle_feed"),
        ("]c", "next_change"),
        ("[c", "prev_change"),
        ("d", "toggle_diff"),
        ("Space", "look"),
        ("]f", "next_changed"),
        ("Ctrl-w w", "switch_region"),
        ("Ctrl-w z", "look"),
        ("Space", "inspect"),
        ("Ctrl-w j", "enter_feed"),
        ("@", "insert_path"),
        ("v", "mark"),
        ("ga", "go_to_agent"),
        ("a", "send_context"),
        ("gc", "clear_context"),
        ("gr", "references"),
        ("Enter", "open_page"),
        ("n", "search_next"),
        ("Esc", "clear_marks"),
        ("g/", "grep"),
        ("zi", "jump"),
        ("e", "edit"),
        ("t", "shell"),
        ("y", "yank_relative"),
        ("_", "follow_agent"),
        ("H", "toggle_dotfiles"),
        ("q", "quit"),
    ];

    /// The guide spells some keys as a keyboard does; this is the keymap's notation for each.
    fn notation(guide_key: &str) -> &str {
        match guide_key {
            "Space" => "<Space>",
            "Enter" => "<CR>",
            "Esc" => "<Esc>",
            "Ctrl-w j" => "<C-w>j",
            "Ctrl-w w" => "<C-w>w",
            "Ctrl-w z" => "<C-w>z",
            key => key,
        }
    }

    #[test]
    fn the_guide_names_each_key_by_its_default() {
        let named: BTreeSet<&str> = GUIDE
            .split("<kbd>")
            .skip(1)
            .map(|rest| rest.split_once("</kbd>").expect("a closed <kbd>").0)
            .collect();
        let known: BTreeSet<&str> = GUIDE_KEYS.iter().map(|(key, _)| *key).collect();
        assert_eq!(named, known, "docs/guide.md's keys and GUIDE_KEYS");

        let actions = app::actions();
        for (key, name) in GUIDE_KEYS {
            let action = actions
                .iter()
                .find(|action| action.name == *name)
                .unwrap_or_else(|| panic!("no action is named {name}"));
            assert!(
                action.default_keys.contains(&notation(key)),
                "docs/guide.md says {key} for {name}, whose defaults are {:?}",
                action.default_keys
            );
        }
    }

    fn assert_default<T: Section + PartialEq + std::fmt::Debug>(text: &str) {
        assert_eq!(Config::new(text).section::<T>().unwrap(), T::default());
    }

    #[test]
    fn resolve_root_names_a_missing_root() {
        let error = resolve_root(Path::new("/definitely/missing")).unwrap_err();

        assert!(
            format!("{error:#}").starts_with("--root /definitely/missing: "),
            "{error:#}"
        );
    }

    #[test]
    fn resolve_root_rejects_a_file() {
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");

        let error = resolve_root(&file).unwrap_err();

        assert_eq!(
            error.to_string(),
            format!("--root {}: not a directory", file.display())
        );
    }
}
