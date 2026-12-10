//! The user's diff pager: found as `git diff` finds it, and run over a diff with its time
//! and output bounded.

use std::io::{self, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;

use super::{cut_at_max, read_past_max};
use crate::git_status::GitRunner;

/// How long the user's diff pager may draw a diff before the built-in diff shows instead.
pub const PAGER_TIMEOUT: Duration = Duration::from_secs(5);

/// How often a draw checks its stop and its deadline.
const POLL: Duration = Duration::from_millis(20);

/// The pager `git diff` would run in `dir`: none when `pager.diff` is false, else
/// `git_pager`, the `GIT_PAGER` the companion started with (its `git` runs without it), else
/// a `pager.diff` command, else what `git var GIT_PAGER` prints (`core.pager`, `PAGER` or
/// git's default); `None` when that pager would show git's own output.
#[must_use]
pub fn find(dir: &Path, git: GitRunner, git_pager: Option<&str>) -> Option<String> {
    let read = |args: &[&str]| {
        git(dir, args)
            .ok()
            .map(|out| String::from_utf8_lossy(&out).trim_end().to_owned())
    };
    // `git config --get` exits 1 when the key is unset; `bool-or-str` prints every boolean
    // spelling, valueless included, as `true` or `false`.
    let pager_diff = read(&["config", "--type=bool-or-str", "--get", "pager.diff"]);
    let git_var = match git_pager {
        Some(_) => None,
        None => read(&["var", "GIT_PAGER"]),
    };

    choose(git_pager, pager_diff.as_deref(), git_var.as_deref()).map(str::to_owned)
}

/// [`find`]'s choice among the values it read; `pager_diff` is `true`, `false` or a command.
fn choose<'a>(
    git_pager: Option<&'a str>,
    pager_diff: Option<&'a str>,
    git_var: Option<&'a str>,
) -> Option<&'a str> {
    let diff_command = match pager_diff {
        Some("false") => return None,
        Some("true") | None => None,
        Some(command) => Some(command),
    };
    let command = git_pager.or(diff_command).or(git_var)?;

    let shows_git_output = matches!(program(command), "" | "cat" | "less" | "more");
    (!shows_git_output).then_some(command)
}

/// The program a shell command runs first, without its folder, past a leading `exec` and
/// `VAR=value` words.
// ponytail: splits on whitespace, so a quoted value holding a space (`LESS="-R -F" less`)
// names its second half; parse shell words if a pager's name ever reads wrong.
fn program(command: &str) -> &str {
    let word = command
        .split_whitespace()
        .find(|word| *word != "exec" && !is_assignment(word))
        .unwrap_or_default();
    word.rsplit('/').next().unwrap_or(word)
}

/// Whether a shell word sets a variable, such as `LESS=R`.
fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        name.starts_with(|c: char| c == '_' || c.is_ascii_alphabetic())
            && name.chars().all(|c| c == '_' || c.is_ascii_alphanumeric())
    })
}

/// A shell command that draws a diff, and where and for how long it may run.
#[derive(Debug, Clone)]
pub struct Pager {
    /// Run with `sh -c`, as git runs a pager, so `$(…)` and pipes work.
    pub command: String,
    /// Where it runs, so it reads that repo's config.
    pub dir: PathBuf,
    pub timeout: Duration,
    pub now: fn() -> Instant,
}

/// A pager's output; `truncated` when it passed [`super::MAX_BYTES`] and was cut after the
/// last line break within them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drawn {
    pub output: Vec<u8>,
    pub truncated: bool,
}

/// Why a pager drew nothing.
#[derive(Debug, thiserror::Error)]
pub enum PagerError {
    #[error("can't run {name}")]
    Io {
        name: String,
        #[source]
        source: io::Error,
    },
    #[error("{name} timed out")]
    TimedOut { name: String },
    #[error("{name} exited {code}")]
    Exited { name: String, code: i32 },
    #[error("{name} was killed")]
    Killed { name: String },
}

/// What the threads beside a draw report.
enum Report {
    Read(io::Result<Vec<u8>>),
    Exited(io::Result<ExitStatus>),
}

impl Pager {
    /// The program the command runs first, such as `delta`.
    #[must_use]
    pub fn name(&self) -> &str {
        program(&self.command)
    }

