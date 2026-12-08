//! The sandbox's pure core: its layout, the private server's command, readiness checks,
//! the session sweep and what teardown reports.

use std::ffi::OsString;
use std::fmt::{self, Write as _};
use std::io::{self, Read as _, Write as _};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Context;
use nix::errno::Errno;
use nix::sys::signal::{Signal, killpg};
use nix::sys::stat::{Mode, umask};
use nix::unistd::Pid;
use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};

/// The server password. Reach the string only through [`Password::expose`].
pub struct Password(String);

impl Password {
    /// The password as lowercase hex.
    #[must_use]
    pub fn from_bytes(bytes: &[u8; 32]) -> Self {
        Self(hex(bytes))
    }

    /// The password itself, for an env value, curl's stdin config or the service file.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Password {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Password(<redacted>)")
    }
}

/// `bytes` as a lowercase version-4 UUID.
#[must_use]
pub fn uuid_v4(mut bytes: [u8; 16]) -> String {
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
    pub log: PathBuf,
    pub config_file: PathBuf,
    pub service_file: PathBuf,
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
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&config_file)
            .with_context(|| format!("creating {}", config_file.display()))?;
        io::Write::write_all(&mut file, guards_config(repo).as_bytes())
            .with_context(|| format!("writing {}", config_file.display()))?;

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

/// The server's config: `repo`'s guards plugin, with skills denied so the model calls tools.
#[must_use]
pub fn guards_config(repo: &Path) -> String {
    let guards = repo.join("plugins/opencode/guards");
    serde_json::json!({ "plugins": [guards], "permission": { "skill": "deny" } }).to_string()
}

/// `opencode serve --port 0` in the project dir, in its own process group, with the
/// password in its env and the user's config kept out. The caller adds stdout and stderr.
#[must_use]
pub fn serve_command(layout: &Layout, password: &Password) -> Command {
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
        .process_group(0)
        .stdin(Stdio::null());

    command
}

