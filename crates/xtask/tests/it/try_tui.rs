//! `xtask try tui` against stub `opencode`, `claude` and `cargo` binaries in a cleared environment.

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
printf '%s\n' "$PATH" >"$RECORD/path"
"#;

/// Answers `cargo build` with `<tmp>/build/agent-filetree`; for anything else, records where the
/// forwarder ran cargo and with what, then runs the built xtask in its place.
fn cargo(tmp: &Path) -> String {
    format!(
        r#"if [ "$1" = build ]; then
	touch "$RECORD/cargo"
	echo '{{"reason":"compiler-artifact","target":{{"name":"agent-filetree"}},"executable":"{}/build/agent-filetree"}}'
	exit 0
fi
pwd -P >"$RECORD/cargo-cwd"
for arg in "$@"; do printf '%s\n' "$arg"; done >"$RECORD/cargo-argv"
while [ "$1" != -- ]; do shift; done
shift
exec "$XTASK" "$@"
"#,
        tmp.display()
    )
}

const CLAUDE: &str = r#"pwd -P >"$RECORD/cwd"
for arg in "$@"; do printf '%s\n' "$arg"; done >"$RECORD/argv"
printf '%s\n' "$PATH" >"$RECORD/path"
printf '%s\n' "${CLAUDE_CONFIG_DIR-unset}" >"$RECORD/claude-config-dir"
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
    /// A temp dir with stub `opencode` and `cargo` in `bin/`, `work/` and `record/`.
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("bin");
        fs::create_dir(&bin).unwrap();
        stub(&bin, "opencode", OPENCODE);
        stub(&bin, "cargo", &cargo(tmp.path()));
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
        self.run_try("tui", &[], args)
    }

    /// Runs `xtask try --dir work <subcommand> <args>` in a cleared environment plus `extra_env`.
    fn run_try(&self, subcommand: &str, extra_env: &[(&str, &str)], args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_xtask"))
            .env_clear()
            .envs(extra_env.iter().copied())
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
            .arg(subcommand)
            .args(args)
            .output()
            .unwrap()
    }

    /// `try <subcommand> -t claude <args>` with a stub `claude` in `bin/` and the caller's
    /// `extra_env` environment.
    fn run_claude(&self, subcommand: &str, extra_env: &[(&str, &str)], args: &[&str]) -> Output {
        stub(&self.path("bin"), "claude", CLAUDE);

        let target_and_args: Vec<&str> = ["-t", "claude"]
            .into_iter()
            .chain(args.iter().copied())
            .collect();
        self.run_try(subcommand, extra_env, &target_and_args)
    }

    fn record(&self, name: &str) -> String {
        fs::read_to_string(self.path("record").join(name)).unwrap()
    }

    #[track_caller]
    fn assert_build_first_on_path(&self) {
        let path = self.record("path");
        assert!(
            path.starts_with(&format!("{}:", self.path("build").display())),
            "{path}"
        );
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
        self.assert_build_first_on_path();
    }

    #[track_caller]
    fn assert_refused(&self, output: &Output, needle: &str) {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{stderr}");
        assert!(stderr.contains(needle), "{needle:?} missing from {stderr}");
        assert!(!self.path("home").exists() && !self.path("config").exists());
        assert!(!self.path("record/config").exists());
        assert!(!self.path("record/cargo").exists(), "built before refusing");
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
fn no_opencode() {
    let case = Case::new();
    case.remove_stub("opencode");

    let output = case.run(&SERVER_ARGS);

    case.assert_refused(&output, "opencode is not on PATH");
}

#[test]
fn runs_by_path_from_outside_the_repo() {
    let case = Case::new();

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

#[test]
fn claude_refuses_outside_rex_before_building() {
    let case = Case::new();

    let output = case.run_claude("tui", &[], &[]);

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("try tui: the companion needs a Rex pane"),
        "{stderr}"
    );
    assert!(!case.path("record/cargo").exists());
}

#[test]
fn claude_runs_in_the_callers_dir_with_the_plugin_and_build() {
    let case = Case::new();

    let output = case.run_claude(
        "tui",
        &[
            ("REX_BLOCK", "block:1"),
            ("CLAUDE_CONFIG_DIR", "/scratch/cc"),
        ],
        &["--resume", "s1"],
    );

    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(
        case.record("cwd").trim_end(),
        case.path("work").canonicalize().unwrap().to_str().unwrap()
    );
    assert_eq!(
        case.record("argv"),
        format!(
            "--plugin-dir\n{}\n--resume\ns1\n",
            repo().join("plugins/claude").display()
        )
    );
    case.assert_build_first_on_path();
    assert_eq!(case.record("claude-config-dir"), "/scratch/cc\n");
}

#[test]
fn only_tui_takes_the_claude_target() {
    for subcommand in ["sandbox", "turn"] {
        let case = Case::new();

        let output = case.run_claude(subcommand, &[("REX_BLOCK", "block:1")], &[]);

        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{stderr}");
        assert!(
            stderr.contains(&format!(
                "try {subcommand}: only try tui supports -t claude"
            )),
            "{stderr}"
        );
    }
}
