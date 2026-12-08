//! Opening the node under the cursor outside the companion: in the editor or a shell in a Rex
//! split below it, with the default app, or in Quick Look, and the `[editor]` config section.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io;
use std::num::NonZeroUsize;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::Deserialize;

use crate::config::Section;

/// `[editor]`: the program the edit key runs in a Rex split, as `<command> [+<line>] <file>`.
#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Editor {
    pub command: Program,
}

impl Section for Editor {
    const NAME: &'static str = "editor";
}

/// A program's name or path, never blank, passed as one argument and never split.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct Program(String);

impl Default for Program {
    fn default() -> Self {
        Self("nvim".to_owned())
    }
}

impl TryFrom<String> for Program {
    type Error = &'static str;

    fn try_from(name: String) -> Result<Self, Self::Error> {
        let name = name.trim();
        if name.is_empty() {
            return Err("the editor command can't be blank; set a program such as \"nvim\"");
        }

        Ok(Self(name.to_owned()))
    }
}

/// What to open, and how. Every path is absolute: an element starting with `+` or `-` would
/// reach the program as an option, or as an nvim command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    Edit {
        editor: Program,
        path: PathBuf,
        line: Option<NonZeroUsize>,
    },
    Shell {
        dir: PathBuf,
    },
    DefaultApp {
        path: PathBuf,
    },
    QuickLook {
        path: PathBuf,
    },
}

/// The operating system whose openers a launch uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    MacOs,
    Linux,
}

impl Os {
    /// macOS when built for it, otherwise `Linux`, whose `xdg-open` the other Unix desktops
    /// share.
    pub const HOST: Self = if cfg!(target_os = "macos") {
        Self::MacOs
    } else {
        Self::Linux
    };
}

/// Why a launch can't run here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unavailable {
    /// No companion block to split below: `REX_BLOCK` was unset.
    NotInRex,
    /// Quick Look exists only on macOS.
    NeedsMacOs,
}

impl fmt::Display for Unavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotInRex => "no Rex block to split below: REX_BLOCK is unset",
            Self::NeedsMacOs => "Quick Look needs macOS",
        })
    }
}

impl std::error::Error for Unavailable {}

/// What becomes of a launched program's stderr.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stderr {
    /// Kept, and logged when the program fails.
    Log,
    /// Discarded, because an opener hands it to the app it starts, which can outlive us.
    Discard,
}

/// A program and its arguments, run with no shell.
#[derive(Debug, PartialEq, Eq)]
pub struct Argv {
    pub program: &'static str,
    pub args: Vec<OsString>,
    pub stderr: Stderr,
}

/// `path` as one argv element.
fn path_arg(path: &Path) -> OsString {
    debug_assert!(
        path.is_absolute(),
        "launch paths come from the tree, which is absolute"
    );
    path.as_os_str().to_owned()
}

/// The argv that runs `launch`, splitting below the companion's Rex `block` where it needs one.
///
/// # Errors
///
/// [`Unavailable::NotInRex`] for a Rex split with no block, and [`Unavailable::NeedsMacOs`] for
/// Quick Look on Linux.
pub fn argv(launch: &Launch, block: Option<&OsStr>, os: Os) -> Result<Argv, Unavailable> {
    let rex_split = |tail: Vec<OsString>| {
        let block = block.ok_or(Unavailable::NotInRex)?;
        let mut args: Vec<OsString> = vec![
            "split".into(),
            "-b".into(),
            block.to_owned(),
            "--split".into(),
            "below".into(),
        ];
        args.extend(tail);

        Ok(Argv {
            program: "rex",
            args,
            stderr: Stderr::Log,
        })
    };

    match launch {
        Launch::Edit { editor, path, line } => {
            let mut tail = vec!["--".into(), editor.0.clone().into()];
            tail.extend(line.map(|line| format!("+{line}").into()));
            tail.push(path_arg(path));
            rex_split(tail)
        }
        Launch::Shell { dir } => rex_split(vec!["--cwd".into(), path_arg(dir)]),
        Launch::DefaultApp { path } => Ok(Argv {
            program: match os {
                Os::MacOs => "open",
                Os::Linux => "xdg-open",
            },
            args: vec![path_arg(path)],
            stderr: Stderr::Discard,
        }),
        Launch::QuickLook { path } => match os {
            Os::MacOs => Ok(Argv {
                program: "qlmanage",
                args: vec!["-p".into(), path_arg(path)],
                stderr: Stderr::Discard,
            }),
            Os::Linux => Err(Unavailable::NeedsMacOs),
        },
    }
}

