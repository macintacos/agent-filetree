use std::cell::RefCell;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output, Stdio};

use agent_filetree::setup::{self, Env, Terminal};
use agent_filetree::version::Version;
use tempfile::TempDir;

mod claude;
mod opencode;

const VERSION_CHECK: &str = "agent-filetree -V";

/// A machine to run `setup` on: `bin` is its whole `PATH`, `config` its `OpenCode` folder and
/// `claude` its Claude Code folder.
struct Machine {
    temp: TempDir,
    exe: PathBuf,
    /// What `agent-filetree -V` prints.
    version_output: String,
    /// How `git ls-remote` exits, and its stderr.
    git: (i32, &'static str),
    claude: RefCell<claude::Claude>,
}

/// What one run of `setup` did.
struct Ran {
    result: anyhow::Result<()>,
    screen: String,
    commands: Vec<String>,
}

impl Ran {
    #[track_caller]
    fn error(&self) -> String {
        format!("{:#}", self.result.as_ref().unwrap_err())
    }

    fn questions(&self) -> usize {
        self.screen.matches("[Y/n]").count() + self.screen.matches("[y/N]").count()
    }
}

impl Machine {
    /// `agent-filetree` 0.1.0 is installed and released, beside `programs`.
    fn with(programs: &[&str]) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let machine = Self {
            exe: temp.path().join("bin/agent-filetree"),
            temp,
            version_output: "agent-filetree 0.1.0\n".into(),
            git: (0, ""),
            claude: RefCell::default(),
        };
        for program in ["agent-filetree"].iter().chain(programs) {
            executable(&machine.path("bin").join(program));
        }

        machine
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.temp.path().join(relative)
    }

    fn config(&self, name: &str) -> PathBuf {
        self.path("config").join(name)
    }

    fn write_config(&self, name: &str, text: &str) {
        fs::create_dir_all(self.path("config")).unwrap();
        fs::write(self.config(name), text).unwrap();
    }

    fn read_config(&self, name: &str) -> String {
        fs::read_to_string(self.config(name)).unwrap()
    }

    fn env(&self) -> Env {
        Env {
            version: Version {
                number: "0.1.0",
                ..Version::default()
            },
            exe: self.exe.clone(),
            path: Some(self.path("bin").into()),
            opencode_config: Some(self.path("config")),
            claude_config: Some(self.path("claude")),
            started_by_shim: false,
        }
    }

    fn setup(&self, answers: &str) -> Ran {
        self.setup_in(&self.env(), answers)
    }

    fn setup_in(&self, env: &Env, answers: &str) -> Ran {
        let commands = RefCell::new(Vec::new());
        let command = |program: &str, args: &[&str]| {
            commands
                .borrow_mut()
                .push(format!("{program} {}", args.join(" ")));
            match program {
                "agent-filetree" => Ok(output(0, &self.version_output, "")),
                "git" => Ok(output(self.git.0, "", self.git.1)),
                "claude" => Ok(self.claude.borrow_mut().run(args, &self.path("claude"))),
                _ => Err(io::Error::other(format!("{program} was run"))),
            }
        };
        let mut screen = Vec::new();

        let result = setup::run(
            env,
            &command,
            &mut Terminal {
                input: &mut answers.as_bytes(),
                output: &mut screen,
            },
        );

        Ran {
            result,
            screen: String::from_utf8(screen).unwrap(),
            commands: commands.into_inner(),
        }
    }
}

fn executable(file: &Path) {
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, "").unwrap();
    fs::set_permissions(file, fs::Permissions::from_mode(0o755)).unwrap();
}

fn output(code: i32, stdout: &str, stderr: &str) -> Output {
    Output {
        status: ExitStatus::from_raw(code << 8),
        stdout: stdout.into(),
        stderr: stderr.into(),
    }
}

#[test]
fn stops_when_agent_filetree_is_not_on_path() {
    let mut machine = Machine::with(&["opencode"]);
    machine.exe = machine.path("elsewhere/agent-filetree");
    fs::remove_file(machine.path("bin/agent-filetree")).unwrap();

    let ran = machine.setup("\n\n");

    let folder = machine.path("elsewhere");
    assert!(ran.error().contains(folder.to_str().unwrap()));
    assert!(ran.commands.is_empty(), "{:?}", ran.commands);
    assert!(!machine.path("config").exists());
}