    /// Runs the pager over `diff`, with `COLUMNS` set to `width` (left as it is when 0),
    /// stderr discarded and no terminal to page on, keeping at most [`super::MAX_BYTES`] of
    /// its output; `Ok(None)` once `stop` returns true. Its process group is killed once it
    /// is stopped, times out or writes past the limit.
    ///
    /// # Errors
    ///
    /// When it can't start, times out, or exits non-zero or by a signal.
    pub fn draw(
        &self,
        diff: &[u8],
        width: u16,
        stop: &dyn Fn() -> bool,
    ) -> Result<Option<Drawn>, PagerError> {
        let name = || self.name().to_owned();
        let io_error = |source| PagerError::Io {
            name: name(),
            source,
        };

        let mut child = self.command(width).spawn().map_err(io_error)?;
        let process_group = Pid::from_raw(i32::try_from(child.id()).expect("a pid fits in i32"));
        let mut stdin = child.stdin.take().expect("stdin is piped");
        let stdout = child.stdout.take().expect("stdout is piped");
        let deadline = (self.now)() + self.timeout;

        // ponytail: a pager child that leaves the process group and keeps stdout open blocks
        // the read until it exits; read on a detached thread if one ever does.
        thread::scope(|scope| {
            let (reports, incoming) = mpsc::channel();
            // A pager that exits without reading all of it fails this write, which is fine.
            scope.spawn(move || {
                let _ = stdin.write_all(diff);
            });
            let read_reports = reports.clone();
            scope.spawn(move || {
                let _ = read_reports.send(Report::Read(read_past_max(stdout)));
            });
            scope.spawn(move || {
                let _ = reports.send(Report::Exited(child.wait()));
            });

            let (mut output, mut status) = (None, None);
            // Only while the pager is unreaped or a member still holds stdout open, when its
            // group id can't belong to another.
            let kill_if_running = |output: &Option<Drawn>, status: &Option<ExitStatus>| {
                if output.is_none() || status.is_none() {
                    let _ = killpg(process_group, Signal::SIGKILL);
                }
            };
            while output.is_none() || status.is_none() {
                if stop() {
                    kill_if_running(&output, &status);
                    return Ok(None);
                }
                if (self.now)() >= deadline {
                    kill_if_running(&output, &status);
                    return Err(PagerError::TimedOut { name: name() });
                }
                match incoming.recv_timeout(POLL) {
                    Ok(Report::Read(read)) => {
                        let mut bytes = read.map_err(io_error)?;
                        let truncated = cut_at_max(&mut bytes);
                        output = Some(Drawn {
                            output: bytes,
                            truncated,
                        });
                        if truncated {
                            kill_if_running(&output, &status);
                        }
                    }
                    Ok(Report::Exited(exited)) => status = Some(exited.map_err(io_error)?),
                    // Neither sender hangs up before it reports.
                    Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {}
                }
            }

            let (Some(drawn), Some(status)) = (output, status) else {
                unreachable!("the loop runs until both arrive");
            };
            match status.code() {
                _ if drawn.truncated || status.success() => Ok(Some(drawn)),
                Some(code) => Err(PagerError::Exited { name: name(), code }),
                None => Err(PagerError::Killed { name: name() }),
            }
        })
    }

    /// `sh -c` over the command in its own process group, with no inherited `GIT_*`
    /// variables.
    fn command(&self, width: u16) -> Command {
        let mut command = Command::new("sh");
        command.arg("-c").arg(&self.command);
        // A hook-exported GIT_DIR would point the pager at another repository.
        for (key, _) in std::env::vars_os() {
            if key.as_encoded_bytes().starts_with(b"GIT_") {
                command.env_remove(key);
            }
        }
        if width > 0 {
            command.env("COLUMNS", width.to_string());
        }

        command
            .current_dir(&self.dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            // ponytail: the group keeps the companion's controlling terminal, so a pager that
            // writes to /dev/tty reaches the screen past the SGR filter; run it in a session
            // of its own (setsid, from a helper subcommand while unsafe is forbidden) if one
            // ever does.
            .process_group(0);
        command
    }
}

#[cfg(test)]
mod tests {
    use std::assert_matches;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::preview::MAX_BYTES;

    fn pager(command: &str) -> Pager {
        Pager {
            command: command.to_owned(),
            dir: std::env::temp_dir(),
            timeout: Duration::from_secs(10),
            now: Instant::now,
        }
    }

