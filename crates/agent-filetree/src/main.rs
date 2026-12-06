mod app;
mod cli;
mod event_loop;
mod logging;
mod ui;

use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Parser;
use crossterm::event::EventStream;
use nix::unistd::Pid;
use tokio::sync::mpsc;

use crate::app::App;
use crate::cli::Cli;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("agent-filetree: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> io::Result<()> {
    let cli = Cli::parse();

    let root = resolve_root(&cli.root)?;

    let log_dir =
        logging::log_dir(env::var_os("XDG_STATE_HOME"), env::var_os("HOME")).ok_or_else(|| {
            io::Error::other(
                "set XDG_STATE_HOME or HOME so agent-filetree has somewhere to write its log",
            )
        })?;
    let _log_guard = logging::init(&log_dir, cli.log_level)?;

    let _span = tracing::info_span!(
        "companion",
        pid = std::process::id(),
        pane = cli.pane.as_deref()
    )
    .entered();
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        root = %root.display(),
        parent_pid = cli.parent_pid,
        service_file = cli.service_file.as_deref().map(|p| p.display().to_string()),
        "starting"
    );

    let app = App::new(root);

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let _context = runtime.enter();
    let (events_tx, mut events) = mpsc::channel(64);
    event_loop::spawn_termination_signals(events_tx.clone())?;
    if let Some(pid) = cli.parent_pid {
        event_loop::spawn_parent_watch(Pid::from_raw(pid), events_tx);
    }

    let mut terminal = ratatui::init();
    logging::log_panics();
    #[cfg(debug_assertions)]
    assert!(
        env::var_os("AGENT_FILETREE_TEST_PANIC").is_none(),
        "AGENT_FILETREE_TEST_PANIC is set"
    );
    let result = runtime.block_on(event_loop::run(
        &mut terminal,
        &app,
        EventStream::new(),
        &mut events,
    ));
    ratatui::restore();
    result
}

fn resolve_root(root: &Path) -> io::Result<PathBuf> {
    let resolved = fs::canonicalize(root)
        .map_err(|e| io::Error::new(e.kind(), format!("--root {}: {e}", root.display())))?;

    if !resolved.is_dir() {
        return Err(io::Error::other(format!(
            "--root {}: not a directory",
            root.display()
        )));
    }

    Ok(resolved)
}
