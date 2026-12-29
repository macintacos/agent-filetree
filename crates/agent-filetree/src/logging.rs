//! The companion's log file and panic logging.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Context;
use tracing::level_filters::LevelFilter;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};

/// Where the log files go: `<state>/agent-filetree/logs`, under [`agent_filetree::state_home`].
pub fn log_dir(state_home: &Path) -> PathBuf {
    state_home.join("agent-filetree/logs")
}

/// Sends tracing output at `level` to a daily `agent-filetree.<date>.log` in `dir`, keeping
/// seven. Dropping the returned guard flushes the file, so hold it until exit. Installs the
/// global subscriber, so call it once.
pub fn init(dir: &Path, level: LevelFilter) -> anyhow::Result<WorkerGuard> {
    fs::create_dir_all(dir).with_context(|| format!("creating log directory {}", dir.display()))?;

    let appender = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("agent-filetree")
        .filename_suffix("log")
        .max_log_files(7)
        .build(dir)
        .with_context(|| format!("opening a log file in {}", dir.display()))?;
    let (writer, guard) = tracing_appender::non_blocking(appender);

    tracing_subscriber::fmt()
        .with_writer(writer)
        .with_ansi(false)
        .with_max_level(level)
        .init();

    Ok(guard)
}

/// Replaces the panic hook with one that logs the panic, restores the terminal if it can, then
/// runs std's default hook.
pub fn log_panics() {
    // Drops ratatui's hook, whose restore() panics again on a dead tty and aborts.
    drop(std::panic::take_hook());
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = info.payload_as_str().unwrap_or("non-string panic payload");
        tracing::error!(
            payload,
            location = info.location().map(tracing::field::display),
            "panicked"
        );
        let _ = crossterm::execute!(
            std::io::stdout(),
            crossterm::cursor::SetCursorStyle::DefaultUserShape,
            crossterm::event::DisableBracketedPaste,
            crossterm::event::DisableFocusChange,
            crossterm::event::DisableMouseCapture,
            crossterm::terminal::SetTitle("")
        );
        let _ = ratatui::try_restore();
        // A panic in the middle of a frame leaves the terminal holding the picture before it.
        let _ = crossterm::execute!(
            std::io::stdout(),
            crossterm::terminal::EndSynchronizedUpdate
        );
        default_hook(info);
    }));
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::log_dir;

    #[test]
    fn log_dir_lives_under_the_state_home() {
        assert_eq!(
            log_dir(Path::new("/state")),
            PathBuf::from("/state/agent-filetree/logs")
        );
    }
}