/// The URL in the log's first `server listening on http:…` line.
#[must_use]
pub fn listening_url(log: &str) -> Option<&str> {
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
#[must_use]
pub fn guards_active(plugins_json: &str) -> bool {
    let Ok(json) = serde_json::from_str::<serde_json::Value>(plugins_json) else {
        return false;
    };

    json["data"].as_array().is_some_and(|plugins| {
        plugins
            .iter()
            .any(|plugin| plugin["id"] == GUARDS_ID && plugin["state"]["status"] == "active")
    })
}

/// `bytes` percent-encoded, keeping only `A-Z a-z 0-9 - _ . ~`.
#[must_use]
pub fn percent_encode(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&byte| {
            if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

/// `GET` target listing the sessions under `project_dir`.
#[must_use]
pub fn session_list_target(project_dir: &Path) -> String {
    format!("/api/session?directory={}", directory_query(project_dir))
}

/// `GET` target listing the plugins loaded for `project_dir`.
#[must_use]
pub fn plugin_list_target(project_dir: &Path) -> String {
    format!("/api/plugin?directory={}", directory_query(project_dir))
}

/// The ids in a session list, all of which must lie in `project_dir`.
///
/// # Errors
///
/// Fails when the list is malformed or any session lies outside `project_dir`: the data
/// dir is shared, and teardown deletes every id listed.
pub fn session_ids(list_json: &str, project_dir: &Path) -> anyhow::Result<Vec<String>> {
    let json: serde_json::Value =
        serde_json::from_str(list_json).context("parsing the session list")?;
    let sessions = json["data"]
        .as_array()
        .context("the session list has no data array")?;

    let dir = project_dir.to_str();
    if dir.is_none()
        || sessions
            .iter()
            .any(|session| session["location"]["directory"].as_str() != dir)
    {
        anyhow::bail!("session outside {}", project_dir.display());
    }

    sessions
        .iter()
        .map(|session| {
            session["id"]
                .as_str()
                .map(str::to_owned)
                .context("a session has no string id")
        })
        .collect()
}

/// The sandbox server's HTTP API, as teardown uses it.
pub trait Api {
    /// The body of a `GET` of `target`.
    ///
    /// # Errors
    ///
    /// Fails when the request fails or answers an error status.
    fn get(&self, target: &str) -> anyhow::Result<String>;

    /// `DELETE`s `target`.
    ///
    /// # Errors
    ///
    /// Fails when the request fails or answers an error status.
    fn delete(&self, target: &str) -> anyhow::Result<()>;
}

/// What a session sweep did: how many sessions it deleted, and why it stopped short.
#[derive(Debug)]
pub struct Sweep {
    pub deleted: usize,
    pub failure: Option<anyhow::Error>,
}

const SWEEP_ROUNDS: usize = 5;

/// Deletes every session under `project_dir`, re-listing since the list is paged, for up
/// to five rounds.
pub fn delete_sessions(api: &impl Api, project_dir: &Path) -> Sweep {
    let target = session_list_target(project_dir);
    let mut deleted = 0;

    for _ in 0..SWEEP_ROUNDS {
        let ids = match api
            .get(&target)
            .and_then(|list| session_ids(&list, project_dir))
        {
            Ok(ids) => ids,
            Err(err) => {
                return Sweep {
                    deleted,
                    failure: Some(err),
                };
            }
        };
        if ids.is_empty() {
            return Sweep {
                deleted,
                failure: None,
            };
        }
        deleted += ids
            .iter()
            .filter(|id| api.delete(&format!("/api/session/{id}")).is_ok())
            .count();
    }

    Sweep {
        deleted,
        failure: Some(anyhow::anyhow!(
            "sessions remain after {SWEEP_ROUNDS} rounds"
        )),
    }
}

/// curl's arguments for one call; the credentials go on stdin as [`curl_config`].
#[must_use]
pub fn curl_args<'a>(method: &'a str, url: &'a str) -> [&'a str; 9] {
    [
        "-sS",
        "-f",
        "--max-time",
        "10",
        "-K",
        "-",
        "-X",
        method,
        url,
    ]
}

/// The config curl reads from stdin, holding the credentials.
#[must_use]
pub fn curl_config(password: &Password) -> String {
    format!("user = \"opencode:{}\"\n", password.expose())
}

/// The sandbox's service file, in the shape of the shared service's.
#[must_use]
pub fn service_file_json(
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
#[must_use]
pub fn command_env(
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
            crate::opencode::cli_config_content(repo).into(),
        ),
    ]
}

/// `text` with the password replaced by `<redacted>`.
#[must_use]
pub fn redact(text: &str, password: &Password) -> String {
    text.replace(password.expose(), "<redacted>")
}

/// Teardown's report lines, without the `opencode-sandbox: ` prefix, and whether it left
/// nothing behind. `pid` is the server's when one was started; `sweep` is `None` when no
/// sweep ran.
#[must_use]
pub fn teardown_report(
    project_dir: &Path,
    pid: Option<u32>,
    sweep: Option<&Sweep>,
    stopped: bool,
    removed: &io::Result<()>,
    root: &Path,
) -> (Vec<String>, bool) {
    let mut lines = Vec::new();
    let swept = sweep.is_some_and(|sweep| sweep.failure.is_none());

    if let Some(failure) = sweep.and_then(|sweep| sweep.failure.as_ref()) {
        lines.push(format!("could not delete sessions: {failure:#}"));
    }
    if let Some(pid) = pid {
        let deleted = sweep.map_or_else(|| "?".to_owned(), |sweep| sweep.deleted.to_string());
        lines.push(if stopped {
            format!("deleted {deleted} session(s), stopped server {pid}")
        } else {
            format!("deleted {deleted} session(s); server {pid} did not stop within 10 s")
        });
        if !swept {
            lines.push(format!(
                "sessions under {} may remain",
                project_dir.display()
            ));
        }
    }
    if let Err(err) = removed {
        lines.push(format!("could not remove {}: {err}", root.display()));
    }

    let clean = removed.is_ok() && (pid.is_none() || (swept && stopped));
    (lines, clean)
}

/// The run's exit status: 1 when teardown left something behind, else `run`.
#[must_use]
pub fn exit_status(run: u8, teardown_ok: bool) -> u8 {
    if teardown_ok { run } else { 1 }
}

/// A child's exit status: its code, else `128 + signal`, else 1.
#[must_use]
pub fn child_status(code: Option<i32>, signal: Option<i32>) -> u8 {
    let status = code.or_else(|| signal.map(|signal| 128 + signal));
    status
        .and_then(|status| u8::try_from(status).ok())
        .unwrap_or(1)
}

/// Starts the sandbox, runs `command` in it (or, with none, waits for a signal), then tears
/// it down. Every message goes to stderr prefixed `opencode-sandbox: `.
///
/// # Errors
///
/// Fails, before anything exists, when the version check refuses or the signal handlers or
/// temp root cannot be set up. Later failures are reported and exit 1 after teardown.
pub fn run(repo: &Path, command: &[OsString]) -> anyhow::Result<ExitCode> {
    let version = crate::opencode::matching_cli_version()?;
    umask(Mode::S_IRWXG | Mode::S_IRWXO);

    let signal = register_signals()?;

    let (temp, layout) = Layout::create(&std::env::temp_dir(), repo)?;
    let mut sandbox = Sandbox {
        password: Password::from_bytes(&random()?),
        layout,
        server: None,
        url: None,
    };

    let status = sandbox
        .session(repo, &version, command, &signal)
        .unwrap_or_else(|err| {
            log(&format!("{err:#}"));
            1
        });

    let teardown_ok = sandbox.teardown(temp);

    Ok(ExitCode::from(exit_status(status, teardown_ok)))
}

const READY_TIMEOUT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(200);
const STOP_TIMEOUT: Duration = Duration::from_secs(10);

struct Sandbox {
    layout: Layout,
    password: Password,
    server: Option<Child>,
    url: Option<String>,
}

enum Wait {
    Ready,
    TimedOut,
    Signalled(u8),
}

impl Sandbox {
    /// Starts the server, waits for it, then runs the command or waits; returns the run's
    /// exit status.
    fn session(
        &mut self,
        repo: &Path,
        version: &str,
        command: &[OsString],
        signal: &AtomicUsize,
    ) -> anyhow::Result<u8> {
        self.start_server()?;

        match poll(signal, || self.log_ready())? {
            Wait::Ready => {}
            Wait::TimedOut => anyhow::bail!(self.start_failure("server did not start within 30 s")),
            Wait::Signalled(status) => return Ok(status),
        }
        match poll(signal, || Ok(self.guards_ready()))? {
            Wait::Ready => {}
            Wait::TimedOut => anyhow::bail!("guards plugin did not report active within 30 s"),
            Wait::Signalled(status) => return Ok(status),
        }

        let url = self.url.clone().expect("log_ready set the URL");
        self.write_service_file(version, &url)?;
        log(&format!("ready at {url}"));
        eprintln!(
            "  service file  {}\n  project dir   {}",
            self.layout.service_file.display(),
            self.layout.project_dir.display()
        );

        if command.is_empty() {
            self.wait_for_signal(signal)
        } else {
            Ok(self.run_command(repo, &url, command, signal))
        }
    }

    fn start_server(&mut self) -> anyhow::Result<()> {
        let log = std::fs::File::create(&self.layout.log)
            .with_context(|| format!("creating {}", self.layout.log.display()))?;
        let server = serve_command(&self.layout, &self.password)
            .stdout(log.try_clone().context("opening the server log")?)
            .stderr(log)
            .spawn()
            .context("starting opencode serve")?;

        self.server = Some(server);
        Ok(())
    }

    fn server_running(&mut self) -> bool {
        self.server
            .as_mut()
            .is_some_and(|server| matches!(server.try_wait(), Ok(None)))
    }

    fn log_ready(&mut self) -> anyhow::Result<bool> {
        if !self.server_running() {
            anyhow::bail!(self.start_failure("server exited before it was ready"));
        }

        let log = std::fs::read(&self.layout.log).unwrap_or_default();
        self.url = listening_url(&String::from_utf8_lossy(&log)).map(str::to_owned);

        Ok(self.url.is_some())
    }

    /// `message` followed by the server log's last 20 lines, password redacted.
    fn start_failure(&self, message: &str) -> String {
        let log = std::fs::read(&self.layout.log).unwrap_or_default();
        let log = redact(&String::from_utf8_lossy(&log), &self.password);
        let lines: Vec<_> = log.lines().collect();
        let tail = lines[lines.len().saturating_sub(20)..].join("\n");

        format!("{message}; last log lines:\n{tail}")
    }

    fn guards_ready(&self) -> bool {
        self.curl().is_some_and(|curl| {
            curl.get(&plugin_list_target(&self.layout.project_dir))
                .is_ok_and(|plugins| guards_active(&plugins))
        })
    }

    fn curl(&self) -> Option<Curl<'_>> {
        self.url.as_deref().map(|url| Curl {
            url,
            password: &self.password,
        })
    }

    fn write_service_file(&self, version: &str, url: &str) -> anyhow::Result<()> {
        let path = &self.layout.service_file;
        let pid = self.server.as_ref().expect("the server started").id();
        let json = service_file_json(&uuid_v4(random()?), version, url, pid, &self.password);

        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .with_context(|| format!("creating {}", path.display()))?;
        file.write_all(json.as_bytes())
            .with_context(|| format!("writing {}", path.display()))
    }

    fn wait_for_signal(&mut self, signal: &AtomicUsize) -> anyhow::Result<u8> {
        log("Ctrl-C stops it.");
        loop {
            if signal.load(Ordering::Relaxed) != 0 {
                return Ok(0);
            }
            if !self.server_running() {
                anyhow::bail!("server exited unexpectedly");
            }
            thread::sleep(POLL);
        }
    }

    fn run_command(
        &self,
        repo: &Path,
        url: &str,
        command: &[OsString],
        signal: &AtomicUsize,
    ) -> u8 {
        let spawned = Command::new(&command[0])
            .args(&command[1..])
            .envs(command_env(&self.layout, url, &self.password, repo))
            .spawn();
        let status = match spawned.and_then(|mut child| child.wait()) {
            Ok(status) => status,
            Err(err) => {
                log(&format!(
                    "could not run {}: {err}",
                    Path::new(&command[0]).display()
                ));
                return 127;
            }
        };

        signal_status(signal).unwrap_or_else(|| child_status(status.code(), status.signal()))
    }

    /// Sweeps sessions, stops the server, removes the temp root and reports; whether it
    /// left nothing behind.
    fn teardown(mut self, temp: tempfile::TempDir) -> bool {
        let sweep = if self.server_running() {
            self.curl()
                .map(|curl| delete_sessions(&curl, &self.layout.project_dir))
        } else {
            None
        };

        let pid = self.server.as_ref().map(Child::id);
        let stopped = self.server.as_mut().is_some_and(stop_server);

        let removed = temp.close();

        let (lines, clean) = teardown_report(
            &self.layout.project_dir,
            pid,
            sweep.as_ref(),
            stopped,
            &removed,
            &self.layout.root,
        );
        for line in lines {
            log(&line);
        }

        clean
    }
}

