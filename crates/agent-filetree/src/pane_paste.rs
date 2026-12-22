//! Pasting paths into the prompt of the agent in the companion's `--pane`, through `rex send`.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

/// Why no path reached the agent's prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasteError {
    /// The companion started without `--pane`.
    NoPane,
    /// `REX_BLOCK` is unset, so the companion is not in Rex.
    NotInRex,
    /// A path is not UTF-8 or holds a control character.
    UnsafeName,
    /// `rex send` failed or did not start.
    NotSent,
}

/// The Rex block the agent runs in: the only block a paste is sent to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentPane(String);

impl AgentPane {
    /// The block `--pane` names, given the companion's own `REX_BLOCK`.
    ///
    /// # Errors
    ///
    /// [`PasteError::NoPane`] without a pane, else [`PasteError::NotInRex`] without an own
    /// block; an empty one counts as missing.
    pub fn new(pane: Option<String>, own_block: Option<&OsStr>) -> Result<Self, PasteError> {
        let pane = pane
            .filter(|pane| !pane.is_empty())
            .ok_or(PasteError::NoPane)?;
        if own_block.is_none_or(OsStr::is_empty) {
            return Err(PasteError::NotInRex);
        }

        Ok(Self(pane))
    }
}

/// One bracketed paste per path, each ` @<path> `, relative to `directory` when under it.
///
/// # Errors
///
/// [`PasteError::UnsafeName`] when any path is not UTF-8 or holds a control character.
pub fn paste_text(paths: &[PathBuf], directory: Option<&Path>) -> Result<String, PasteError> {
    paths.iter().map(|path| paste(path, directory)).collect()
}

/// `path` as one bracketed paste, quoted when it holds whitespace.
fn paste(path: &Path, directory: Option<&Path>) -> Result<String, PasteError> {
    let shown = directory
        .and_then(|directory| path.strip_prefix(directory).ok())
        .filter(|relative| !relative.as_os_str().is_empty())
        .unwrap_or(path);
    // An ESC in a name could end the paste early and turn the rest into key presses.
    let shown = shown
        .to_str()
        .filter(|shown| !shown.contains(char::is_control))
        .ok_or(PasteError::UnsafeName)?;

    let quote = if shown.contains(char::is_whitespace) {
        "\""
    } else {
        ""
    };

    Ok(format!("\x1b[200~ @{quote}{shown}{quote} \x1b[201~"))
}

/// The argv that sends `text` to `pane`: `send -b <pane> -- <text>`.
#[must_use]
pub fn argv(pane: &AgentPane, text: &str) -> [OsString; 5] {
    ["send", "-b", &pane.0, "--", text].map(OsString::from)
}

/// Runs `rex` to paste `text` into `pane`, logging why when it fails.
fn send(pane: &AgentPane, text: &str) -> Result<(), PasteError> {
    let output = Command::new("rex")
        .args(argv(pane, text))
        .stdin(Stdio::null())
        .output();

    match output {
        Ok(output) if output.status.success() => Ok(()),
        Ok(output) => {
            tracing::warn!(
                status = %output.status,
                stderr = %String::from_utf8_lossy(&output.stderr).trim(),
                "rex send failed"
            );
            Err(PasteError::NotSent)
        }
        Err(error) => {
            tracing::warn!(%error, "rex send did not run");
            Err(PasteError::NotSent)
        }
    }
}

/// One background thread that sends pastes in order. Dropping it joins the thread.
#[derive(Debug)]
pub struct Paster {
    jobs: Option<Sender<String>>,
    worker: Option<JoinHandle<()>>,
}

impl Paster {
    /// Starts the thread; each paste that fails sends its error on the returned receiver.
    #[must_use]
    pub fn spawn(pane: Result<AgentPane, PasteError>) -> (Self, Receiver<PasteError>) {
        let (jobs, queue) = mpsc::channel::<String>();
        let (results, failures) = mpsc::channel();

        let worker = thread::spawn(move || {
            for text in queue {
                let sent = pane.as_ref().map_err(|&error| error);
                if let Err(error) = sent.and_then(|pane| send(pane, &text))
                    && results.send(error).is_err()
                {
                    return;
                }
            }
        });

        let paster = Self {
            jobs: Some(jobs),
            worker: Some(worker),
        };

        (paster, failures)
    }