/// Starts launches below the companion's own Rex block and hands focus back to a pane,
/// logging any that can't run.
#[derive(Debug)]
pub struct Launcher {
    block: Option<OsString>,
}

impl Launcher {
    #[must_use]
    pub fn new(block: Option<OsString>) -> Self {
        Self { block }
    }

    /// Starts `launch`, logging why when it can't.
    pub fn submit(&self, launch: &Launch) {
        match argv(launch, self.block.as_deref(), Os::HOST) {
            Ok(argv) => {
                if let Err(error) = spawn(argv) {
                    tracing::warn!(%error, ?launch, "launch failed to start");
                }
            }
            Err(why) => tracing::warn!(%why, ?launch, "can't launch here"),
        }
    }

    /// Asks Rex to focus `pane` and blocks until rex answers, logging rather than failing
    /// when it can't; does nothing outside Rex.
    pub fn focus(&self, pane: &str) {
        if self.block.is_none() {
            return;
        }
        match Command::new("rex").args(["block", "focus", pane]).output() {
            Ok(output) if output.status.success() => {}
            Ok(output) => tracing::warn!(
                status = %output.status,
                stderr = %String::from_utf8_lossy(&output.stderr).trim(),
                "rex block focus failed"
            ),
            Err(error) => tracing::warn!(%error, "rex block focus did not run"),
        }
    }
}