/// SIGTERMs the server's process group, then waits up to 10 s; whether it exited. Never
/// SIGKILLs: the server writes to the shared data dir.
fn stop_server(server: &mut Child) -> bool {
    if matches!(server.try_wait(), Ok(Some(_))) {
        return true;
    }

    let pid = Pid::from_raw(i32::try_from(server.id()).expect("a pid fits in i32"));
    if let Err(err) = killpg(pid, Signal::SIGTERM)
        && err != Errno::ESRCH
    {
        log(&format!("could not stop server {pid}: {err}"));
        return false;
    }

    let deadline = Instant::now() + STOP_TIMEOUT;
    while Instant::now() < deadline {
        if matches!(server.try_wait(), Ok(Some(_))) {
            return true;
        }
        thread::sleep(Duration::from_millis(100));
    }

    false
}

/// Polls `ready` every 200 ms for up to 30 s, stopping early on a signal.
fn poll(
    signal: &AtomicUsize,
    mut ready: impl FnMut() -> anyhow::Result<bool>,
) -> anyhow::Result<Wait> {
    let deadline = Instant::now() + READY_TIMEOUT;
    loop {
        if let Some(status) = signal_status(signal) {
            return Ok(Wait::Signalled(status));
        }
        if ready()? {
            return Ok(Wait::Ready);
        }
        if Instant::now() >= deadline {
            return Ok(Wait::TimedOut);
        }
        thread::sleep(POLL);
    }
}