#[test]
fn passes_over_a_file_on_path_that_is_not_executable() {
    let machine = Machine::with(&["opencode"]);
    fs::set_permissions(
        machine.path("bin/agent-filetree"),
        fs::Permissions::from_mode(0o644),
    )
    .unwrap();

    let ran = machine.setup("\n\n");

    assert!(ran.result.is_err());
    assert!(ran.commands.is_empty(), "{:?}", ran.commands);
}

#[test]
fn stops_when_path_finds_a_mise_shim() {
    let mut machine = Machine::with(&["opencode"]);
    machine.exe = machine.path("installs/0.1.0/agent-filetree");
    executable(&machine.exe);
    executable(&machine.path("mise/mise"));
    fs::remove_file(machine.path("bin/agent-filetree")).unwrap();
    symlink(
        machine.path("mise/mise"),
        machine.path("bin/agent-filetree"),
    )
    .unwrap();

    let ran = machine.setup("\n\n");

    let error = ran.error();
    assert!(error.contains("shim"), "{error}");
    assert!(error.contains(machine.path("installs/0.1.0").to_str().unwrap()));
    assert!(ran.commands.iter().all(|command| command == VERSION_CHECK));
    assert!(!machine.path("config").exists());
}

/// The `PATH` with the binary's folder first and a folder of mise shims behind it.
fn path_with_shims_behind(machine: &Machine) -> OsString {
    executable(&machine.path("mise/mise"));
    fs::create_dir(machine.path("shims")).unwrap();
    symlink(
        machine.path("mise/mise"),
        machine.path("shims/agent-filetree"),
    )
    .unwrap();

    std::env::join_paths([machine.path("bin"), machine.path("shims")]).unwrap()
}

#[test]
fn stops_when_started_through_a_mise_shim() {
    let machine = Machine::with(&["opencode"]);
    let env = Env {
        path: Some(path_with_shims_behind(&machine)),
        started_by_shim: true,
        ..machine.env()
    };

    let ran = machine.setup_in(&env, "\n\n");

    let error = ran.error();
    let folder = format!("\n  {}\n", machine.path("bin").display());
    assert!(error.contains(&folder), "{error}");
    assert!(
        error.contains("env -u __MISE_SHIM agent-filetree setup"),
        "{error}"
    );
    assert!(ran.commands.iter().all(|command| command == VERSION_CHECK));
    assert!(!machine.path("config").exists());
}

#[test]
fn carries_on_from_a_shim_when_path_holds_none() {
    let machine = Machine::with(&["opencode"]);
    let env = Env {
        started_by_shim: true,
        ..machine.env()
    };

    machine.setup_in(&env, "\n\n").result.unwrap();
}

#[test]
fn carries_on_when_the_shell_finds_the_binary_before_the_shim() {
    let machine = Machine::with(&["opencode"]);
    let env = Env {
        path: Some(path_with_shims_behind(&machine)),
        ..machine.env()
    };

    machine.setup_in(&env, "\n\n").result.unwrap();
}

#[test]
fn a_build_past_its_release_installs_that_releases_plugins() {
    let mut machine = Machine::with(&["opencode"]);
    let version = Version {
        number: "0.1.0",
        commit: Some("4f2a91c7d03be58a6c1f9e2457b80d3ac6e91f52"),
        described: Some("v0.1.0-3-g4f2a91c"),
    };
    machine.version_output = "agent-filetree 0.1.0-4f2a91c\n".into();
    let env = Env {
        version,
        ..machine.env()
    };

    let ran = machine.setup_in(&env, "\n\n");

    ran.result.unwrap();
    assert!(
        ran.screen.starts_with("agent-filetree 0.1.0-4f2a91c\n"),
        "{}",
        ran.screen
    );
    assert!(machine.read_config("cli.json").contains("#v0.1.0::"));
}

