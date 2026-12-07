//! The companion's log file and panic logging.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Context;
use tracing::level_filters::LevelFilter;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};

/// Where the log files go: `$XDG_STATE_HOME/agent-filetree/logs`, or
/// `$HOME/.local/state/agent-filetree/logs` when `XDG_STATE_HOME` is unset, empty or relative.
/// `None` when neither gives a directory.
pub fn log_dir(xdg_state_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let state_dir = xdg_state_home
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| {
            home.map(PathBuf::from)
                .filter(|dir| dir.is_absolute())
                .map(|home| home.join(".local/state"))
        })?;

    Some(state_dir.join("agent-filetree/logs"))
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
        let _ = crossterm::execute!(std::io::stdout(), crossterm::event::DisableMouseCapture);
        let _ = ratatui::try_restore();
        default_hook(info);
    }));
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::log_dir;

    #[test]
    fn log_dir_uses_an_absolute_xdg_state_home() {
        assert_eq!(
            log_dir(Some("/state".into()), Some("/home/me".into())),
            Some(PathBuf::from("/state/agent-filetree/logs"))
        );
    }

    #[test]
    fn log_dir_falls_back_to_home_when_xdg_state_home_is_unset_empty_or_relative() {
        let expected = Some(PathBuf::from("/home/me/.local/state/agent-filetree/logs"));

        assert_eq!(log_dir(None, Some("/home/me".into())), expected);
        assert_eq!(log_dir(Some("".into()), Some("/home/me".into())), expected);
        assert_eq!(
            log_dir(Some("state".into()), Some("/home/me".into())),
            expected
        );
    }

    #[test]
    fn log_dir_is_none_without_either() {
        assert_eq!(log_dir(None, None), None);
        assert_eq!(log_dir(Some("relative".into()), Some("".into())), None);
    }
}
