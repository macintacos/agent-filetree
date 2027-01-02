//! Opening a file or folder outside the companion: in the editor, floating over the
//! Rex window, in a shell in a Rex split below, with the default app, or in Quick Look. Also
//! opening a link, and the `[editor]` config section.

use std::ffi::OsString;
use std::fmt;
use std::io;
use std::num::NonZeroUsize;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::Deserialize;

use crate::config::Section;
use crate::rex::{Float, OwnBlock};
use crate::shell::split_words;

/// `[editor]`: the program the edit key runs in a floating pane, as `<command> [+<line>] <file>`;
/// `nvim` when nothing names one.
#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Editor {
    command: Option<Program>,
}

impl Editor {
    /// This one, or the one in `from_env`, the value of `$EDITOR`, when the config names none. Logs a
    /// value that can't be split into words, which names none either.
    #[must_use]
    pub fn or_from_env(self, from_env: Option<&str>) -> Self {
        if self.command.is_some() {
            return self;
        }
        let Some(words) = split_words(from_env.unwrap_or_default()) else {
            tracing::warn!("can't split $EDITOR into words, so the editor is nvim");
            return self;
        };

        Self {
            command: (!words.is_empty()).then_some(Program(words)),
        }
    }
}

impl Section for Editor {
    const NAME: &'static str = "editor";
}

/// A program's name or path, never blank, then its arguments. One read from the config is a name
/// alone, never split.
#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
struct Program(Vec<String>);

impl TryFrom<String> for Program {
    type Error = &'static str;

    fn try_from(name: String) -> Result<Self, Self::Error> {
        let name = name.trim();
        if name.is_empty() {
            return Err("the editor command can't be blank; set a program such as \"nvim\"");
        }

        Ok(Self(vec![name.to_owned()]))
    }
}

/// The floating pane that runs `editor` on `path`, at `line`, in `directory`. The path is
/// absolute: one starting with `+` or `-` would reach the program as an option, or as an nvim
/// command. `None` when the path is not UTF-8, which Rex's API can't carry.
#[must_use]
pub fn editor_float(
    editor: &Editor,
    path: &Path,
    line: Option<NonZeroUsize>,
    directory: &Path,
) -> Option<Float> {
    let mut command = match &editor.command {
        Some(Program(words)) => words.clone(),
        None => vec!["nvim".to_owned()],
    };
    command.extend(line.map(|line| format!("+{line}")));
    command.push(path.to_str()?.to_owned());

    Some(Float {
        label: path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_str()?
            .to_owned(),
        command,
        directory: directory.to_owned(),
    })
}

/// What to open, and how. Every path is absolute and every link starts with its scheme, so none
/// reaches a program as an option.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    Shell { dir: PathBuf },
    DefaultApp { path: PathBuf },
    QuickLook { path: PathBuf },
    Link { url: String },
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
    /// No companion block to split below: `REX_BLOCK` was unset or empty.
    NotInRex,
    /// Quick Look exists only on macOS.
    NeedsMacOs,
}

impl fmt::Display for Unavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotInRex => "no Rex block to split below: REX_BLOCK is unset or empty",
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

/// The program that opens a file or a link in its default app.
fn opener(os: Os) -> &'static str {
    match os {
        Os::MacOs => "open",
        Os::Linux => "xdg-open",
    }
}

