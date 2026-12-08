//! What the `OpenCode` tasks share: the version check that keeps them off a shared service
//! running another version, the reporter's CLI config, and a `PATH` lookup.

use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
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
/// exists. `cli_output` is `opencode --version`'s stdout, `None` when it failed; `shared` is
/// the read of `shared_file`.
///
/// # Errors
///
/// Fails when either version cannot be read, or they differ.
pub fn check_version(
    cli_output: Option<&str>,
    shared_file: &Path,
    shared: io::Result<String>,
) -> anyhow::Result<String> {
    let cli = cli_output
        .map(|out| {
            let out = out.trim();
            out.strip_prefix("opencode v").unwrap_or(out)
        })
        .filter(|version| !version.is_empty() && !version.contains(char::is_whitespace))
        .context("could not read the opencode CLI's version")?;

    let shared = match shared {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(cli.to_owned()),
        shared => shared_version(shared).with_context(|| {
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
    let cli_output = output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned());

    let shared_file = shared_service_file(
        env::var_os("XDG_STATE_HOME").as_deref(),
        env::var_os("HOME").as_deref(),
    )?;
    let shared = fs::read_to_string(&shared_file);

    check_version(cli_output.as_deref(), &shared_file, shared)
}

/// The `OPENCODE_CLI_CONFIG_CONTENT` that loads `repo`'s reporter plugin.
#[must_use]
pub fn cli_config_content(repo: &Path) -> String {
    let reporter = repo.join("plugins/opencode/reporter");
    serde_json::json!({ "plugins": [reporter] }).to_string()
}

/// Whether some entry of `path` holds an executable regular file `name`.
#[must_use]
pub fn on_path(name: &str, path: Option<&OsStr>) -> bool {
    path.into_iter().flat_map(env::split_paths).any(|dir| {
        fs::metadata(dir.join(name))
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    })
}

fn shared_version(shared: io::Result<String>) -> anyhow::Result<String> {
    let json: serde_json::Value = serde_json::from_str(&shared?)?;
    json["version"]
        .as_str()
        .map(str::to_owned)
        .context("no string version")
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::fs;
    use std::io;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    use super::{check_version, cli_config_content, on_path, shared_service_file};

    const SHARED: &str = "/state/opencode/service.json";

    fn check(cli: Option<&str>, shared: io::Result<&str>) -> anyhow::Result<String> {
        check_version(cli, Path::new(SHARED), shared.map(str::to_owned))
    }

    #[test]
    fn a_version_mismatch_refuses() {
        let err = check(Some("opencode v1.2.3\n"), Ok(r#"{"version":"0.0.0"}"#)).unwrap_err();

        assert_eq!(
            err.to_string(),
            "opencode CLI v1.2.3 differs from the shared service's v0.0.0; refusing to run"
        );
    }

    #[test]
    fn an_unreadable_version_refuses() {
        for cli in [None, Some(""), Some("garbage text")] {
            let err = check(cli, Ok(r#"{"version":"1.2.3"}"#)).unwrap_err();
            assert_eq!(err.to_string(), "could not read the opencode CLI's version");
        }

        let denied = Err(io::Error::from(io::ErrorKind::PermissionDenied));
        for shared in [denied, Ok("not json"), Ok("{}")] {
            let err = check(Some("opencode v1.2.3"), shared).unwrap_err();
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
                check(Some(cli), Ok(r#"{"version":"1.2.3"}"#)).unwrap(),
                "1.2.3"
            );
        }
    }

    #[test]
    fn a_missing_shared_file_passes() {
        let missing = Err(io::Error::from(io::ErrorKind::NotFound));

        assert_eq!(check(Some("opencode v1.2.3"), missing).unwrap(), "1.2.3");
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

    #[test]
    fn on_path_finds_only_executable_files() {
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("bin");
        fs::create_dir(&bin).unwrap();
        for (name, mode) in [("exe", 0o755), ("plain", 0o644)] {
            fs::write(bin.join(name), "").unwrap();
            fs::set_permissions(bin.join(name), fs::Permissions::from_mode(mode)).unwrap();
        }
        let path = std::env::join_paths(["/nonexistent".as_ref(), bin.as_path()]).unwrap();

        assert!(on_path("exe", Some(&path)));
        assert!(!on_path("plain", Some(&path)));
        assert!(!on_path("missing", Some(&path)));
        assert!(!on_path("exe", None));
    }
}
