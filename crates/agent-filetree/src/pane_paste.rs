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
    /// A path is not UTF-8, or holds a control character or a double quote.
    UnsafeName,
    /// `rex send` failed or did not start.
    NotSent,
}

/// The Rex block the agent runs in. A type, because `rex send` without `-b` falls back to
/// another block.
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

/// One bracketed paste per path, each ` @<path> `: relative to `directory` when below it,
/// else absolute. Paths never share a paste, because `OpenCode` collapses one over
/// 150 characters into a `[Pasted ~1 lines]` chip.
///
/// # Errors
///
/// [`PasteError::UnsafeName`] when any path is not UTF-8, or holds a control character or a
/// double quote.
pub fn paste_text(paths: &[PathBuf], directory: Option<&Path>) -> Result<String, PasteError> {
    paths.iter().map(|path| paste(path, directory)).collect()
}

/// `path` as one bracketed paste, quoted when it holds whitespace.
fn paste(path: &Path, directory: Option<&Path>) -> Result<String, PasteError> {
    let shown = directory
        .and_then(|directory| path.strip_prefix(directory).ok())
        .filter(|relative| !relative.as_os_str().is_empty())
        .unwrap_or(path);
    // An ESC in a name could end the paste early and turn the rest into key presses. A `"`
    // could open or close a quoted mention, which would name another path.
    let shown = shown
        .to_str()
        .filter(|shown| !shown.contains(|c: char| c.is_control() || c == '"'))
        .ok_or(PasteError::UnsafeName)?;

    // Claude Code reads a path holding whitespace as one path only in quotes.
    let quote = if shown.contains(char::is_whitespace) {
        "\""
    } else {
        ""
    };

    // The leading space starts a mention after typed text; the trailing one keeps the
    // completion popup closed.
    Ok(format!("\x1b[200~ @{quote}{shown}{quote} \x1b[201~"))
}

/// The argv that sends `text` to `pane`: `send -b <pane> -- <text>`.
fn argv<'a>(pane: &'a AgentPane, text: &'a str) -> [&'a str; 5] {
    ["send", "-b", &pane.0, "--", text]
}

/// Runs `rex` to paste `text` into `pane`, logging why when it fails.
fn send(rex: &OsStr, pane: &AgentPane, text: &str) -> Result<(), PasteError> {
    let output = Command::new(rex)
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
    /// Starts the thread, which runs `rex`, a name looked up on `PATH` or a path; each paste
    /// that fails sends its error on the returned receiver.
    #[must_use]
    pub fn spawn(
        rex: OsString,
        pane: Result<AgentPane, PasteError>,
    ) -> (Self, Receiver<PasteError>) {
        let (jobs, queue) = mpsc::channel::<String>();
        let (results, failures) = mpsc::channel();

        let worker = thread::spawn(move || {
            for text in queue {
                let sent = pane.as_ref().map_err(|&error| error);
                if let Err(error) = sent.and_then(|pane| send(&rex, pane, &text))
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
    use std::fs;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn script(dir: &Path, body: &str) -> OsString {
        let path = dir.join("rex");
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path.into()
    }

    /// What a worker running `rex` reports for `texts`, once it has run them all.
    fn failures_of(
        rex: OsString,
        pane: Result<AgentPane, PasteError>,
        texts: &[&str],
    ) -> Vec<PasteError> {
        let (paster, failures) = Paster::spawn(rex, pane);
        for &text in texts {
            paster.submit(text.to_owned());
        }
        drop(paster);

        failures.iter().collect()
    }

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
            b"/w/say \"hi\" now.txt",
            b"/w/\"a\".txt",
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
        let failures = failures_of("rex".into(), Err(PasteError::NoPane), &["a", "b"]);

        assert_eq!(failures, [PasteError::NoPane, PasteError::NoPane]);
    }

    #[test]
    fn pastes_reach_rex_in_order() {
        let temp = tempfile::tempdir().unwrap();
        let calls = temp.path().join("calls");
        let rex = script(
            temp.path(),
            &format!("printf '%s\\n' \"$@\" >> '{}'", calls.display()),
        );

        let failures = failures_of(rex, pane("block:O", Some("block:T")), &["a", "b"]);

        assert_eq!(failures, []);
        assert_eq!(
            fs::read_to_string(calls).unwrap(),
            "send\n-b\nblock:O\n--\na\nsend\n-b\nblock:O\n--\nb\n"
        );
    }

    #[test]
    fn a_rex_that_fails_reports_not_sent() {
        let temp = tempfile::tempdir().unwrap();
        let rex = script(temp.path(), "exit 1");

        let failures = failures_of(rex, pane("block:O", Some("block:T")), &["a"]);

        assert_eq!(failures, [PasteError::NotSent]);
    }

    #[test]
    fn a_missing_rex_reports_not_sent() {
        let temp = tempfile::tempdir().unwrap();
        let rex = temp.path().join("missing").into();

        let failures = failures_of(rex, pane("block:O", Some("block:T")), &["a"]);

        assert_eq!(failures, [PasteError::NotSent]);
    }
}