#[test]
fn stops_when_path_finds_another_version() {
    let mut machine = Machine::with(&["opencode"]);
    machine.version_output = "agent-filetree 0.0.9\n".into();
    machine.exe = machine.path("elsewhere/agent-filetree");

    let ran = machine.setup("\n\n");

    let error = ran.error();
    assert!(error.contains(machine.path("bin/agent-filetree").to_str().unwrap()));
    assert!(error.contains("0.0.9"), "{error}");
    assert!(error.contains(machine.path("elsewhere").to_str().unwrap()));
    assert_eq!(ran.commands, [VERSION_CHECK]);
    assert!(!machine.path("config").exists());
}

#[test]
fn names_the_latest_folder_when_it_holds_the_running_binary() {
    let mut machine = Machine::with(&["opencode"]);
    machine.exe = machine.path("installs/0.1.0/agent-filetree");
    executable(&machine.exe);
    symlink("0.1.0", machine.path("installs/latest")).unwrap();
    fs::remove_file(machine.path("bin/agent-filetree")).unwrap();

    let error = machine.setup("").error();

    assert!(error.contains(machine.path("installs/latest").to_str().unwrap()));
}

#[test]
fn names_the_binarys_own_folder_when_latest_is_another_version() {
    let mut machine = Machine::with(&["opencode"]);
    machine.exe = machine.path("installs/0.1.0/agent-filetree");
    executable(&machine.exe);
    executable(&machine.path("installs/0.2.0/agent-filetree"));
    symlink("0.2.0", machine.path("installs/latest")).unwrap();
    fs::remove_file(machine.path("bin/agent-filetree")).unwrap();

    let error = machine.setup("").error();

    assert!(error.contains(machine.path("installs/0.1.0").to_str().unwrap()));
}

#[test]
fn stops_when_the_version_is_not_released() {
    let mut machine = Machine::with(&["opencode"]);
    machine.git = (2, "");

    let ran = machine.setup("\n\n");

    let error = ran.error();
    assert!(error.contains("v0.1.0 isn't released"), "{error}");
    assert_eq!(
        ran.commands,
        [
            VERSION_CHECK,
            "git ls-remote --exit-code https://github.com/macintacos/agent-filetree.git refs/tags/v0.1.0",
        ]
    );
    assert!(!machine.path("config").exists());
}

#[test]
fn shows_what_git_said_when_github_cannot_be_reached() {
    let mut machine = Machine::with(&["opencode"]);
    machine.git = (128, "fatal: could not resolve host\n");

    let ran = machine.setup("\n\n");

    let error = ran.error();
    assert!(error.contains("fatal: could not resolve host"), "{error}");
    assert!(!error.contains("isn't released"), "{error}");
    assert!(!machine.path("config").exists());
}

#[test]
fn stops_when_there_is_no_agent_to_set_up() {
    let ran = Machine::with(&["rex"]).setup("\n\n");

    let error = ran.error();
    assert!(
        error.contains("opencode") && error.contains("claude"),
        "{error}"
    );
}

#[test]
fn warns_without_rex_and_carries_on() {
    let without_rex = Machine::with(&["opencode"]).setup("\n\n");
    let with_rex = Machine::with(&["opencode", "rex"]).setup("\n\n");

    without_rex.result.unwrap();
    with_rex.result.unwrap();
    assert!(without_rex.screen.contains("only inside Rex"));
    assert!(!with_rex.screen.contains("only inside Rex"));
}

#[test]
fn asks_again_until_the_answer_is_yes_or_no() {
    let machine = Machine::with(&["opencode"]);

    let ran = machine.setup("maybe\nNO\n");

    ran.result.as_ref().unwrap();
    assert_eq!(ran.questions(), 2, "{}", ran.screen);
    assert!(!machine.path("config").exists());
}

#[test]
fn input_that_ends_early_changes_nothing() {
    let machine = Machine::with(&["opencode"]);

    let ran = machine.setup("y\n");

    assert!(ran.error().contains("nothing changed"));
    assert!(!machine.path("config").exists());
}

#[test]
fn setup_refuses_to_run_without_a_terminal() {
    let output = Command::new(env!("CARGO_BIN_EXE_agent-filetree"))
        .arg("setup")
        .env_clear()
        .stdin(Stdio::null())
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.starts_with("agent-filetree setup: "), "{stderr}");
    assert!(stderr.contains("run it in a terminal"), "{stderr}");
}
