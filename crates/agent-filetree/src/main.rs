mod app;
mod cli;
mod logging;
mod ui;

use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Parser;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind};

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

    let mut terminal = ratatui::init();
    let result = show_placeholder_until_quit(&mut terminal, &app);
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

fn show_placeholder_until_quit(terminal: &mut DefaultTerminal, app: &App) -> io::Result<()> {
    loop {
        terminal.draw(|frame| ui::draw(frame, app))?;
        if let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
            && key.code == KeyCode::Char('q')
        {
            return Ok(());
        }
    }
}