/// `128 + signal` once SIGINT, SIGTERM or SIGHUP has arrived.
fn signal_status(signal: &AtomicUsize) -> Option<u8> {
    match signal.load(Ordering::Relaxed) {
        0 => None,
        sig => Some(child_status(None, i32::try_from(sig).ok())),
    }
}

/// One flag, holding the number of the last SIGINT, SIGTERM or SIGHUP received. The
/// handlers stay installed through teardown, so a second Ctrl-C cannot interrupt it.
fn register_signals() -> anyhow::Result<Arc<AtomicUsize>> {
    let flag = Arc::new(AtomicUsize::new(0));
    for sig in [SIGINT, SIGTERM, SIGHUP] {
        let number = usize::try_from(sig).expect("signal numbers are positive");
        signal_hook::flag::register_usize(sig, Arc::clone(&flag), number)
            .context("installing the signal handlers")?;
    }

    Ok(flag)
}

fn random<const N: usize>() -> anyhow::Result<[u8; N]> {
    let mut bytes = [0; N];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut urandom| urandom.read_exact(&mut bytes))
        .context("reading /dev/urandom")?;

    Ok(bytes)
}

fn log(message: &str) {
    eprintln!("opencode-sandbox: {message}");
}

/// The sandbox server's API over `curl`, the credentials on its stdin.
// keep in sync with test-opencode's curl -K - call: user opencode, credentials on stdin
struct Curl<'a> {
    url: &'a str,
    password: &'a Password,
}

