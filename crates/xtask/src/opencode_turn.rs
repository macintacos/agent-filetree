//! `xtask opencode-turn`: one scripted `opencode run` turn against the sandbox's private
//! server.
//!
//! Runs from `OPENCODE_SANDBOX_DIR`, so teardown finds and deletes the session. The turn's
//! NDJSON is the only stdout; every line carries a top-level `sessionID`.

use std::env;
use std::ffi::{OsStr, OsString};
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitCode};

use anyhow::Context;

// Cheap by default; needs OpenAI credentials in the OpenCode data dir.
const DEFAULT_MODEL: &str = "openai/gpt-6-luna-fast";

/// The `opencode run` command for `args` against the sandbox at `url`, run in `dir`.
///
/// # Errors
///
/// Fails when `url` or `dir` is missing or empty: the caller is not inside the sandbox.
pub fn command(
    url: Option<&OsStr>,
    dir: Option<&OsStr>,
    model: Option<&OsStr>,
    args: &[OsString],
) -> anyhow::Result<Command> {
    let (Some(url), Some(dir)) = (non_empty(url), non_empty(dir)) else {
        anyhow::bail!("run it inside: mise run opencode-sandbox -- …");
    };
    let model = model_or_default(model);

    let mut command = Command::new("opencode");
    command
        .arg("--server")
        .arg(url)
        .args(["run", "--model"])
        .arg(model)
        // The data dir is shared, so a session that escapes teardown stays out of the user's
        // session list.
        .arg("--archived")
        .args(["--format", "json"])
        .args(args)
        .current_dir(dir);
    Ok(command)
}

/// `model`, or the cheap default when it is missing or empty.
pub(crate) fn model_or_default(model: Option<&OsStr>) -> &OsStr {
    non_empty(model).unwrap_or(OsStr::new(DEFAULT_MODEL))
}

fn non_empty(value: Option<&OsStr>) -> Option<&OsStr> {
    value.filter(|v| !v.is_empty())
}

/// Replaces this process with [`command`], built from the sandbox's environment.
///
/// # Errors
///
/// Fails when not run inside the sandbox, or opencode cannot start.
pub fn run(args: &[OsString]) -> anyhow::Result<ExitCode> {
    let url = env::var_os("OPENCODE_SANDBOX_URL");
    let dir = env::var_os("OPENCODE_SANDBOX_DIR");
    let model = env::var_os("OPENCODE_TURN_MODEL");

    Err(command(url.as_deref(), dir.as_deref(), model.as_deref(), args)?.exec())
        .context("running opencode")
}

#[cfg(test)]
mod tests {
    use std::ffi::{OsStr, OsString};
    use std::path::Path;

    use super::command;

    fn args_of(model: Option<&str>, extra: &[&str]) -> Vec<OsString> {
        let extra: Vec<OsString> = extra.iter().map(OsString::from).collect();
        let command = command(
            Some(OsStr::new("http://u")),
            Some(OsStr::new("/d")),
            model.map(OsStr::new),
            &extra,
        )
        .unwrap();
        command.get_args().map(OsStr::to_os_string).collect()
    }

    fn expected(model: &str, extra: &[&str]) -> Vec<OsString> {
        [
            "--server",
            "http://u",
            "run",
            "--model",
            model,
            "--archived",
            "--format",
            "json",
        ]
        .iter()
        .chain(extra)
        .map(OsString::from)
        .collect()
    }

    #[test]
    fn refuses_outside_the_sandbox() {
        let some_dir = Some(OsStr::new("/d"));
        let some_url = Some(OsStr::new("http://u"));
        let empty = Some(OsStr::new(""));
        for (url, dir) in [
            (None, some_dir),
            (empty, some_dir),
            (some_url, None),
            (some_url, empty),
        ] {
            let err = command(url, dir, None, &[]).unwrap_err();
            assert_eq!(
                err.to_string(),
                "run it inside: mise run opencode-sandbox -- …"
            );
        }
    }

    #[test]
    fn runs_opencode_in_the_sandbox_dir() {
        let command = command(
            Some(OsStr::new("http://u")),
            Some(OsStr::new("/d")),
            None,
            &[],
        )
        .unwrap();

        assert_eq!(command.get_program(), "opencode");
        assert_eq!(command.get_current_dir(), Some(Path::new("/d")));
    }

    #[test]
    fn uses_the_cheap_model_unless_one_is_set() {
        assert_eq!(args_of(None, &[]), expected("openai/gpt-6-luna-fast", &[]));
        assert_eq!(
            args_of(Some(""), &[]),
            expected("openai/gpt-6-luna-fast", &[])
        );
        assert_eq!(args_of(Some("x/y"), &[]), expected("x/y", &[]));
    }

    #[test]
    fn passes_arguments_after_the_format() {
        assert_eq!(
            args_of(None, &["--title", "t", "hi"]),
            expected("openai/gpt-6-luna-fast", &["--title", "t", "hi"])
        );
    }
}
