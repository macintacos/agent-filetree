//! `Layout::create` in a temp base, and `xtask try sandbox` against stub `opencode`
//! and `curl` binaries in a cleared environment.

use std::fs;
use std::io::{BufRead as _, BufReader, Read as _};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};

use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use xtask::harness::opencode::sandbox::Layout;

use crate::support::stub;

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn the_layout_is_private_to_the_user() {
    let base = tempfile::tempdir().unwrap();

    let (_root, layout) = Layout::create(base.path()).unwrap();

    for dir in [
        &layout.root,
        &layout.config_home.join("opencode"),
        &layout.state_home.join("opencode"),
        &layout.project_dir,
    ] {
        assert_eq!(mode(dir), 0o700, "{}", dir.display());
    }
    assert_eq!(mode(&layout.config_file), 0o600);
    assert!(
        layout
            .root
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("opencode-sandbox.")
    );
}

#[test]
fn the_config_denies_skills_and_asks_before_shell_commands() {
    let base = tempfile::tempdir().unwrap();

    let (_root, layout) = Layout::create(base.path()).unwrap();

    let config: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&layout.config_file).unwrap()).unwrap();
    assert_eq!(
        config,
        serde_json::json!({"permission": {"skill": "deny", "shell": "ask"}})
    );
}

#[test]
fn the_project_dir_is_canonical() {
    let base = tempfile::tempdir().unwrap();

    let (_root, layout) = Layout::create(base.path()).unwrap();

    assert_eq!(
        layout.project_dir.canonicalize().unwrap(),
        layout.project_dir
    );
    assert!(layout.project_dir.ends_with("project"));
}

const OPENCODE: &str = r#"if [ "$1" = --version ]; then
	echo "opencode v1.2.3"
	exit 0
fi
echo "server listening on http://127.0.0.1:1"
if [ -e "$RECORD/server-exits" ]; then
	while [ ! -e "$RECORD/die" ]; do sleep 0.05; done
	exit 0
fi
exec sleep 600
"#;

/// Answers the plugin list, failing once when `$RECORD/plugins-fail-once` exists; lists one
/// session in `$RECORD/dir` until it is deleted; and records each call's argv, stdin, pid and
/// process group.
const CURL: &str = r#"printf '%s\n' "$*" >>"$RECORD/curl-argv"
cat >>"$RECORD/curl-stdin"
echo "$(ps -o pgid= -p $$ | tr -d ' ') $$" >>"$RECORD/curl-groups"
for url; do :; done
case "$url" in
*/api/plugin*)
	if [ -e "$RECORD/plugins-fail-once" ]; then
		rm "$RECORD/plugins-fail-once"
		exit 22
	fi
	echo '{"data":[]}'
	;;
*/api/session/*) : >"$RECORD/deleted" ;;
*/api/session*)
	if [ -e "$RECORD/dir" ] && [ ! -e "$RECORD/deleted" ]; then
		printf '{"data":[{"id":"s1","location":{"directory":"%s"}}]}\n' "$(cat "$RECORD/dir")"
	else
		echo '{"data":[]}'
	fi
	;;
esac
"#;

/// Records the sandbox's project dir for the stub curl, then runs its arguments.
const COMMAND: &str = r#"printf %s "$OPENCODE_SANDBOX_DIR" >"$RECORD/dir"
env >"$RECORD/env"
exec "$@"
"#;

struct Case {
    tmp: tempfile::TempDir,
}

impl Case {
    /// A temp dir with stub `opencode`, `curl` and `command` in `bin/`, plus `record/`,
    /// `state/` and `tmp/`.
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("bin");
        fs::create_dir(&bin).unwrap();
        stub(&bin, "opencode", OPENCODE);
        stub(&bin, "curl", CURL);
        stub(&bin, "command", COMMAND);
        for dir in ["record", "state", "tmp"] {
            fs::create_dir(tmp.path().join(dir)).unwrap();
        }

        Self { tmp }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.tmp.path().join(name)
    }

    fn xtask(&self, command: &[&str]) -> Command {
        let mut xtask = Command::new(env!("CARGO_BIN_EXE_xtask"));
        xtask
            .env_clear()
            .env("HOME", self.path("home"))
            .env("XDG_STATE_HOME", self.path("state"))
            .env("TMPDIR", self.path("tmp"))
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.path("bin").display()),
            )
            .env("RECORD", self.path("record"))
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .args(["try", "--dir", ".", "sandbox"])
            .args(command);
        xtask
    }

    fn run(&self, command: &[&str]) -> Output {
        self.xtask(command).output().unwrap()
    }

    /// Starts the sandbox with no command and returns it once it reports ready, with the
    /// stderr read so far.
    fn start_waiting(&self) -> (Child, BufReader<std::process::ChildStderr>, String) {
        let mut child = self.xtask(&[]).stderr(Stdio::piped()).spawn().unwrap();
        let mut stderr = BufReader::new(child.stderr.take().unwrap());
        let mut seen = String::new();
        while !seen.contains("Ctrl-C stops it.") {
            assert_ne!(stderr.read_line(&mut seen).unwrap(), 0, "{seen}");
        }

        (child, stderr, seen)
    }

    fn record(&self, name: &str) -> String {
        fs::read_to_string(self.path("record").join(name)).unwrap_or_default()
    }

    #[track_caller]
    fn assert_torn_down(&self, stderr: &str, deleted: usize) {
        let line = format!("try sandbox: deleted {deleted} session(s), stopped server ");
        assert!(stderr.contains(&line), "{line:?} missing from {stderr}");
        assert_eq!(fs::read_dir(self.path("tmp")).unwrap().count(), 0);

        let password = self
            .record("curl-stdin")
            .lines()
            .next()
            .unwrap()
            .strip_prefix("user = \"opencode:")
            .unwrap()
            .trim_end_matches('"')
            .to_owned();
        assert!(!self.record("curl-argv").contains(&password));
        assert!(!stderr.contains(&password));
    }
}

