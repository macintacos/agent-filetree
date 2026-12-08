//! `xtask try tui` against stub `opencode` and `agent-filetree` binaries in a cleared environment.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::support::{stub, write};

const OPENCODE: &str = r#"if [ "$1" = --version ]; then
	echo "opencode v1.2.3"
	exit 0
fi
printf '%s\n' "$OPENCODE_CLI_CONFIG_CONTENT" >"$RECORD/config"
pwd -P >"$RECORD/cwd"
for arg in "$@"; do printf '%s\n' "$arg"; done >"$RECORD/argv"
"#;

/// Records where the forwarder ran cargo and with what, then runs the built xtask in its place.
const CARGO: &str = r#"pwd -P >"$RECORD/cargo-cwd"
for arg in "$@"; do printf '%s\n' "$arg"; done >"$RECORD/cargo-argv"
while [ "$1" != -- ]; do shift; done
shift
exec "$XTASK" "$@"
"#;

const SERVER_ARGS: [&str; 3] = ["--", "--server", "http://127.0.0.1:1"];

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

struct Case {
    tmp: tempfile::TempDir,
}

impl Case {
    /// A temp dir with stub `opencode` and `agent-filetree` in `bin/`, `work/` and `record/`.
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("bin");
        fs::create_dir(&bin).unwrap();
        stub(&bin, "opencode", OPENCODE);
        stub(&bin, "agent-filetree", "exit 0\n");
        for dir in ["work", "record"] {
            fs::create_dir(tmp.path().join(dir)).unwrap();
        }

        Self { tmp }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.tmp.path().join(name)
    }

    fn service_version(&self, version: &str) {
        write(
            self.tmp.path(),
            "state/opencode/service.json",
            &format!(r#"{{"version":"{version}"}}"#),
        );
    }

    fn remove_stub(&self, name: &str) {
        fs::remove_file(self.path("bin").join(name)).unwrap();
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_xtask"))
            .env_clear()
            .env("HOME", self.path("home"))
            .env("XDG_CONFIG_HOME", self.path("config"))
            .env("XDG_STATE_HOME", self.path("state"))
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.path("bin").display()),
            )
            .env("RECORD", self.path("record"))
            .current_dir(repo())
            .arg("try")
            .arg("--dir")
            .arg(self.path("work"))
            .arg("tui")
            .args(args)
            .output()
            .unwrap()
    }

    fn record(&self, name: &str) -> String {
        fs::read_to_string(self.path("record").join(name)).unwrap()
    }

    #[track_caller]
    fn assert_ran_opencode(&self, output: &Output, argv: &str) {
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        assert!(!self.path("home").exists() && !self.path("config").exists());
        self.assert_opencode_ran_in_work();
        assert_eq!(self.record("argv"), argv);
    }

    #[track_caller]
    fn assert_opencode_ran_in_work(&self) {
        let config: serde_json::Value = serde_json::from_str(&self.record("config")).unwrap();
        let reporter = repo().join("plugins/opencode/reporter");
        assert_eq!(config["plugins"], serde_json::json!([reporter]));
        assert_eq!(
            self.record("cwd").trim_end(),
            self.path("work").canonicalize().unwrap().to_str().unwrap()
        );
    }

    #[track_caller]
    fn assert_refused(&self, output: &Output, needle: &str) {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{stderr}");
        assert!(stderr.contains(needle), "{needle:?} missing from {stderr}");
        assert!(!self.path("home").exists() && !self.path("config").exists());
        assert!(!self.path("record/config").exists());
    }
}

#[test]
fn loads_reporter() {
    let case = Case::new();

    let output = case.run(&SERVER_ARGS);

    case.assert_ran_opencode(&output, "--server\nhttp://127.0.0.1:1\n");
}

#[test]
fn bare() {
    let case = Case::new();

    let output = case.run(&[]);

    case.assert_ran_opencode(&output, "");
}

#[test]
fn same_version() {
    let case = Case::new();
    case.service_version("1.2.3");

    let output = case.run(&SERVER_ARGS);

    case.assert_ran_opencode(&output, "--server\nhttp://127.0.0.1:1\n");
}

#[test]
fn version_mismatch() {
    let case = Case::new();
    case.service_version("0.0.0");

    let output = case.run(&SERVER_ARGS);

    case.assert_refused(&output, "differs from the shared service's v0.0.0");
}

#[test]
fn no_companion() {
    let case = Case::new();
    case.remove_stub("agent-filetree");

    let output = case.run(&SERVER_ARGS);

    case.assert_refused(&output, "mise run install");
}

#[test]
fn no_opencode() {
    let case = Case::new();
    case.remove_stub("opencode");

    let output = case.run(&SERVER_ARGS);

    case.assert_refused(&output, "opencode is not on PATH");
}

#[test]
fn runs_by_path_from_outside_the_repo() {
    let case = Case::new();
    stub(&case.path("bin"), "cargo", CARGO);

    let output = Command::new(repo().join(".mise/tasks/try"))
        .arg("tui")
        .env_clear()
        .current_dir(case.path("work"))
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", case.path("bin").display()),
        )
        .env("XDG_STATE_HOME", case.path("state"))
        .env("RECORD", case.path("record"))
        .env("XTASK", env!("CARGO_BIN_EXE_xtask"))
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(
        case.record("cargo-cwd").trim_end(),
        repo().to_str().unwrap()
    );
    let work = case.path("work").canonicalize().unwrap();
    assert_eq!(
        case.record("cargo-argv"),
        format!(
            "run\n-q\n--locked\n-p\nxtask\n--\ntry\n--dir\n{}\ntui\n",
            work.display()
        )
    );
    case.assert_opencode_ran_in_work();
}
