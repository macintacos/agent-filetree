//! `xtask try sandbox`: a private `opencode serve` in a 0700 temp root, torn down on
//! every exit.
//!
//! With no command it waits for SIGINT, SIGTERM or SIGHUP and exits 0; with one it runs it
//! with the sandbox env and exits with its status (`128 + signal` when signalled, 127 when
//! it cannot start). Teardown deletes only sessions under the project dir, SIGTERMs the
//! server's group (never SIGKILL) and removes the temp root, exiting 1 when it leaves
//! anything behind. `run`, `Sandbox`, `poll`, `teardown::stop_server` and `curl::Curl` do the
//! I/O; every other function only computes. `server` holds the set-up, `teardown` the
//! session sweep and the report, and `curl` the client the sandbox reaches the server with.

use std::ffi::OsString;
use std::fmt::{self, Write as _};
use std::io::{self, Read as _, Write as _};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, ExitStatus};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Context;
use nix::sys::stat::{Mode, umask};
use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};

mod curl;
mod server;
mod teardown;

use curl::plugin_list_target;
pub(crate) use curl::{Curl, curl_config, directory_query};
pub use server::{Layout, guards_config};
use server::{
    command_env, guards_active, listening_url, serve_command, service_file_json, uuid_v4,
};
use teardown::{Api, Server, Teardown, delete_sessions, stop_server};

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

/// `text` with the password replaced by `<redacted>`.
fn redact(text: &str, password: &Password) -> String {
    text.replace(password.expose(), "<redacted>")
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
/// it down. Every message goes to stderr prefixed `try sandbox: `.
///
/// # Errors
///
/// Fails, before anything exists, when the version check refuses or the signal handlers,
/// password or temp root cannot be set up. Later failures are reported and exit 1 after
/// teardown.
pub fn run(repo: &Path, command: &[OsString]) -> anyhow::Result<ExitCode> {
    let version = crate::harness::opencode::matching_cli_version()?;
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
    write_stderr(&format!("try sandbox: {message}"));
}

fn write_stderr(text: &str) {
    // After a hangup stderr is gone, and there is nowhere left to report the failure.
    let _ = writeln!(io::stderr().lock(), "{text}");
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    })
}

#[cfg(test)]
mod tests {

    use std::ffi::OsStr;

    use std::path::PathBuf;

    use super::curl::curl_args;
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
    fn redact_hides_every_copy_of_the_password() {
        let pw = password();
        let text = format!("a {} b {}", pw.expose(), pw.expose());

        assert_eq!(redact(&text, &pw), "a <redacted> b <redacted>");
    }

    #[test]
    fn child_status_maps_a_signal_to_128_plus_it() {
        assert_eq!(child_status(ExitStatus::from_raw(3 << 8)), 3);
        assert_eq!(child_status(ExitStatus::from_raw(2)), 130);
    }

    #[test]
    fn a_password_is_64_hex_characters() {
        let pw = Password::from_bytes(&[0xab; 32]);

        assert_eq!(pw.expose().len(), 64);
        assert!(pw.expose().chars().all(|c| c == 'a' || c == 'b'));
    }
}
