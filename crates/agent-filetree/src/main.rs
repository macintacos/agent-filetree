//! The companion binary: a file tree that follows a coding agent's session.

mod app;
mod cli;
mod event_loop;
mod logging;
mod ui;

use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use agent_filetree::config::{self, Config};
use agent_filetree::keymap::Keymap;
use agent_filetree::{opencode, settings};
use anyhow::Context;
use clap::Parser;
use crossterm::event::EventStream;
use nix::unistd::Pid;
use tokio::sync::mpsc;
use tokio::task::JoinSet;

use crate::app::App;
use crate::cli::Cli;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // Not eprintln!, which panics when the pane, and so stderr, is gone.
            let _ = writeln!(io::stderr(), "agent-filetree: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> anyhow::Result<()> {
    let cli = Cli::parse();

    let root = resolve_root(&cli.root)?;

    let config_path = config::path(env::var_os("XDG_CONFIG_HOME"), env::var_os("HOME"));
    let config_text = read_config(config_path.as_deref())?;
    // With no path the text is empty, which can't fail, so the empty context never shows.
    let (keymap, feed) = load_config(&config_text).with_context(|| {
        config_path
            .as_deref()
            .map_or_else(String::new, |path| path.display().to_string())
    })?;

    let log_dir = logging::log_dir(env::var_os("XDG_STATE_HOME"), env::var_os("HOME"))
        .context("set XDG_STATE_HOME or HOME so agent-filetree has somewhere to write its log")?;
    let _log_guard = logging::init(&log_dir, cli.log_level)?;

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
        version = env!("CARGO_PKG_VERSION"),
        root = %root.display(),
        parent_pid = cli.parent_pid,
        service_file = %service_file.display(),
        "starting"
    );

    let result = run_tui(
        &cli,
        &App::new(root, keymap, feed.height.get()),
        service_file,
    );
    match &result {
        Ok(()) => tracing::info!("exiting"),
        Err(e) => tracing::error!(error = format!("{e:#}"), "exiting on error"),
    }
    result
}

fn run_tui(cli: &Cli, app: &App, service_file: PathBuf) -> anyhow::Result<()> {
    // Current-thread: tasks poll inside the entered companion span, so their lines carry pid and pane.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("building the async runtime")?;
    let _runtime_guard = runtime.enter();

    // Before ratatui::try_init: no signal meets a raw terminal without a handler, and a failure here exits before the terminal changes.
    let (events_tx, mut events) = mpsc::channel(64);
    let mut producers = JoinSet::new();
    event_loop::spawn_termination_signals(&mut producers, events_tx.clone())?;
    event_loop::spawn_opencode(&mut producers, service_file, events_tx.clone());
    if let Some(pid) = cli.parent_pid {
        event_loop::spawn_parent_watch(&mut producers, Pid::from_raw(pid), events_tx);
    }

    let mut terminal = ratatui::try_init().context("setting up the terminal")?;
    logging::log_panics();

    // Lets tests/it/lifecycle.rs force a panic while the terminal is raw.
    #[cfg(debug_assertions)]
    assert!(
        env::var_os("AGENT_FILETREE_TEST_PANIC").is_none(),
        "AGENT_FILETREE_TEST_PANIC is set"
    );

    let result = runtime.block_on(event_loop::run(
        &mut terminal,
        app,
        EventStream::new(),
        &mut events,
        &mut producers,
    ));

    if let Err(error) = terminal.show_cursor().and(ratatui::try_restore()) {
        tracing::debug!(%error, "terminal not restored");
    }
    // Terminal's Drop re-shows a cursor it still thinks hidden and eprintln!s on failure, which panics on a dead tty.
    std::mem::forget(terminal);

    result
}

/// The config file's text: empty when there's no path or no file there.
fn read_config(path: Option<&Path>) -> anyhow::Result<String> {
    let Some(path) = path else {
        return Ok(String::new());
    };

    match fs::read_to_string(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        result => result.with_context(|| format!("reading {}", path.display())),
    }
}

/// Takes every section from `text`, so a bad key anywhere stops startup.
fn load_config(text: &str) -> Result<(Keymap, ui::Feed), toml::de::Error> {
    let mut config = Config::new(text);
    let keymap = Keymap::load(&mut config, app::ACTIONS)?;
    let feed = config.section::<ui::Feed>()?;
    config.section::<settings::Theme>()?;
    config.section::<settings::TreeColumns>()?;
    config.section::<settings::Shimmer>()?;
    config.section::<settings::AutoCollapse>()?;
    config.section::<settings::Preview>()?;
    config.section::<settings::Editor>()?;
    config.finish()?;

    Ok((keymap, feed))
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
    use std::path::Path;

    use agent_filetree::config::{Config, Section};
    use agent_filetree::keymap::Keymap;
    use agent_filetree::settings;

    use super::{app, load_config, resolve_root, ui};

    #[test]
    fn the_documented_config_is_the_default() {
        let doc = include_str!("../../../docs/config.md");
        let (_, rest) = doc.split_once("```toml\n").expect("a toml block");
        let (defaults, _) = rest.split_once("```").expect("a closed toml block");

        let (keymap, feed) = load_config(defaults).unwrap();

        assert_eq!(
            keymap,
            Keymap::load(&mut Config::new(""), app::ACTIONS).unwrap()
        );
        assert_eq!(feed, ui::Feed::default());
        assert_default::<settings::Theme>(defaults);
        assert_default::<settings::TreeColumns>(defaults);
        assert_default::<settings::Shimmer>(defaults);
        assert_default::<settings::AutoCollapse>(defaults);
        assert_default::<settings::Preview>(defaults);
        assert_default::<settings::Editor>(defaults);
    }

    fn assert_default<T: Section + Default + PartialEq + std::fmt::Debug>(text: &str) {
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