/// The argv that runs `launch`, splitting below the companion's Rex `block` where it needs one.
///
/// # Errors
///
/// [`Unavailable::NotInRex`] for a Rex split with no block, and [`Unavailable::NeedsMacOs`] for
/// Quick Look on Linux.
pub fn argv(launch: &Launch, block: Option<&OwnBlock>, os: Os) -> Result<Argv, Unavailable> {
    let rex_split = |tail: Vec<OsString>| {
        let block = block.ok_or(Unavailable::NotInRex)?;
        let mut args: Vec<OsString> = vec![
            "split".into(),
            "-b".into(),
            block.as_os_str().to_owned(),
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
        Launch::Shell { dir } => rex_split(vec!["--cwd".into(), path_arg(dir)]),
        Launch::DefaultApp { path } => Ok(Argv {
            program: opener(os),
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
        // On the device the pane is used on, which may not be this one.
        Launch::Link { url } if block.is_some() => Ok(Argv {
            program: "rex",
            args: vec!["open".into(), url.into()],
            stderr: Stderr::Log,
        }),
        Launch::Link { url } => Ok(Argv {
            program: opener(os),
            args: vec![url.into()],
            stderr: Stderr::Discard,
        }),
    }
}

/// Starts launches below the companion's own Rex block, logging any that can't run.
#[derive(Debug)]
pub struct Launcher {
    block: Option<OwnBlock>,
}

impl Launcher {
    #[must_use]
    pub fn new(block: Option<OwnBlock>) -> Self {
        Self { block }
    }

    /// Starts `launch`, logging why when it can't.
    pub fn submit(&self, launch: &Launch) {
        match argv(launch, self.block.as_ref(), Os::HOST) {
            Ok(argv) => {
                if let Err(error) = spawn(argv) {
                    tracing::warn!(%error, ?launch, "launch failed to start");
                }
            }
            Err(why) => tracing::warn!(%why, ?launch, "can't launch here"),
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
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    use super::*;
    use crate::config::Config;

    fn block() -> OwnBlock {
        OwnBlock::new(Some("block:X".into())).unwrap()
    }

    fn args(words: &[&str]) -> Vec<OsString> {
        words.iter().map(OsString::from).collect()
    }

    fn error(text: &str) -> String {
        Config::new(text)
            .section::<Editor>()
            .unwrap_err()
            .to_string()
    }

    #[test]
    fn the_editor_floats_on_the_file_at_the_line_in_the_projects_folder() {
        let editor = Config::new("[editor]\ncommand = \"/opt/My Editors/hx\"\n")
            .section::<Editor>()
            .unwrap();
        let path = Path::new("/r/a b/ünï code.md");

        for (line, command) in [
            (
                Some(12),
                vec!["/opt/My Editors/hx", "+12", "/r/a b/ünï code.md"],
            ),
            (None, vec!["/opt/My Editors/hx", "/r/a b/ünï code.md"]),
        ] {
            let line = line.and_then(NonZeroUsize::new);
            assert_eq!(
                editor_float(&editor, path, line, Path::new("/r")),
                Some(Float {
                    label: "ünï code.md".into(),
                    command: command.into_iter().map(str::to_owned).collect(),
                    directory: "/r".into(),
                })
            );
        }
    }

    #[test]
    fn a_path_rex_cannot_carry_opens_no_editor() {
        let path = Path::new(OsStr::from_bytes(b"/r/\xff.rs"));

        assert_eq!(
            editor_float(&Editor::default(), path, None, Path::new("/r")),
            None
        );
    }

    #[test]
    fn paths_with_spaces_and_unicode_stay_one_argument() {
        let path = PathBuf::from("/r/a b/ünï code.md");
        let launches = [
            Launch::Shell { dir: path.clone() },
            Launch::DefaultApp { path: path.clone() },
            Launch::QuickLook { path: path.clone() },
        ];

        for launch in launches {
            let argv = argv(&launch, Some(&block()), Os::MacOs).unwrap();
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
            Some(&block()),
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
    fn a_link_opens_through_rex_on_the_users_device_and_outside_it_on_this_one() {
        let url = "https://example.com/commit/4f2a91c";
        let launch = Launch::Link { url: url.into() };

        for (block, os, program, expected) in [
            (Some(block()), Os::MacOs, "rex", &["open", url][..]),
            (Some(block()), Os::Linux, "rex", &["open", url]),
            (None, Os::MacOs, "open", &[url]),
            (None, Os::Linux, "xdg-open", &[url]),
        ] {
            let argv = argv(&launch, block.as_ref(), os).unwrap();
            assert_eq!((argv.program, argv.args), (program, args(expected)));
        }
    }

    #[test]
    fn rex_splits_need_the_companions_block() {
        let shell = Launch::Shell { dir: "/r".into() };
        let default_app = Launch::DefaultApp {
            path: "/r/a.pdf".into(),
        };

        assert_eq!(argv(&shell, None, Os::MacOs), Err(Unavailable::NotInRex));
        assert_matches!(argv(&default_app, None, Os::MacOs), Ok(_));
    }

    #[test]
    fn unavailable_names_what_is_missing() {
        assert!(Unavailable::NotInRex.to_string().contains("REX_BLOCK"));
        assert!(Unavailable::NeedsMacOs.to_string().contains("macOS"));
    }

    /// What `editor` runs before the path of a file.
    fn runs(editor: &Editor) -> Vec<String> {
        let float = editor_float(editor, Path::new("/r/a"), None, Path::new("/r")).unwrap();
        let (path, command) = float.command.split_last().unwrap();
        assert_eq!(path, "/r/a");

        command.to_vec()
    }

    #[test]
    fn the_editor_is_the_configs_or_else_the_environments_or_else_nvim() {
        for (config, from_env, expected) in [
            ("command = \" hx \"", Some("vim"), &["hx"][..]),
            ("command = \"My Editor\"", None, &["My Editor"]),
            ("", Some("vim"), &["vim"]),
            ("", Some("emacs -nw"), &["emacs", "-nw"]),
            (
                "",
                Some("'/opt/My Editors/hx' --log \"a b\""),
                &["/opt/My Editors/hx", "--log", "a b"],
            ),
            ("", Some("FOO=1 vim"), &["FOO=1", "vim"]),
            ("", Some("vim 'left open"), &["nvim"]),
            ("", Some("  "), &["nvim"]),
            ("", None, &["nvim"]),
        ] {
            let editor = Config::new(&format!("[editor]\n{config}\n"))
                .section::<Editor>()
                .unwrap()
                .or_from_env(from_env);

            assert_eq!(runs(&editor), expected, "{config:?} {from_env:?}");
        }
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
