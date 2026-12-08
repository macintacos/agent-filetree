//! The `opencode` harness: `try`'s `sandbox`, `turn` and `tui`, the `test opencode` target in
//! `live_test`, and what they share — the server API `client`, the version check and the
//! reporter's CLI config.

mod client;
pub mod live_test;
pub mod sandbox;
pub mod tui;
pub mod turn;

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::{env, fs, io, process};

use anyhow::Context;

/// The shared service file: `$XDG_STATE_HOME/opencode/service.json` when `XDG_STATE_HOME` is
/// set and non-empty, else under `$HOME/.local/state`.
///
/// # Errors
///
/// Fails when the fallback is needed and `HOME` is not set.
pub fn shared_service_file(
    xdg_state_home: Option<&OsStr>,
    home: Option<&OsStr>,
) -> anyhow::Result<PathBuf> {
    if let Some(dir) = xdg_state_home.filter(|dir| !dir.is_empty()) {
        return Ok(Path::new(dir).join("opencode/service.json"));
    }
    let Some(home) = home else {
        anyhow::bail!("HOME is not set");
    };

    Ok(Path::new(home).join(".local/state/opencode/service.json"))
}

/// The CLI's version when it matches the shared service's, or when no shared service file
/// exists. `cli_output` is `opencode --version`'s stdout, or its stderr when it failed;
/// `shared` is the read of `shared_file`.
///
/// # Errors
///
/// Fails when either version cannot be read, or they differ.
fn check_version(
    cli_output: Result<&str, &str>,
    shared_file: &Path,
    shared: io::Result<String>,
) -> anyhow::Result<String> {
    let cli = cli_output
        .map_err(|stderr| match stderr.trim() {
            "" => anyhow::anyhow!("opencode --version failed with no output"),
            stderr => anyhow::anyhow!("{stderr}"),
        })
        .map(|out| {
            let out = out.trim();
            out.strip_prefix("opencode v").unwrap_or(out)
        })
        .and_then(|version| {
            (!version.is_empty() && !version.contains(char::is_whitespace))
                .then_some(version)
                .context("unexpected output")
        })
        .context("could not read the opencode CLI's version")?;

    let shared = match shared {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(cli.to_owned()),
        shared => shared
            .map_err(anyhow::Error::from)
            .and_then(|text| shared_version(&text))
            .with_context(|| {
                format!(
                    "could not read the shared service's version from {}",
                    shared_file.display()
                )
            })?,
    };
    if shared != cli {
        anyhow::bail!(
            "opencode CLI v{cli} differs from the shared service's v{shared}; refusing to run"
        );
    }

    Ok(cli.to_owned())
}

/// [`check_version`] against the `opencode` on `PATH` and the shared service file the
/// process environment names.
///
/// # Errors
///
/// Fails when `opencode` is not on `PATH`, or as [`check_version`] does.
pub fn matching_cli_version() -> anyhow::Result<String> {
    let output = match process::Command::new("opencode").arg("--version").output() {
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            anyhow::bail!("opencode is not on PATH")
        }
        output => output.context("running opencode --version")?,
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let cli_output = if output.status.success() {
        Ok(&*stdout)
    } else {
        Err(&*stderr)
    };

    let shared_file = shared_service_file(
        env::var_os("XDG_STATE_HOME").as_deref(),
        env::var_os("HOME").as_deref(),
    )?;
    let shared = fs::read_to_string(&shared_file);

    check_version(cli_output, &shared_file, shared)
}

/// The `OPENCODE_CLI_CONFIG_CONTENT` that loads `repo`'s reporter plugin.
#[must_use]
pub fn cli_config_content(repo: &Path) -> String {
    let reporter = repo.join("plugins/opencode/reporter");
    serde_json::json!({ "plugins": [reporter] }).to_string()
}

fn shared_version(text: &str) -> anyhow::Result<String> {
    let json: serde_json::Value = serde_json::from_str(text)?;
    json["version"]
        .as_str()
        .map(str::to_owned)
        .context("no string version")
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::io;
    use std::path::Path;

    use super::{check_version, cli_config_content, shared_service_file};

    const SHARED: &str = "/state/opencode/service.json";

    fn check(cli: Result<&str, &str>, shared: io::Result<&str>) -> anyhow::Result<String> {
        check_version(cli, Path::new(SHARED), shared.map(str::to_owned))
    }

    #[test]
    fn a_version_mismatch_refuses() {
        let err = check(Ok("opencode v1.2.3\n"), Ok(r#"{"version":"0.0.0"}"#)).unwrap_err();

        assert_eq!(
            err.to_string(),
            "opencode CLI v1.2.3 differs from the shared service's v0.0.0; refusing to run"
        );
    }

    #[test]
    fn an_unreadable_version_refuses() {
        for (cli, cause) in [
            (Err(" \n"), "opencode --version failed with no output"),
            (Ok(""), "unexpected output"),
            (Ok("garbage text"), "unexpected output"),
        ] {
            let err = check(cli, Ok(r#"{"version":"1.2.3"}"#)).unwrap_err();
            assert_eq!(
                format!("{err:#}"),
                format!("could not read the opencode CLI's version: {cause}")
            );
        }

        let denied = Err(io::Error::from(io::ErrorKind::PermissionDenied));
        for shared in [denied, Ok("not json"), Ok("{}")] {
            let err = check(Ok("opencode v1.2.3"), shared).unwrap_err();
            assert_eq!(
                err.to_string(),
                format!("could not read the shared service's version from {SHARED}")
            );
        }
    }

    #[test]
    fn a_matching_version_passes() {
        for cli in ["opencode v1.2.3\n", "1.2.3"] {
            assert_eq!(
                check(Ok(cli), Ok(r#"{"version":"1.2.3"}"#)).unwrap(),
                "1.2.3"
            );
        }
    }

    #[test]
    fn a_missing_shared_file_passes() {
        let missing = Err(io::Error::from(io::ErrorKind::NotFound));

        assert_eq!(check(Ok("opencode v1.2.3"), missing).unwrap(), "1.2.3");
    }

    #[test]
    fn a_failing_cli_reports_its_stderr() {
        let err = check(Err("boom\n"), Ok(r#"{"version":"1.2.3"}"#)).unwrap_err();

        assert_eq!(
            format!("{err:#}"),
            "could not read the opencode CLI's version: boom"
        );
    }

    #[test]
    fn the_shared_file_follows_xdg_state_home() {
        let home = Some(OsStr::new("/home"));

        assert_eq!(
            shared_service_file(Some(OsStr::new("/xdg")), home).unwrap(),
            Path::new("/xdg/opencode/service.json")
        );
        for unset in [Some(OsStr::new("")), None] {
            assert_eq!(
                shared_service_file(unset, home).unwrap(),
                Path::new("/home/.local/state/opencode/service.json")
            );
        }
        assert_eq!(
            shared_service_file(None, None).unwrap_err().to_string(),
            "HOME is not set"
        );
    }

    #[test]
    fn the_cli_config_loads_the_reporter() {
        let config: serde_json::Value =
            serde_json::from_str(&cli_config_content(Path::new("/repo"))).unwrap();

        assert_eq!(
            config,
            serde_json::json!({"plugins": ["/repo/plugins/opencode/reporter"]})
        );
    }
}