    /// Queues `text` behind the pastes already queued.
    pub fn submit(&self, text: String) {
        if let Some(jobs) = &self.jobs {
            // Fails only after the worker panicked, when nothing would run it.
            let _ = jobs.send(text);
        }
    }
}

impl Drop for Paster {
    fn drop(&mut self) {
        self.jobs.take();
        if let Some(worker) = self.worker.take() {
            // A worker panic was already reported by the panic hook.
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::ffi::OsStrExt;

    use super::*;

    fn pane(pane: &str, own_block: Option<&str>) -> Result<AgentPane, PasteError> {
        AgentPane::new(Some(pane.to_owned()), own_block.map(OsStr::new))
    }

    fn text(path: &str, directory: Option<&str>) -> Result<String, PasteError> {
        paste_text(&[PathBuf::from(path)], directory.map(Path::new))
    }

    #[test]
    fn argv_names_the_agents_pane() {
        let pane = pane("block:O", Some("block:T")).unwrap();

        assert_eq!(
            argv(&pane, "-text"),
            ["send", "-b", "block:O", "--", "-text"]
        );
    }

    #[test]
    fn a_pane_needs_a_block_and_rex() {
        let own_block = Some(OsStr::new("block:T"));

        assert_eq!(AgentPane::new(None, own_block), Err(PasteError::NoPane));
        assert_eq!(AgentPane::new(None, None), Err(PasteError::NoPane));
        assert_eq!(pane("", Some("block:T")), Err(PasteError::NoPane));
        assert_eq!(pane("block:O", None), Err(PasteError::NotInRex));
        assert_eq!(pane("block:O", Some("")), Err(PasteError::NotInRex));
    }

    #[test]
    fn each_path_is_a_paste_of_its_own() {
        let paths = ["/w/a.rs", "/w/src/b.rs"].map(PathBuf::from);

        assert_eq!(
            paste_text(&paths[..1], Some(Path::new("/w"))).unwrap(),
            "\x1b[200~ @a.rs \x1b[201~"
        );
        assert_eq!(
            paste_text(&paths, Some(Path::new("/w"))).unwrap(),
            "\x1b[200~ @a.rs \x1b[201~\x1b[200~ @src/b.rs \x1b[201~"
        );
    }

    #[test]
    fn a_path_with_whitespace_is_quoted() {
        assert_eq!(
            text("/w/a b.txt", Some("/w")).unwrap(),
            "\x1b[200~ @\"a b.txt\" \x1b[201~"
        );
    }

    #[test]
    fn a_path_not_below_the_directory_stays_absolute() {
        for (path, directory) in [
            ("/other/a", Some("/w")),
            ("/w/a", None),
            // The row is the session's own directory.
            ("/w", Some("/w")),
        ] {
            assert_eq!(
                text(path, directory).unwrap(),
                format!("\x1b[200~ @{path} \x1b[201~")
            );
        }
    }

    #[test]
    fn one_unsafe_name_refuses_every_path() {
        for name in [
            b"/w/a\nb".as_slice(),
            b"/w/a\x1b[201~b",
            "/w/a\u{9b}b".as_bytes(),
            b"/w/a\xff",
        ] {
            let paths = [
                PathBuf::from("/w/safe"),
                PathBuf::from(OsStr::from_bytes(name)),
            ];

            assert_eq!(
                paste_text(&paths, Some(Path::new("/w"))),
                Err(PasteError::UnsafeName),
                "{name:?}"
            );
        }
    }

    #[test]
    fn without_a_pane_each_paste_reports_why() {
        let (paster, failures) = Paster::spawn(Err(PasteError::NoPane));

        paster.submit("a".to_owned());
        paster.submit("b".to_owned());
        drop(paster);

        let failures: Vec<_> = failures.iter().collect();
        assert_eq!(failures, [PasteError::NoPane, PasteError::NoPane]);
    }
}
