//! `xtask opencode-sandbox`: a private `opencode serve` in a 0700 temp root, torn down on
//! every exit.
//!
//! With no command it waits for SIGINT, SIGTERM or SIGHUP and exits 0; with one it runs it
//! with the sandbox env and exits with its status (`128 + signal` when signalled, 127 when
//! it cannot start). Teardown deletes only sessions under the project dir, SIGTERMs the
//! server's group (never SIGKILL) and removes the temp root, exiting 1 when it leaves
//! anything behind. `run`, `Sandbox`, `stop_server`, `poll` and `Curl` do the I/O; every
//! other function only computes.

use std::ffi::OsString;
use std::fmt::{self, Write as _};
use std::io::{self, Read as _, Write as _};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, ExitStatus, Stdio};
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
pub(crate) struct Password(String);

impl Password {
    /// The password the sandbox's command reads from `OPENCODE_PASSWORD`.
    pub(crate) fn new(password: String) -> Self {
        Self(password)
    }

    /// The password as lowercase hex.
    fn from_bytes(bytes: &[u8; 32]) -> Self {
        Self(hex(bytes))
    }

    /// The password itself, for an env value, curl's stdin config or the service file.
    fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Password {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Password(<redacted>)")
    }
}

/// `bytes` as a lowercase version-4 UUID.
fn uuid_v4(mut bytes: [u8; 16]) -> String {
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
    log: PathBuf,
    pub config_file: PathBuf,
    service_file: PathBuf,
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
fn serve_command(layout: &Layout, password: &Password) -> Command {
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
fn listening_url(log: &str) -> Option<&str> {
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
fn guards_active(plugins_json: &str) -> bool {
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
fn percent_encode(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut encoded, &byte| {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
        encoded
    })
}

/// `GET` target listing the sessions under `project_dir`.
fn session_list_target(project_dir: &Path) -> String {
    format!("/api/session?directory={}", directory_query(project_dir))
}

/// `GET` target listing the plugins loaded for `project_dir`.
fn plugin_list_target(project_dir: &Path) -> String {
    format!("/api/plugin?directory={}", directory_query(project_dir))
}

/// The ids in a session list, all of which must lie in `project_dir`: the data dir is
/// shared, and teardown deletes every id listed.
fn session_ids(list_json: &str, project_dir: &Path) -> anyhow::Result<Vec<String>> {
    let json: serde_json::Value =
        serde_json::from_str(list_json).context("parsing the session list")?;
    let sessions = json["data"]
        .as_array()
        .context("the session list has no data array")?;

    // The server reports dirs as strings, so none can match one that is not UTF-8.
    let Some(dir) = project_dir.to_str() else {
        anyhow::bail!("session outside {}", project_dir.display());
    };
    for session in sessions {
        let location = session["location"]["directory"]
            .as_str()
            .context("a session has no string location.directory")?;
        if location != dir {
            anyhow::bail!("session outside {}", project_dir.display());
        }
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

/// The sandbox server's HTTP API, as teardown uses it. Each call fails when the request
/// fails or answers an error status.
trait Api {
    /// The body of a `GET` of `target`.
    fn get(&self, target: &str) -> anyhow::Result<String>;

    /// `DELETE`s `target`.
    fn delete(&self, target: &str) -> anyhow::Result<()>;
}

/// What a session sweep did: how many sessions it deleted, and why it stopped short.
#[derive(Debug)]
struct Sweep {
    deleted: usize,
    failure: Option<anyhow::Error>,
}

const SWEEP_ROUNDS: usize = 5;

/// Deletes every session under `project_dir`, re-listing since the list is paged, for up
/// to five rounds.
fn delete_sessions(api: &impl Api, project_dir: &Path) -> Sweep {
    let target = session_list_target(project_dir);
    let mut deleted = 0;
    let mut last_err = None;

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
        for id in ids {
            match api.delete(&format!("/api/session/{id}")) {
                Ok(()) => deleted += 1,
                Err(err) => last_err = Some(err),
            }
        }
    }

    let remain = format!("sessions remain after {SWEEP_ROUNDS} rounds");
    Sweep {
        deleted,
        failure: Some(match last_err {
            Some(err) => err.context(remain),
            None => anyhow::anyhow!(remain),
        }),
    }
}

/// curl's arguments for one call; the credentials go on stdin as [`curl_config`]. `-q`,
/// which must come first, skips the user's `.curlrc`; the server is local, so no proxy.
fn curl_args<'a>(method: &'a str, url: &'a str) -> [&'a str; 12] {
    [
        "-q",
        "--noproxy",
        "*",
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
pub(crate) fn curl_config(password: &Password) -> String {
    format!("user = \"opencode:{}\"\n", password.expose())
}

/// The sandbox's service file, in the shape of the shared service's.
fn service_file_json(id: &str, version: &str, url: &str, pid: u32, password: &Password) -> String {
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
fn command_env(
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
fn redact(text: &str, password: &Password) -> String {
    text.replace(password.expose(), "<redacted>")
}

/// What became of the server at teardown.
#[derive(Debug)]
enum Server {
    NotStarted,
    Stopped(u32),
    StillRunning(u32),
    SignalFailed(u32, Errno),
}

/// What teardown did: the server's fate, the sweep if one ran, and the root's removal.
#[derive(Debug)]
struct Teardown {
    server: Server,
    sweep: Option<Sweep>,
    removed: io::Result<()>,
}

impl Teardown {
    /// The report lines, without the `opencode-sandbox: ` prefix.
    fn lines(&self, project_dir: &Path, root: &Path) -> Vec<String> {
        let mut lines = Vec::new();
        let deleted = self
            .sweep
            .as_ref()
            .map_or_else(|| "?".to_owned(), |sweep| sweep.deleted.to_string());

        if let Some(failure) = self.sweep.as_ref().and_then(|sweep| sweep.failure.as_ref()) {
            lines.push(format!("could not delete sessions: {failure:#}"));
        }
        let server_line = match &self.server {
            Server::NotStarted => None,
            Server::Stopped(pid) => Some(format!(
                "deleted {deleted} session(s), stopped server {pid}"
            )),
            Server::StillRunning(pid) => Some(format!(
                "deleted {deleted} session(s); server {pid} did not stop within {} s",
                STOP_TIMEOUT.as_secs()
            )),
            Server::SignalFailed(pid, err) => Some(format!(
                "deleted {deleted} session(s); could not stop server {pid}: {err}"
            )),
        };
        if let Some(line) = server_line {
            lines.push(line);
            if !self.swept() {
                lines.push(format!(
                    "sessions under {} may remain",
                    project_dir.display()
                ));
            }
        }
        if let Err(err) = &self.removed {
            lines.push(format!("could not remove {}: {err}", root.display()));
        }

        lines
    }

    fn left_nothing_behind(&self) -> bool {
        self.removed.is_ok()
            && match self.server {
                Server::NotStarted => true,
                Server::Stopped(_) => self.swept(),
                Server::StillRunning(_) | Server::SignalFailed(..) => false,
            }
    }

    fn swept(&self) -> bool {
        self.sweep
            .as_ref()
            .is_some_and(|sweep| sweep.failure.is_none())
    }
}

/// A child's exit status: its code, else `128 + signal`, else 1.
fn child_status(status: ExitStatus) -> u8 {
    status
        .code()
        .or_else(|| status.signal().map(|signal| 128 + signal))
        .and_then(|status| u8::try_from(status).ok())
        .unwrap_or(1)
}

/// Starts the sandbox, runs `command` in it (or, with none, waits for a signal), then tears
/// it down. Every message goes to stderr prefixed `opencode-sandbox: `.
///
/// # Errors
///
/// Fails, before anything exists, when the version check refuses or the signal handlers,
/// password or temp root cannot be set up. Later failures are reported and exit 1 after
/// teardown.
pub fn run(repo: &Path, command: &[OsString]) -> anyhow::Result<ExitCode> {
    let version = crate::opencode::matching_cli_version()?;
    // The server, curl and the command inherit it, so whatever they write stays private.
    umask(Mode::S_IRWXG | Mode::S_IRWXO);

    let signal = register_signals()?;

    let password = Password::from_bytes(&random()?);
    let (temp, layout) = Layout::create(&std::env::temp_dir(), repo)?;
    let mut sandbox = Sandbox {
        repo: repo.to_owned(),
        version,
        signal,
        temp,
        layout,
        password,
        server: None,
        url: None,
    };

    let status = sandbox.session(command).unwrap_or_else(|err| {
        log(&format!("{err:#}"));
        1
    });

    let teardown = sandbox.teardown();

    Ok(ExitCode::from(if teardown.left_nothing_behind() {
        status
    } else {
        1
    }))
}

const READY_TIMEOUT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(200);
const STOP_TIMEOUT: Duration = Duration::from_secs(10);
const STOP_POLL: Duration = Duration::from_millis(100);

#[derive(Debug)]
struct Sandbox {
    repo: PathBuf,
    version: String,
    signal: Arc<AtomicUsize>,
    temp: tempfile::TempDir,
    layout: Layout,
    password: Password,
    server: Option<Child>,
    /// Set once the server logs it, for teardown's sweep.
    url: Option<String>,
}

#[derive(Debug)]
enum Wait<T> {
    Ready(T),
    TimedOut,
    Signalled(u8),
}

impl Sandbox {
    /// Starts the server, waits for it, then runs the command or waits; returns the run's
    /// exit status.
    fn session(&mut self, command: &[OsString]) -> anyhow::Result<u8> {
        let pid = self.start_server()?;
        let signal = Arc::clone(&self.signal);
        let timeout = READY_TIMEOUT.as_secs();

        let url = match poll(&signal, || self.logged_url())? {
            Wait::Ready(url) => url,
            Wait::TimedOut => anyhow::bail!(
                self.start_failure(&format!("server did not start within {timeout} s"))
            ),
            Wait::Signalled(status) => return Ok(status),
        };
        self.url = Some(url.clone());

        match poll(&signal, || self.guards_ready(&url))? {
            Wait::Ready(()) => {}
            Wait::TimedOut => anyhow::bail!(self.start_failure(&format!(
                "guards plugin did not report active within {timeout} s"
            ))),
            Wait::Signalled(status) => return Ok(status),
        }

        self.write_service_file(pid, &url)?;
        log(&format!("ready at {url}"));
        write_stderr(&format!(
            "  service file  {}\n  project dir   {}",
            self.layout.service_file.display(),
            self.layout.project_dir.display()
        ));

        if let Some(status) = signal_status(&signal) {
            return Ok(status);
        }
        match command {
            [] => self.wait_for_signal(),
            [program, args @ ..] => Ok(self.run_command(&url, program, args)),
        }
    }

    /// Spawns the server; its pid.
    fn start_server(&mut self) -> anyhow::Result<u32> {
        let log_file = std::fs::File::create(&self.layout.log)
            .with_context(|| format!("creating {}", self.layout.log.display()))?;
        let server = serve_command(&self.layout, &self.password)
            .stdout(log_file.try_clone().context("opening the server log")?)
            .stderr(log_file)
            .spawn()
            .context("starting opencode serve")?;

        let pid = server.id();
        self.server = Some(server);
        Ok(pid)
    }

    fn server_running(&mut self) -> bool {
        self.server
            .as_mut()
            .is_some_and(|server| matches!(server.try_wait(), Ok(None)))
    }

    /// The URL once the server has logged it; fails if the server has exited.
    fn logged_url(&mut self) -> anyhow::Result<Option<String>> {
        if !self.server_running() {
            anyhow::bail!(self.start_failure("server exited before it was ready"));
        }

        let log_text = std::fs::read(&self.layout.log).unwrap_or_default();
        Ok(listening_url(&String::from_utf8_lossy(&log_text)).map(str::to_owned))
    }

    /// `Some` once the guards plugin is active; fails if the server has exited.
    fn guards_ready(&mut self, url: &str) -> anyhow::Result<Option<()>> {
        if !self.server_running() {
            anyhow::bail!(self.start_failure("server exited before the guards plugin was active"));
        }

        let curl = Curl {
            url,
            password: &self.password,
        };
        Ok(curl
            .get(&plugin_list_target(&self.layout.project_dir))
            .is_ok_and(|plugins| guards_active(&plugins))
            .then_some(()))
    }

    /// `message` followed by the server log's last 20 lines, password redacted.
    fn start_failure(&self, message: &str) -> String {
        let log_bytes = std::fs::read(&self.layout.log).unwrap_or_default();
        let log_text = redact(&String::from_utf8_lossy(&log_bytes), &self.password);
        let lines: Vec<_> = log_text.lines().collect();
        let tail = lines[lines.len().saturating_sub(20)..].join("\n");

        format!("{message}; last log lines:\n{tail}")
    }

    fn write_service_file(&self, pid: u32, url: &str) -> anyhow::Result<()> {
        let json = service_file_json(&uuid_v4(random()?), &self.version, url, pid, &self.password);
        write_private(&self.layout.service_file, &json)
    }

    fn wait_for_signal(&mut self) -> anyhow::Result<u8> {
        log("Ctrl-C stops it.");
        loop {
            if self.signal.load(Ordering::Relaxed) != 0 {
                return Ok(0);
            }
            if !self.server_running() {
                anyhow::bail!("server exited unexpectedly");
            }
            thread::sleep(POLL);
        }
    }

    fn run_command(&self, url: &str, program: &OsString, args: &[OsString]) -> u8 {
        let name = Path::new(program).display();
        let spawned = Command::new(program)
            .args(args)
            .envs(command_env(&self.layout, url, &self.password, &self.repo))
            .spawn();
        let mut child = match spawned {
            Ok(child) => child,
            Err(err) => {
                log(&format!("could not run {name}: {err}"));
                return 127;
            }
        };

        let status = match child.wait() {
            Ok(status) => status,
            Err(err) => {
                log(&format!("could not wait for {name}: {err}"));
                return 1;
            }
        };

        signal_status(&self.signal).unwrap_or_else(|| child_status(status))
    }

    /// Sweeps sessions, stops the server, removes the temp root and reports.
    fn teardown(mut self) -> Teardown {
        let running = self.server_running();
        let sweep = self.url.as_deref().filter(|_| running).map(|url| {
            let curl = Curl {
                url,
                password: &self.password,
            };
            delete_sessions(&curl, &self.layout.project_dir)
        });

        let server = self.server.as_mut().map_or(Server::NotStarted, stop_server);

        let removed = self.temp.close();

        let teardown = Teardown {
            server,
            sweep,
            removed,
        };
        for line in teardown.lines(&self.layout.project_dir, &self.layout.root) {
            log(&line);
        }

        teardown
    }
}

/// SIGTERMs the server's process group, then waits up to [`STOP_TIMEOUT`]. Never
/// SIGKILLs: the server writes to the shared data dir.
fn stop_server(server: &mut Child) -> Server {
    let id = server.id();
    if matches!(server.try_wait(), Ok(Some(_))) {
        return Server::Stopped(id);
    }

    let pid = Pid::from_raw(i32::try_from(id).expect("a pid fits in i32"));
    if let Err(err) = killpg(pid, Signal::SIGTERM)
        && err != Errno::ESRCH
    {
        return Server::SignalFailed(id, err);
    }

    let deadline = Instant::now() + STOP_TIMEOUT;
    while Instant::now() < deadline {
        if matches!(server.try_wait(), Ok(Some(_))) {
            return Server::Stopped(id);
        }
        thread::sleep(STOP_POLL);
    }

    Server::StillRunning(id)
}

/// Polls `ready` every [`POLL`] for up to [`READY_TIMEOUT`] until it yields a value,
/// stopping early on a signal.
fn poll<T>(
    signal: &AtomicUsize,
    mut ready: impl FnMut() -> anyhow::Result<Option<T>>,
) -> anyhow::Result<Wait<T>> {
    let deadline = Instant::now() + READY_TIMEOUT;
    loop {
        if let Some(status) = signal_status(signal) {
            return Ok(Wait::Signalled(status));
        }
        if let Some(value) = ready()? {
            return Ok(Wait::Ready(value));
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
        sig => Some(u8::try_from(128 + sig).unwrap_or(1)),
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

/// Creates `path` 0600, failing if it exists, and writes `contents`.
fn write_private(path: &Path, contents: &str) -> anyhow::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .with_context(|| format!("creating {}", path.display()))?;
    file.write_all(contents.as_bytes())
        .with_context(|| format!("writing {}", path.display()))
}

fn log(message: &str) {
    write_stderr(&format!("opencode-sandbox: {message}"));
}

fn write_stderr(text: &str) {
    // After a hangup stderr is gone, and there is nowhere left to report the failure.
    let _ = writeln!(io::stderr().lock(), "{text}");
}

/// The sandbox server's API over `curl`, the credentials on its stdin.
#[derive(Debug)]
pub(crate) struct Curl<'a> {
    pub(crate) url: &'a str,
    pub(crate) password: &'a Password,
}

impl Curl<'_> {
    /// The body of `method target`; fails on an error status or after 10 s.
    pub(crate) fn call(&self, method: &str, target: &str) -> anyhow::Result<String> {
        let url = format!("{}{target}", self.url);
        let mut child = Command::new("curl")
            .args(curl_args(method, &url))
            .process_group(0) // a second Ctrl-C must not kill a teardown request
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

/// `project_dir` percent-encoded for a query value.
pub(crate) fn directory_query(project_dir: &Path) -> String {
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
    fn a_sweep_that_keeps_failing_to_delete_gives_the_cause() {
        let api = FakeApi::new(Vec::new());
        api.failing_deletes
            .borrow_mut()
            .extend(std::iter::repeat_n("/api/session/s".to_owned(), 5));

        let sweep = delete_sessions(&api, Path::new(DIR));

        assert_eq!(
            format!("{:#}", sweep.failure.unwrap()),
            "sessions remain after 5 rounds: 500"
        );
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
    fn a_session_without_a_location_is_a_shape_error() {
        assert_eq!(
            session_ids(r#"{"data": [{"id": "a"}]}"#, Path::new(DIR))
                .unwrap_err()
                .to_string(),
            "a session has no string location.directory"
        );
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

    fn swept(deleted: usize) -> Sweep {
        Sweep {
            deleted,
            failure: None,
        }
    }

    fn report(
        server: Server,
        sweep: Option<Sweep>,
        removed: io::Result<()>,
    ) -> (Vec<String>, bool) {
        let teardown = Teardown {
            server,
            sweep,
            removed,
        };
        (
            teardown.lines(Path::new("/p"), Path::new("/r")),
            teardown.left_nothing_behind(),
        )
    }

    #[test]
    fn a_clean_teardown_reports_one_line() {
        assert_eq!(
            report(Server::Stopped(7), Some(swept(3)), Ok(())),
            (
                vec!["deleted 3 session(s), stopped server 7".to_owned()],
                true
            )
        );
        assert_eq!(report(Server::NotStarted, None, Ok(())), (vec![], true));
    }

    #[test]
    fn teardown_reports_what_it_left_behind() {
        let failed = Some(Sweep {
            deleted: 1,
            failure: Some(anyhow::anyhow!("session outside /p")),
        });
        let removal_failed = || Err(io::Error::other("busy"));

        assert_eq!(
            report(Server::Stopped(7), failed, Ok(())),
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
            report(Server::Stopped(7), None, Ok(())),
            (
                vec![
                    "deleted ? session(s), stopped server 7".to_owned(),
                    "sessions under /p may remain".to_owned(),
                ],
                false
            )
        );
        assert_eq!(
            report(Server::StillRunning(7), Some(swept(2)), Ok(())),
            (
                vec!["deleted 2 session(s); server 7 did not stop within 10 s".to_owned()],
                false
            )
        );
        assert_eq!(
            report(Server::Stopped(7), Some(swept(2)), removal_failed()),
            (
                vec![
                    "deleted 2 session(s), stopped server 7".to_owned(),
                    "could not remove /r: busy".to_owned(),
                ],
                false
            )
        );
        assert_eq!(
            report(Server::NotStarted, None, removal_failed()),
            (vec!["could not remove /r: busy".to_owned()], false)
        );
    }

    #[test]
    fn a_server_that_could_not_be_signalled_is_reported_with_the_error() {
        assert_eq!(
            report(
                Server::SignalFailed(7, Errno::EPERM),
                Some(swept(2)),
                Ok(())
            ),
            (
                vec![format!(
                    "deleted 2 session(s); could not stop server 7: {}",
                    Errno::EPERM
                )],
                false
            )
        );
    }

    #[test]
    fn child_status_maps_a_signal_to_128_plus_it() {
        assert_eq!(child_status(ExitStatus::from_raw(3 << 8)), 3);
        assert_eq!(child_status(ExitStatus::from_raw(2)), 130);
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