#[test]
fn a_command_exits_with_its_status_after_teardown() {
    let case = Case::new();

    let output = case.run(&["command", "sh", "-c", "exit 3"]);

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(3), "{stderr}");
    case.assert_torn_down(&stderr, 1);
}

#[test]
fn the_command_gets_the_sandbox_env() {
    let case = Case::new();

    let output = case.run(&["command", "true"]);

    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let env = case.record("env");
    for name in [
        "OPENCODE_SANDBOX_URL=http://127.0.0.1:1",
        "OPENCODE_SANDBOX_DIR=",
        "OPENCODE_SANDBOX_SERVICE_FILE=",
        "OPENCODE_PASSWORD=",
        "OPENCODE_CLI_CONFIG_CONTENT=",
    ] {
        assert!(env.contains(name), "{name} missing from {env}");
    }
}

#[test]
fn the_command_waits_until_the_server_lists_its_plugins() {
    let case = Case::new();
    fs::write(case.path("record/plugins-fail-once"), "").unwrap();

    let output = case.run(&["command", "true"]);

    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let polls = case.record("curl-argv").matches("/api/plugin").count();
    assert_eq!(polls, 2);
}

#[test]
fn a_signal_during_the_command_exits_128_plus_it() {
    for (name, status) in [("TERM", 143), ("HUP", 129), ("INT", 130)] {
        let case = Case::new();

        let output = case.run(&["command", "sh", "-c", &format!("kill -{name} $PPID")]);

        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(status), "{name}: {stderr}");
        case.assert_torn_down(&stderr, 1);
    }
}

#[test]
fn a_command_that_cannot_start_exits_127() {
    let case = Case::new();

    let output = case.run(&["/nonexistent/program"]);

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(127), "{stderr}");
    assert!(
        stderr.contains("could not run /nonexistent/program"),
        "{stderr}"
    );
    case.assert_torn_down(&stderr, 0);
}

#[test]
fn with_no_command_it_waits_for_a_signal_and_exits_0() {
    let case = Case::new();
    let (mut child, mut stderr, mut seen) = case.start_waiting();

    let service_file = seen
        .lines()
        .find_map(|line| line.trim().strip_prefix("service file"))
        .unwrap()
        .trim()
        .to_owned();
    assert_eq!(mode(Path::new(&service_file)), 0o600);
    let service: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&service_file).unwrap()).unwrap();
    assert_eq!(service["url"], "http://127.0.0.1:1");
    assert_eq!(service["version"], "1.2.3");
    assert!(service["pid"].as_u64().is_some() && service["id"].as_str().is_some());

    kill(
        Pid::from_raw(child.id().try_into().unwrap()),
        Signal::SIGINT,
    )
    .unwrap();
    stderr.read_to_string(&mut seen).unwrap();

    assert_eq!(child.wait().unwrap().code(), Some(0), "{seen}");
    case.assert_torn_down(&seen, 0);
}

#[test]
fn a_server_that_exits_fails_the_run() {
    let case = Case::new();
    fs::write(case.path("record/server-exits"), "").unwrap();
    let (mut child, mut stderr, mut seen) = case.start_waiting();

    fs::write(case.path("record/die"), "").unwrap();
    stderr.read_to_string(&mut seen).unwrap();

    assert_eq!(child.wait().unwrap().code(), Some(1), "{seen}");
    assert!(seen.contains("server exited unexpectedly"), "{seen}");
    assert_eq!(fs::read_dir(case.path("tmp")).unwrap().count(), 0);
}

#[test]
fn curl_runs_in_its_own_process_group() {
    let case = Case::new();

    let output = case.run(&["command", "true"]);

    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let groups = case.record("curl-groups");
    assert_ne!(groups, "");
    for line in groups.lines() {
        let (group, process) = line.split_once(' ').unwrap();
        assert_eq!(group, process, "curl shares a process group: {groups}");
    }
}

#[test]
fn curl_ignores_the_users_curlrc_and_proxies() {
    let case = Case::new();

    let output = case.run(&["command", "true"]);

    assert_eq!(output.status.code(), Some(0), "{output:?}");
    for call in case.record("curl-argv").lines() {
        assert!(call.starts_with("-q "), "{call}");
        assert!(call.contains("--noproxy *"), "{call}");
    }
}
