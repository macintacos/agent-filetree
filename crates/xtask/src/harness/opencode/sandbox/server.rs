//! The server set-up: the sandbox layout, the serve command, the guards config, the
//! command env and the service-file JSON.

use std::ffi::OsString;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::Context;

use super::write_private;
use crate::harness::opencode;
use crate::harness::opencode::client::{Password, hex};

/// `bytes` as a lowercase version-4 UUID.
pub(super) fn uuid_v4(mut bytes: [u8; 16]) -> String {
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex = hex(&bytes);

    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

/// Where the sandbox keeps its config, state, project and log, under one temp root.
#[derive(Debug)]
pub struct Layout {
    pub root: PathBuf,
    pub config_home: PathBuf,
    pub state_home: PathBuf,
    /// Canonical, as the server reports it.
    pub project_dir: PathBuf,
    pub(super) log: PathBuf,
    pub config_file: PathBuf,
    pub(super) service_file: PathBuf,
}

impl Layout {
    /// Makes a 0700 `opencode-sandbox.*` temp root in `base` with 0700 config, state and
    /// project dirs, and writes `repo`'s guards config 0600. Dropping the `TempDir` removes it.
    ///
    /// # Errors
    ///
    /// Fails when a dir or the config file cannot be made.
    pub fn create(base: &Path, repo: &Path) -> anyhow::Result<(tempfile::TempDir, Self)> {
        let temp = tempfile::Builder::new()
            .prefix("opencode-sandbox.")
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir_in(base)
            .context("creating the sandbox's temp root")?;
        let root = temp.path().to_owned();
        let config_home = root.join("config");
        let state_home = root.join("state");

        let mut dirs = std::fs::DirBuilder::new();
        dirs.recursive(true).mode(0o700);
        for dir in [
            config_home.join("opencode"),
            state_home.join("opencode"),
            root.join("project"),
        ] {
            dirs.create(&dir)
                .with_context(|| format!("creating {}", dir.display()))?;
        }

        let config_file = config_home.join("opencode/opencode.jsonc");
        write_private(&config_file, &guards_config(repo))?;

        let project_dir = root
            .join("project")
            .canonicalize()
            .context("resolving the project dir")?;

        let layout = Self {
            log: root.join("server.log"),
            service_file: state_home.join("opencode/service.json"),
            config_file,
            project_dir,
            config_home,
            state_home,
            root,
        };

        Ok((temp, layout))
    }
}

/// The server's config: `repo`'s guards plugin, with skills denied so the model calls
/// tools; the `opencode` test target relies on it.
#[must_use]
pub fn guards_config(repo: &Path) -> String {
    let guards = repo.join("plugins/opencode/guards");
    serde_json::json!({ "plugins": [guards], "permission": { "skill": "deny" } }).to_string()
}

/// `opencode serve --port 0` in the project dir, in its own process group, with the
/// password in its env and the user's config kept out. The caller adds stdout and stderr.
/// `XDG_DATA_HOME` stays inherited: it holds the user's provider credentials.
pub(super) fn serve_command(layout: &Layout, password: &Password) -> Command {
    let mut command = Command::new("opencode");
    command
        .args(["serve", "--port", "0"])
        .current_dir(&layout.project_dir)
        .env_remove("OPENCODE_PASSWORD")
        .env_remove("OPENCODE_CONFIG")
        .env_remove("OPENCODE_CONFIG_CONTENT")
        .env_remove("OPENCODE_CONFIG_DIR")
        .env("OPENCODE_SERVER_PASSWORD", password.expose())
        .env("XDG_CONFIG_HOME", &layout.config_home)
        .env("XDG_STATE_HOME", &layout.state_home)
        .process_group(0) // so Ctrl-C cannot stop it before teardown deletes its sessions
        .stdin(Stdio::null()); // a background group must never read the terminal

    command
}

/// The URL in the log's first `server listening on http:…` line.
pub(super) fn listening_url(log: &str) -> Option<&str> {
    log.match_indices("server listening on ")
        .find_map(|(at, marker)| {
            let rest = &log[at + marker.len()..];
            let url = &rest[..rest.find(char::is_whitespace).unwrap_or(rest.len())];
            (url.starts_with("http:") && url.len() > "http:".len()).then_some(url)
        })
}

// keep in sync with id in plugins/opencode/guards/index.ts
const GUARDS_ID: &str = "agent-filetree-guards";

/// Whether `/api/plugin`'s answer lists the guards plugin as active.
pub(super) fn guards_active(plugins_json: &str) -> bool {
    let Ok(json) = serde_json::from_str::<serde_json::Value>(plugins_json) else {
        return false;
    };

    json["data"].as_array().is_some_and(|plugins| {
        plugins
            .iter()
            .any(|plugin| plugin["id"] == GUARDS_ID && plugin["state"]["status"] == "active")
    })
}

/// The sandbox's service file, in the shape of the shared service's.
pub(super) fn service_file_json(
    id: &str,
    version: &str,
    url: &str,
    pid: u32,
    password: &Password,
) -> String {
    serde_json::json!({
        "id": id,
        "version": version,
        "url": url,
        "pid": pid,
        "password": password.expose(),
    })
    .to_string()
}

/// The variables the wrapped command runs with.
pub(super) fn command_env(
    layout: &Layout,
    url: &str,
    password: &Password,
    repo: &Path,
) -> Vec<(&'static str, OsString)> {
    vec![
        ("OPENCODE_SANDBOX_URL", url.into()),
        ("OPENCODE_SANDBOX_DIR", layout.project_dir.clone().into()),
        (
            "OPENCODE_SANDBOX_SERVICE_FILE",
            layout.service_file.clone().into(),
        ),
        (
            "OPENCODE_SANDBOX_STATE_HOME",
            layout.state_home.clone().into(),
        ),
        ("OPENCODE_PASSWORD", password.expose().into()),
        (
            "OPENCODE_CLI_CONFIG_CONTENT",
            opencode::cli_config_content(repo).into(),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use super::*;

    const DIR: &str = "/private/var/x y";

    fn password() -> Password {
        Password::from_bytes(&[0xab; 32])
    }

    fn layout() -> Layout {
        let root = PathBuf::from("/tmp/root");
        Layout {
            config_home: root.join("config"),
            state_home: root.join("state"),
            project_dir: PathBuf::from(DIR),
            log: root.join("server.log"),
            config_file: root.join("config/opencode/opencode.jsonc"),
            service_file: root.join("state/opencode/service.json"),
            root,
        }
    }

    #[test]
    fn the_server_runs_in_the_sandbox_dirs() {
        let command = serve_command(&layout(), &password());
        let envs: Vec<_> = command.get_envs().collect();

        assert_eq!(command.get_program(), "opencode");
        assert_eq!(command.get_current_dir(), Some(Path::new(DIR)));
        assert!(envs.contains(&(
            OsStr::new("XDG_CONFIG_HOME"),
            Some(OsStr::new("/tmp/root/config"))
        )));
        assert!(envs.contains(&(
            OsStr::new("XDG_STATE_HOME"),
            Some(OsStr::new("/tmp/root/state"))
        )));
    }

    #[test]
    fn the_password_stays_out_of_argv() {
        let password = password();
        let command = serve_command(&layout(), &password);

        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            ["serve", "--port", "0"]
        );
        let envs: Vec<_> = command.get_envs().collect();
        assert!(envs.contains(&(
            OsStr::new("OPENCODE_SERVER_PASSWORD"),
            Some(OsStr::new(password.expose()))
        )));
        for removed in [
            "OPENCODE_PASSWORD",
            "OPENCODE_CONFIG",
            "OPENCODE_CONFIG_CONTENT",
            "OPENCODE_CONFIG_DIR",
        ] {
            assert!(envs.contains(&(OsStr::new(removed), None)), "{removed}");
        }
    }

    #[test]
    fn listening_url_takes_the_first_url() {
        let log = "INFO starting\nopencode server listening on http://127.0.0.1:4096 (pid 1)\n\
                   server listening on http://other\n";

        assert_eq!(listening_url(log), Some("http://127.0.0.1:4096"));
        assert_eq!(
            listening_url("server listening on http://127.0.0.1:1"),
            Some("http://127.0.0.1:1")
        );
        assert_eq!(listening_url("server starting\n"), None);
        assert_eq!(listening_url("server listening on soon\n"), None);
    }

    #[test]
    fn guards_active_needs_the_guards_plugin_active() {
        let plugins = |id: &str, status: &str| {
            serde_json::json!({"data": [
                {"id": "other", "state": {"status": "active"}},
                {"id": id, "state": {"status": status}},
            ]})
            .to_string()
        };

        assert!(guards_active(&plugins("agent-filetree-guards", "active")));
        assert!(!guards_active(&plugins("agent-filetree-guards", "loading")));
        assert!(!guards_active(&plugins("elsewhere", "active")));
        assert!(!guards_active("not json"));
        assert!(!guards_active("{}"));
    }

    #[test]
    fn the_service_file_names_the_server() {
        let json: serde_json::Value = serde_json::from_str(&service_file_json(
            "id",
            "1.2.3",
            "http://u",
            42,
            &password(),
        ))
        .unwrap();

        assert_eq!(
            json,
            serde_json::json!({
                "id": "id", "version": "1.2.3", "url": "http://u", "pid": 42,
                "password": password().expose(),
            })
        );
    }

    #[test]
    fn the_command_env_points_at_the_sandbox() {
        let env = command_env(&layout(), "http://u", &password(), Path::new("/repo"));

        assert_eq!(
            env,
            [
                ("OPENCODE_SANDBOX_URL", "http://u".into()),
                ("OPENCODE_SANDBOX_DIR", DIR.into()),
                (
                    "OPENCODE_SANDBOX_SERVICE_FILE",
                    "/tmp/root/state/opencode/service.json".into()
                ),
                ("OPENCODE_SANDBOX_STATE_HOME", "/tmp/root/state".into()),
                ("OPENCODE_PASSWORD", password().expose().into()),
                (
                    "OPENCODE_CLI_CONFIG_CONTENT",
                    r#"{"plugins":["/repo/plugins/opencode/reporter"]}"#.into()
                ),
            ]
        );
    }

    #[test]
    fn uuid_v4_is_a_lowercase_version_4_uuid() {
        let uuid = uuid_v4([0xff; 16]);

        assert_eq!(uuid, "ffffffff-ffff-4fff-bfff-ffffffffffff");
        assert_eq!(uuid_v4([0; 16]), "00000000-0000-4000-8000-000000000000");
    }
}