    #[test]
    fn git_pager_outranks_git_config() {
        assert_eq!(
            choose(Some("delta"), Some("diff-so-fancy"), Some("bat")),
            Some("delta")
        );
    }

    #[test]
    fn pager_diff_outranks_the_core_pager() {
        assert_eq!(
            choose(None, Some("diff-so-fancy | less"), Some("delta")),
            Some("diff-so-fancy | less")
        );
        assert_eq!(choose(None, None, Some("delta")), Some("delta"));
    }

    #[test]
    fn a_boolean_pager_diff_turns_the_pager_on_or_off() {
        assert_eq!(choose(None, Some("true"), Some("delta")), Some("delta"));
        assert_eq!(choose(None, Some("false"), Some("delta")), None);
    }

    #[test]
    fn pager_diff_false_turns_off_even_git_pager() {
        assert_eq!(choose(Some("delta"), Some("false"), None), None);
    }

    #[test]
    fn a_pager_that_shows_gits_own_output_is_no_pager() {
        for plain in ["", "cat", "less", "less -FRX", "/usr/bin/more", "  less -R"] {
            assert_eq!(choose(None, None, Some(plain)), None, "{plain:?}");
            assert_eq!(choose(Some(plain), None, Some("delta")), None, "{plain:?}");
        }
    }

    #[test]
    fn names_the_pager_by_its_program() {
        for command in [
            "/opt/bin/delta --features=\"$(appearance)\"",
            "exec delta",
            "DELTA_PAGER=cat exec delta",
        ] {
            assert_eq!(pager(command).name(), "delta", "{command}");
        }
    }

    #[test]
    fn a_plain_pager_behind_variables_is_no_pager() {
        assert_eq!(choose(Some("LESS=R less"), None, None), None);
    }

    #[test]
    fn runs_through_the_shell_with_the_width_in_columns() {
        let drawn = pager("sed \"s/^/$COLUMNS:/\"")
            .draw(b"a\nb\n", 40, &|| false)
            .unwrap()
            .unwrap();

        assert_eq!(
            drawn,
            Drawn {
                output: b"40:a\n40:b\n".to_vec(),
                truncated: false
            }
        );
    }

    #[test]
    fn a_pager_past_its_timeout_is_killed_with_its_children() {
        let hanging = Pager {
            timeout: Duration::from_millis(100),
            // `; :` keeps sh from exec'ing sleep, so sleep is a child holding stdout open.
            ..pager("sleep 30; :")
        };
        let started = Instant::now();

        let error = hanging.draw(b"a\n", 40, &|| false).unwrap_err();

        assert_matches!(error, PagerError::TimedOut { .. });
        assert_eq!(error.to_string(), "sleep timed out");
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_pager_child_holding_output_past_its_exited_leader_is_killed() {
        let orphaning = Pager {
            timeout: Duration::from_millis(100),
            ..pager("sleep 30 &")
        };
        let started = Instant::now();

        let error = orphaning.draw(b"a\n", 40, &|| false).unwrap_err();

        assert_matches!(error, PagerError::TimedOut { .. });
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_failing_pager_names_itself_and_its_exit() {
        let error = pager("false").draw(b"a\n", 40, &|| false).unwrap_err();

        assert_eq!(error.to_string(), "false exited 1");
    }

    #[test]
    fn output_past_max_bytes_is_cut_at_a_line_and_the_pager_stopped() {
        let drawn = pager("yes abcdefghi")
            .draw(b"a\n", 40, &|| false)
            .unwrap()
            .unwrap();

        assert!(drawn.truncated);
        assert!(drawn.output.len() <= MAX_BYTES);
        assert!(drawn.output.ends_with(b"abcdefghi\n"));
    }

    #[test]
    fn a_pager_that_leaves_its_input_unread_still_finishes() {
        let diff = vec![b'x'; MAX_BYTES];

        let drawn = pager("printf ok")
            .draw(&diff, 40, &|| false)
            .unwrap()
            .unwrap();

        assert_eq!(drawn.output, b"ok");
    }

    #[test]
    fn a_stopped_draw_returns_none() {
        assert_eq!(
            pager("sleep 30; :").draw(b"a\n", 40, &|| true).unwrap(),
            None
        );
    }
}