impl Curl<'_> {
    fn call(&self, method: &str, target: &str) -> anyhow::Result<String> {
        let url = format!("{}{target}", self.url);
        let mut child = Command::new("curl")
            .args(curl_args(method, &url))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("starting curl")?;
        child
            .stdin
            .take()
            .expect("curl's stdin is piped")
            .write_all(curl_config(self.password).as_bytes())
            .context("writing curl's config")?;

        let output = child.wait_with_output().context("running curl")?;
        if !output.status.success() {
            anyhow::bail!(
                "{method} {target} failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }

        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

impl Api for Curl<'_> {
    fn get(&self, target: &str) -> anyhow::Result<String> {
        self.call("GET", target)
    }

    fn delete(&self, target: &str) -> anyhow::Result<()> {
        self.call("DELETE", target).map(drop)
    }
}

fn directory_query(project_dir: &Path) -> String {
    percent_encode(project_dir.as_os_str().as_bytes())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::ffi::OsStr;
    use std::io;
    use std::path::{Path, PathBuf};

    use super::*;

    const DIR: &str = "/private/var/x y";
    const LIST: &str = "/api/session?directory=%2Fprivate%2Fvar%2Fx%20y";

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

    fn list(dirs: &[(&str, &str)]) -> String {
        let data: Vec<_> = dirs
            .iter()
            .map(|(id, dir)| serde_json::json!({"id": id, "location": {"directory": dir}}))
            .collect();
        serde_json::json!({ "data": data }).to_string()
    }

    /// Answers each `GET` with the next queued list and records every call.
    struct FakeApi {
        lists: RefCell<VecDeque<anyhow::Result<String>>>,
        failing_deletes: RefCell<Vec<String>>,
        calls: RefCell<Vec<String>>,
    }

    impl FakeApi {
        fn new(lists: Vec<anyhow::Result<String>>) -> Self {
            Self {
                lists: RefCell::new(lists.into()),
                failing_deletes: RefCell::new(Vec::new()),
                calls: RefCell::new(Vec::new()),
            }
        }

        fn deletes(&self) -> Vec<String> {
            self.calls
                .borrow()
                .iter()
                .filter_map(|call| call.strip_prefix("DELETE ").map(str::to_owned))
                .collect()
        }
    }

    impl Api for FakeApi {
        fn get(&self, target: &str) -> anyhow::Result<String> {
            self.calls.borrow_mut().push(format!("GET {target}"));
            self.lists
                .borrow_mut()
                .pop_front()
                .unwrap_or_else(|| Ok(list(&[("s", DIR)])))
        }

        fn delete(&self, target: &str) -> anyhow::Result<()> {
            self.calls.borrow_mut().push(format!("DELETE {target}"));
            let mut failing = self.failing_deletes.borrow_mut();
            if let Some(at) = failing.iter().position(|t| t == target) {
                failing.remove(at);
                anyhow::bail!("500");
            }
            Ok(())
        }
    }

    #[test]
    fn an_outside_session_aborts_before_any_delete() {
        let api = FakeApi::new(vec![Ok(list(&[("in", DIR), ("out", "/home/me")]))]);

        let sweep = delete_sessions(&api, Path::new(DIR));

        assert_eq!(api.deletes(), Vec::<String>::new());
        assert_eq!(sweep.deleted, 0);
        assert!(
            sweep
                .failure
                .unwrap()
                .to_string()
                .contains("session outside")
        );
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
        assert!(
            !curl_args("GET", "http://127.0.0.1:1/x")
                .iter()
                .any(|arg| arg.contains(password.expose()))
        );
        assert!(curl_config(&password).contains(password.expose()));
        assert!(!format!("{password:?}").contains(password.expose()));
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
    fn a_sweep_deletes_until_the_list_empties() {
        let api = FakeApi::new(vec![Ok(list(&[("a", DIR), ("b", DIR)])), Ok(list(&[]))]);

        let sweep = delete_sessions(&api, Path::new(DIR));

        assert_eq!(api.deletes(), ["/api/session/a", "/api/session/b"]);
        assert_eq!(api.calls.borrow()[0], format!("GET {LIST}"));
        assert_eq!(sweep.deleted, 2);
        assert!(sweep.failure.is_none());
    }

    #[test]
    fn a_sweep_fails_when_the_list_never_empties() {
        let api = FakeApi::new(Vec::new());

        let sweep = delete_sessions(&api, Path::new(DIR));

        assert_eq!(api.deletes().len(), 5);
        assert_eq!(sweep.deleted, 5);
        assert!(sweep.failure.is_some());
    }

    #[test]
    fn a_failed_list_fails_before_any_delete() {
        let api = FakeApi::new(vec![Err(anyhow::anyhow!("curl failed"))]);

        let sweep = delete_sessions(&api, Path::new(DIR));

        assert_eq!(api.deletes(), Vec::<String>::new());
        assert_eq!(sweep.failure.unwrap().to_string(), "curl failed");
    }

    #[test]
    fn a_failed_delete_is_retried_next_round() {
        let api = FakeApi::new(vec![
            Ok(list(&[("a", DIR), ("b", DIR)])),
            Ok(list(&[("a", DIR)])),
            Ok(list(&[])),
        ]);
        api.failing_deletes
            .borrow_mut()
            .push("/api/session/a".to_owned());

        let sweep = delete_sessions(&api, Path::new(DIR));

        assert_eq!(
            api.deletes(),
            ["/api/session/a", "/api/session/b", "/api/session/a"]
        );
        assert_eq!(sweep.deleted, 2);
        assert!(sweep.failure.is_none());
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
    fn percent_encode_keeps_only_unreserved_bytes() {
        assert_eq!(
            percent_encode(b"/private/var/x y"),
            "%2Fprivate%2Fvar%2Fx%20y"
        );
        assert_eq!(percent_encode(b"Az09-_.~"), "Az09-_.~");
        assert_eq!(percent_encode("é".as_bytes()), "%C3%A9");
    }

    #[test]
    fn targets_filter_by_the_project_dir() {
        assert_eq!(session_list_target(Path::new(DIR)), LIST);
        assert_eq!(
            plugin_list_target(Path::new(DIR)),
            "/api/plugin?directory=%2Fprivate%2Fvar%2Fx%20y"
        );
    }

    #[test]
    fn session_ids_lists_sessions_in_the_project_dir() {
        let dir = Path::new(DIR);

        assert_eq!(
            session_ids(&list(&[("a", DIR), ("b", DIR)]), dir).unwrap(),
            ["a", "b"]
        );
        assert_eq!(session_ids(&list(&[]), dir).unwrap(), Vec::<String>::new());
        assert_eq!(
            session_ids(&list(&[("a", "/private/var/x")]), dir)
                .unwrap_err()
                .to_string(),
            format!("session outside {DIR}")
        );
        assert!(session_ids("not json", dir).is_err());
        assert!(session_ids("{}", dir).is_err());
    }

    #[test]
    fn a_project_dir_that_is_not_utf8_matches_no_session() {
        let dir = Path::new(OsStr::from_bytes(b"/p\xff"));

        assert_eq!(
            session_ids(r#"{"data": [{"id": "a"}]}"#, dir)
                .unwrap_err()
                .to_string(),
            format!("session outside {}", dir.display())
        );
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
    fn redact_hides_every_copy_of_the_password() {
        let pw = password();
        let text = format!("a {} b {}", pw.expose(), pw.expose());

        assert_eq!(redact(&text, &pw), "a <redacted> b <redacted>");
    }

    fn report(
        pid: Option<u32>,
        sweep: Option<&Sweep>,
        stopped: bool,
        removed: &io::Result<()>,
    ) -> (Vec<String>, bool) {
        teardown_report(
            Path::new("/p"),
            pid,
            sweep,
            stopped,
            removed,
            Path::new("/r"),
        )
    }

    #[test]
    fn a_clean_teardown_reports_one_line() {
        let swept = Sweep {
            deleted: 3,
            failure: None,
        };

        assert_eq!(
            report(Some(7), Some(&swept), true, &Ok(())),
            (
                vec!["deleted 3 session(s), stopped server 7".to_owned()],
                true
            )
        );
        assert_eq!(report(None, None, false, &Ok(())), (vec![], true));
    }

    #[test]
    fn teardown_reports_what_it_left_behind() {
        let failed = Sweep {
            deleted: 1,
            failure: Some(anyhow::anyhow!("session outside /p")),
        };
        let swept = Sweep {
            deleted: 2,
            failure: None,
        };
        let removal_failed = Err(io::Error::other("busy"));

        assert_eq!(
            report(Some(7), Some(&failed), true, &Ok(())),
            (
                vec![
                    "could not delete sessions: session outside /p".to_owned(),
                    "deleted 1 session(s), stopped server 7".to_owned(),
                    "sessions under /p may remain".to_owned(),
                ],
                false
            )
        );
        assert_eq!(
            report(Some(7), None, true, &Ok(())),
            (
                vec![
                    "deleted ? session(s), stopped server 7".to_owned(),
                    "sessions under /p may remain".to_owned(),
                ],
                false
            )
        );
        assert_eq!(
            report(Some(7), Some(&swept), false, &Ok(())),
            (
                vec!["deleted 2 session(s); server 7 did not stop within 10 s".to_owned()],
                false
            )
        );
        assert_eq!(
            report(Some(7), Some(&swept), true, &removal_failed),
            (
                vec![
                    "deleted 2 session(s), stopped server 7".to_owned(),
                    "could not remove /r: busy".to_owned(),
                ],
                false
            )
        );
        assert_eq!(
            report(None, None, false, &removal_failed),
            (vec!["could not remove /r: busy".to_owned()], false)
        );
    }

    #[test]
    fn exit_status_is_1_when_teardown_left_something() {
        assert_eq!(exit_status(0, true), 0);
        assert_eq!(exit_status(130, true), 130);
        assert_eq!(exit_status(0, false), 1);
        assert_eq!(exit_status(130, false), 1);
    }

    #[test]
    fn child_status_maps_a_signal_to_128_plus_it() {
        assert_eq!(child_status(Some(3), None), 3);
        assert_eq!(child_status(None, Some(2)), 130);
        assert_eq!(child_status(None, None), 1);
    }

    #[test]
    fn uuid_v4_is_a_lowercase_version_4_uuid() {
        let uuid = uuid_v4([0xff; 16]);

        assert_eq!(uuid, "ffffffff-ffff-4fff-bfff-ffffffffffff");
        assert_eq!(uuid_v4([0; 16]), "00000000-0000-4000-8000-000000000000");
    }

    #[test]
    fn a_password_is_64_hex_characters() {
        let pw = Password::from_bytes(&[0xab; 32]);

        assert_eq!(pw.expose().len(), 64);
        assert!(pw.expose().chars().all(|c| c == 'a' || c == 'b'));
    }
}