/// Starts `argv` in its own process group, with no stdin and its stdout discarded, so nothing
/// it prints lands on the TUI, and returns once it runs. Its stderr is kept only for
/// [`Stderr::Log`]; a detached thread reaps it and logs a failed exit with that stderr.
///
/// # Errors
///
/// When the program or its reaper thread can't start.
pub fn spawn(
    Argv {
        program,
        args,
        stderr,
    }: Argv,
) -> io::Result<()> {
    let child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(match stderr {
            Stderr::Log => Stdio::piped(),
            Stderr::Discard => Stdio::null(),
        })
        .process_group(0)
        .spawn()?;

    // ponytail: one unowned reaper per launch, since joining at quit would wait on an open
    // Quick Look; it ends with the child or the program. Own them in `Launcher` if one must stop.
    std::thread::Builder::new()
        .name(format!("reap {program}"))
        .spawn(move || match child.wait_with_output() {
            Ok(output) if !output.status.success() => tracing::warn!(
                program,
                status = %output.status,
                stderr = %String::from_utf8_lossy(&output.stderr).trim(),
                "launch failed"
            ),
            Ok(_) => {}
            Err(error) => tracing::warn!(program, %error, "launch not reaped"),
        })?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::assert_matches;

    use super::*;
    use crate::config::Config;

    fn block() -> &'static OsStr {
        OsStr::new("block:X")
    }

    fn args(words: &[&str]) -> Vec<OsString> {
        words.iter().map(OsString::from).collect()
    }

    fn nvim() -> Program {
        Program::default()
    }

    fn edit(path: &str, line: Option<usize>) -> Launch {
        Launch::Edit {
            editor: nvim(),
            path: path.into(),
            line: line.and_then(NonZeroUsize::new),
        }
    }

    fn error(text: &str) -> String {
        Config::new(text)
            .section::<Editor>()
            .unwrap_err()
            .to_string()
    }

    #[test]
    fn edit_splits_below_the_companion_at_the_line() {
        let argv = argv(&edit("/r/src/main.rs", Some(12)), Some(block()), Os::MacOs).unwrap();

        assert_eq!(argv.program, "rex");
        assert_eq!(argv.stderr, Stderr::Log);
        assert_eq!(
            argv.args,
            args(&[
                "split",
                "-b",
                "block:X",
                "--split",
                "below",
                "--",
                "nvim",
                "+12",
                "/r/src/main.rs"
            ])
        );
    }

    #[test]
    fn edit_without_a_line_passes_only_the_file() {
        let argv = argv(&edit("/r/src/main.rs", None), Some(block()), Os::MacOs).unwrap();

        assert_eq!(
            argv.args,
            args(&[
                "split",
                "-b",
                "block:X",
                "--split",
                "below",
                "--",
                "nvim",
                "/r/src/main.rs"
            ])
        );
    }

    #[test]
    fn edit_runs_a_custom_editor() {
        let editor = Config::new("[editor]\ncommand = \"/opt/My Editors/hx\"\n")
            .section::<Editor>()
            .unwrap();
        let launch = Launch::Edit {
            editor: editor.command,
            path: "/r/a.rs".into(),
            line: NonZeroUsize::new(3),
        };

        let argv = argv(&launch, Some(block()), Os::MacOs).unwrap();

        assert_eq!(
            argv.args,
            args(&[
                "split",
                "-b",
                "block:X",
                "--split",
                "below",
                "--",
                "/opt/My Editors/hx",
                "+3",
                "/r/a.rs"
            ])
        );
    }

    #[test]
    fn paths_with_spaces_and_unicode_stay_one_argument() {
        let path = PathBuf::from("/r/a b/ünï code.md");
        let launches = [
            edit("/r/a b/ünï code.md", Some(1)),
            Launch::Shell { dir: path.clone() },
            Launch::DefaultApp { path: path.clone() },
            Launch::QuickLook { path: path.clone() },
        ];

        for launch in launches {
            let argv = argv(&launch, Some(block()), Os::MacOs).unwrap();
            assert_eq!(
                argv.args.last(),
                Some(&path.clone().into_os_string()),
                "{launch:?}"
            );
        }
    }

    #[test]
    fn shell_splits_below_in_the_folder() {
        let argv = argv(
            &Launch::Shell {
                dir: "/r/src".into(),
            },
            Some(block()),
            Os::MacOs,
        )
        .unwrap();

        assert_eq!(argv.program, "rex");
        assert_eq!(argv.stderr, Stderr::Log);
        assert_eq!(
            argv.args,
            args(&[
                "split", "-b", "block:X", "--split", "below", "--cwd", "/r/src"
            ])
        );
    }

    #[test]
    fn default_app_uses_open_on_macos_and_xdg_open_on_linux() {
        let launch = Launch::DefaultApp {
            path: "/r/a.pdf".into(),
        };

        assert_eq!(
            argv(&launch, None, Os::MacOs),
            Ok(Argv {
                program: "open",
                args: args(&["/r/a.pdf"]),
                stderr: Stderr::Discard,
            })
        );
        assert_eq!(
            argv(&launch, None, Os::Linux),
            Ok(Argv {
                program: "xdg-open",
                args: args(&["/r/a.pdf"]),
                stderr: Stderr::Discard,
            })
        );
    }

    #[test]
    fn quick_look_runs_qlmanage_on_macos_only() {
        let launch = Launch::QuickLook {
            path: "/r/a.pdf".into(),
        };

        assert_eq!(
            argv(&launch, None, Os::MacOs),
            Ok(Argv {
                program: "qlmanage",
                args: args(&["-p", "/r/a.pdf"]),
                stderr: Stderr::Discard,
            })
        );
        assert_eq!(argv(&launch, None, Os::Linux), Err(Unavailable::NeedsMacOs));
    }

    #[test]
    fn rex_splits_need_the_companions_block() {
        let shell = Launch::Shell { dir: "/r".into() };
        let default_app = Launch::DefaultApp {
            path: "/r/a.pdf".into(),
        };

        assert_eq!(
            argv(&edit("/r/a.rs", None), None, Os::MacOs),
            Err(Unavailable::NotInRex)
        );
        assert_eq!(argv(&shell, None, Os::MacOs), Err(Unavailable::NotInRex));
        assert_matches!(argv(&default_app, None, Os::MacOs), Ok(_));
    }

    #[test]
    fn unavailable_names_what_is_missing() {
        assert!(Unavailable::NotInRex.to_string().contains("REX_BLOCK"));
        assert!(Unavailable::NeedsMacOs.to_string().contains("macOS"));
    }

    #[test]
    fn reads_the_editor() {
        assert_eq!(
            Config::new("[editor]\ncommand = \"hx\"\n")
                .section::<Editor>()
                .unwrap(),
            Editor {
                command: Program("hx".to_owned())
            }
        );
        let default = Config::new("").section::<Editor>().unwrap();
        assert_eq!(default, Editor::default());
        assert_eq!(default.command, Program("nvim".to_owned()));
    }

    #[test]
    fn trims_the_editor() {
        let editor = Config::new("[editor]\ncommand = \" hx \"\n")
            .section::<Editor>()
            .unwrap();

        assert_eq!(editor.command, Program("hx".to_owned()));
    }

    #[test]
    fn rejects_a_blank_editor() {
        for text in ["[editor]\ncommand = \"\"\n", "[editor]\ncommand = \"  \"\n"] {
            let error = error(text);
            assert!(error.contains("line 2"), "{error}");
            assert!(error.contains("can't be blank"), "{error}");
        }

        let error = error("[editor]\ncommand = 3\n");
        assert!(error.contains("line 2"), "{error}");
    }

    #[test]
    fn spawn_reports_a_program_that_cannot_start() {
        let error = spawn(Argv {
            program: "agent-filetree-no-such-program",
            args: vec![],
            stderr: Stderr::Log,
        })
        .unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }
}
