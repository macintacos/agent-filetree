//! Content search: runs `rg`, else `git grep`, else `grep` over a folder on a background
//! thread, passing the query only as an argument, and keeps the first [`LIMIT`] hits.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io::{BufRead, BufReader, Read};
use std::num::NonZeroUsize;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::search::{Syntax, ignores_case};
use crate::tree::{CancelToken, HEAVY_DIRS};

/// The most hits one search keeps.
pub const LIMIT: usize = 200;

/// The most characters a snippet keeps.
const SNIPPET_CHARS: usize = 240;

/// How often a running search checks whether it should stop, and how long its tool must pause
/// before the hits so far are sent.
const POLL: Duration = Duration::from_millis(20);

/// The program that ran a search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Rg,
    GitGrep,
    Grep,
}

impl Tool {
    fn program(self) -> &'static str {
        match self {
            Tool::Rg => "rg",
            Tool::GitGrep => "git",
            Tool::Grep => "grep",
        }
    }
}

impl fmt::Display for Tool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Tool::Rg => "rg",
            Tool::GitGrep => "git grep",
            Tool::Grep => "grep",
        })
    }
}

/// Why a search found no hits to show.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum GrepError {
    #[error("no search tool found: install rg, git or grep")]
    NoTool,
    #[error("search folder {} no longer exists", snippet(.0.as_os_str().as_bytes()))]
    MissingFolder(PathBuf),
    /// `message` is the tool's first stderr line, or why it could not start.
    #[error("{tool}: {message}")]
    Failed { tool: Tool, message: String },
    /// The tool failed without writing to stderr.
    #[error("{tool} {status}")]
    Exited { tool: Tool, status: ExitStatus },
}

/// A request to search the files under `root` for `query`.
#[derive(Clone, Debug)]
pub struct GrepJob {
    /// Tags every [`Grepped`] this job sends.
    pub generation: u64,
    pub root: PathBuf,
    pub query: String,
    pub syntax: Syntax,
    pub cancel: CancelToken,
}

/// One matching line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub path: PathBuf,
    pub line: NonZeroUsize,
    /// The line's text, free of control characters.
    pub snippet: String,
}

/// The hits a finished search found; `more` is set when it stopped at [`LIMIT`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hits {
    pub tool: Tool,
    pub hits: Vec<Hit>,
    pub more: bool,
}

/// How far a search has got.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    /// Every hit so far; a later message can hold fewer, from the next tool.
    Searching(Vec<Hit>),
    Done(Result<Hits, GrepError>),
}

/// How far one job has got; its last message is [`Progress::Done`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grepped {
    pub generation: u64,
    pub progress: Progress,
}

/// Searches `job.root` with the first tool found on `search_path`; `None` once `stop()` is
/// true. While the search runs, `found` receives every hit so far whenever the tool pauses
/// with new ones; a later call can hold fewer, from the next tool.
///
/// # Errors
///
/// `Some(Err)` holds [`GrepError::MissingFolder`] when `job.root` is not a folder,
/// [`GrepError::NoTool`] when no tool is installed, and otherwise the tool's
/// [`GrepError::Failed`] or [`GrepError::Exited`].
pub fn run(
    job: &GrepJob,
    search_path: &OsStr,
    stop: &dyn Fn() -> bool,
    found: &mut dyn FnMut(Vec<Hit>),
) -> Option<Result<Hits, GrepError>> {
    if !job.root.is_dir() {
        return Some(Err(GrepError::MissingFolder(job.root.clone())));
    }

    for tool in [Tool::Rg, Tool::GitGrep, Tool::Grep] {
        match search(tool, job, search_path, stop, found) {
            Attempt::Unavailable => {}
            Attempt::Stopped => return None,
            Attempt::Done(outcome) => return Some(outcome),
        }
    }

    Some(Err(GrepError::NoTool))
}

/// How one tool's attempt at a search ended.
#[derive(Debug, PartialEq, Eq)]
enum Attempt {
    /// The tool is not installed, or `git` exited 128 (no repository, or another fatal
    /// error): try the next.
    Unavailable,
    Stopped,
    Done(Result<Hits, GrepError>),
}

/// Runs `tool` over `job.root`, reading at most [`LIMIT`] hits and killing it once it has
/// more or `stop()` is true; `found` is [`run`]'s.
fn search(
    tool: Tool,
    job: &GrepJob,
    search_path: &OsStr,
    stop: &dyn Fn() -> bool,
    found: &mut dyn FnMut(Vec<Hit>),
) -> Attempt {
    let mut child = match command(tool, search_path)
        .args(argv(tool, &job.query, job.syntax))
        .current_dir(&job.root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Attempt::Unavailable,
        Err(error) => {
            return Attempt::Done(Err(GrepError::Failed {
                tool,
                message: error.to_string(),
            }));
        }
    };
    let stdout = child.stdout.take().expect("stdout is piped");
    let stderr = child.stderr.take().expect("stderr is piped");

    thread::scope(|scope| {
        let (records, incoming) = mpsc::channel();
        scope.spawn(move || {
            for record in BufReader::new(stdout).split(b'\n') {
                let Ok(record) = record else { return };
                if records.send(record).is_err() {
                    return;
                }
            }
        });
        let stderr_reader = scope.spawn(move || {
            let mut errors = Vec::new();
            let _ = BufReader::new(stderr).read_to_end(&mut errors);
            errors
        });

        let mut hits = Vec::new();
        let mut sent_count = 0;
        let more = loop {
            if stop() {
                kill(&mut child);
                return Attempt::Stopped;
            }
            match incoming.recv_timeout(POLL) {
                Ok(record) => {
                    let Some(hit) = parse(&job.root, &record) else {
                        continue;
                    };
                    if hits.len() == LIMIT {
                        kill(&mut child);
                        break true;
                    }
                    hits.push(hit);
                }
                // ponytail: a tool that never pauses for POLL shows its hits only when it ends or
                // reaches LIMIT; flush on a clock, as `search::walk` does, if that is ever slow.
                Err(RecvTimeoutError::Timeout) => {
                    if hits.len() > sent_count {
                        sent_count = hits.len();
                        found(hits.clone());
                    }
                }
                Err(RecvTimeoutError::Disconnected) => break false,
            }
        };

        let status = child.wait();
        let errors = stderr_reader.join().unwrap_or_default();
        let hits = Hits { tool, hits, more };
        match status {
            Ok(status) => outcome(status, hits, &errors),
            Err(error) => Attempt::Done(Err(GrepError::Failed {
                tool,
                message: error.to_string(),
            })),
        }
    })
}

/// What `hits.tool`'s exit means for a search that read `hits` and wrote `errors` to
/// stderr.
fn outcome(status: ExitStatus, hits: Hits, errors: &[u8]) -> Attempt {
    let tool = hits.tool;
    let first_error = String::from_utf8_lossy(errors)
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|line| snippet(line.as_bytes()));

    if tool == Tool::GitGrep && status.code() == Some(128) && !hits.more {
        return Attempt::Unavailable;
    }

    let succeeded = hits.more
        || match (status.code(), &first_error) {
            // Exit 2 with a blank stderr means only unreadable files, which -s and
            // --no-messages keep quiet.
            (Some(0 | 1), _) | (Some(2), None) => true,
            (Some(2), Some(_)) => !hits.hits.is_empty(),
            _ => false,
        };

    Attempt::Done(match (succeeded, first_error) {
        (true, _) => Ok(hits),
        (false, Some(message)) => Err(GrepError::Failed { tool, message }),
        (false, None) => Err(GrepError::Exited { tool, status }),
    })
}

/// The program for `tool`, found on `search_path` and stripped of the variables that would
/// change what it searches or prints.
fn command(tool: Tool, search_path: &OsStr) -> Command {
    let mut command = Command::new(tool.program());
    command.env("PATH", search_path);
    match tool {
        Tool::Rg => {}
        Tool::GitGrep => {
            // A hook-exported GIT_DIR would point git at another repository.
            for (key, _) in std::env::vars_os() {
                if key.as_encoded_bytes().starts_with(b"GIT_") {
                    command.env_remove(key);
                }
            }
        }
        Tool::Grep => {
            for key in ["GREP_OPTIONS", "GREP_COLOR", "GREP_COLORS"] {
                command.env_remove(key);
            }
        }
    }

    command
}

fn kill(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// The arguments after the program.
fn argv(tool: Tool, query: &str, syntax: Syntax) -> Vec<String> {
    let mut args: Vec<String> = match tool {
        Tool::Rg => [
            "--no-config",
            "--no-heading",
            "--with-filename",
            "--line-number",
            "--null",
            "--color=never",
            "--no-messages",
            "--hidden",
        ]
        .map(String::from)
        .into_iter()
        .chain(HEAVY_DIRS.map(|dir| format!("--glob=!{dir}")))
        .collect(),
        Tool::GitGrep => [
            "-c",
            "core.fsmonitor=false",
            "grep",
            "--untracked",
            "-I",
            "--line-number",
            "-z",
            "--no-color",
            "--no-column",
            "--no-full-name",
        ]
        .map(String::from)
        .into(),
        Tool::Grep => [
            "-r",
            "-I",
            // Without it, grep holds back hits until its output buffer fills.
            "--line-buffered",
            "--line-number",
            "--with-filename",
            "--null",
            "--color=never",
            "-s",
            "-D",
            "skip",
        ]
        .map(String::from)
        .into_iter()
        .chain(HEAVY_DIRS.map(|dir| format!("--exclude-dir={dir}")))
        .collect(),
    };

    match (tool, syntax) {
        (_, Syntax::Literal) => args.push("-F".into()),
        (Tool::Rg, Syntax::Regex) => {}
        (_, Syntax::Regex) => args.push("-E".into()),
    }
    if ignores_case(query, syntax) {
        args.push("-i".into());
    }

    // The query only ever follows -e, so one starting with `-` is never read as a flag.
    args.extend(["-e".into(), query.into(), "--".into(), ".".into()]);
    if tool == Tool::GitGrep {
        // git grep never enters .git itself.
        args.extend(
            HEAVY_DIRS
                .iter()
                .filter(|&&dir| dir != ".git")
                .map(|dir| format!(":(exclude,glob)**/{dir}/**")),
        );
    }

    args
}

/// Reads one `path\0line:text` or `path\0line\0text` record printed from `root`.
fn parse(root: &Path, record: &[u8]) -> Option<Hit> {
    let nul = record.iter().position(|&byte| byte == 0)?;
    let path = &record[..nul];
    let path = path.strip_prefix(b"./").unwrap_or(path);
    let rest = &record[nul + 1..];

    let digits = rest.iter().take_while(|byte| byte.is_ascii_digit()).count();
    let line: NonZeroUsize = std::str::from_utf8(&rest[..digits]).ok()?.parse().ok()?;
    if !matches!(rest.get(digits), Some(b':' | 0)) {
        return None;
    }

    Some(Hit {
        path: root.join(OsStr::from_bytes(path)),
        line,
        snippet: snippet(&rest[digits + 1..]),
    })
}

/// One line of tool output made safe to render: leading whitespace trimmed, tabs as spaces,
/// control characters dropped (so no escape sequence survives), at most [`SNIPPET_CHARS`]
/// characters.
fn snippet(text: &[u8]) -> String {
    String::from_utf8_lossy(text)
        .trim_start()
        .chars()
        .map(|c| if c == '\t' { ' ' } else { c })
        .filter(|c| !c.is_control())
        .take(SNIPPET_CHARS)
        .collect()
}

/// One background thread that runs a search per [`GrepJob`]. Dropping it stops and joins
/// the thread.
#[derive(Debug)]
pub struct Grepper {
    jobs: Option<Sender<GrepJob>>,
    shutdown: CancelToken,
    worker: Option<JoinHandle<()>>,
}

impl Grepper {
    /// Starts the thread, which finds the tools on `search_path`; results arrive on the
    /// returned receiver.
    #[must_use]
    pub fn spawn(search_path: OsString) -> (Grepper, Receiver<Grepped>) {
        let (jobs, queue) = mpsc::channel::<GrepJob>();
        let (results, outcomes) = mpsc::channel();
        let shutdown = CancelToken::new();

        let worker = {
            let shutdown = shutdown.clone();
            thread::spawn(move || {
                for job in queue {
                    if job.cancel.is_cancelled() || shutdown.is_cancelled() {
                        continue;
                    }
                    let stop = || shutdown.is_cancelled() || job.cancel.is_cancelled();
                    let grepped = |progress| Grepped {
                        generation: job.generation,
                        progress,
                    };
                    let mut found = |hits| {
                        // Fails only once the receiver is gone, which the last send reports.
                        let _ = results.send(grepped(Progress::Searching(hits)));
                    };

                    let Some(outcome) = run(&job, &search_path, &stop, &mut found) else {
                        continue;
                    };
                    if results.send(grepped(Progress::Done(outcome))).is_err() {
                        return;
                    }
                }
            })
        };

        let grepper = Grepper {
            jobs: Some(jobs),
            shutdown,
            worker: Some(worker),
        };

        (grepper, outcomes)
    }

    /// Queues a search; its results arrive on the receiver from [`Grepper::spawn`] until its
    /// [`Progress::Done`], or until the job is cancelled.
    pub fn submit(&self, job: GrepJob) {
        if let Some(jobs) = &self.jobs {
            // Fails only after the worker panicked, when nothing would run it.
            let _ = jobs.send(job);
        }
    }
}

impl Drop for Grepper {
    fn drop(&mut self) {
        self.shutdown.cancel();
        self.jobs.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOOLS: [Tool; 3] = [Tool::Rg, Tool::GitGrep, Tool::Grep];

    fn strings(args: &[String]) -> Vec<&str> {
        args.iter().map(String::as_str).collect()
    }

    fn exited(code: i32) -> ExitStatus {
        use std::os::unix::process::ExitStatusExt;
        ExitStatus::from_raw(code << 8)
    }

    fn found(tool: Tool, count: usize, more: bool) -> Hits {
        let hit = Hit {
            path: PathBuf::from("/r/a"),
            line: NonZeroUsize::MIN,
            snippet: "a".to_owned(),
        };
        Hits {
            tool,
            hits: vec![hit; count],
            more,
        }
    }

    #[test]
    fn exit_status_decides_each_outcome() {
        let ok = |hits: &Hits| Attempt::Done(Ok(hits.clone()));
        let none = found(Tool::Rg, 0, false);
        let some = found(Tool::Rg, 1, false);
        let full = found(Tool::Rg, 1, true);

        assert_eq!(outcome(exited(0), some.clone(), b""), ok(&some));
        assert_eq!(outcome(exited(1), none.clone(), b"x"), ok(&none));
        assert_eq!(outcome(exited(2), none.clone(), b" \n"), ok(&none));
        assert_eq!(outcome(exited(2), some.clone(), b"bad"), ok(&some));
        assert_eq!(outcome(exited(9), full.clone(), b"bad"), ok(&full));
        assert_eq!(
            outcome(exited(2), none.clone(), b"\n  bad\x1b pattern\nmore"),
            Attempt::Done(Err(GrepError::Failed {
                tool: Tool::Rg,
                message: "bad pattern".to_owned()
            }))
        );
        assert_eq!(
            outcome(exited(3), none, b""),
            Attempt::Done(Err(GrepError::Exited {
                tool: Tool::Rg,
                status: exited(3)
            }))
        );
    }

    #[test]
    fn git_exiting_128_hands_over_to_the_next_tool() {
        assert_eq!(
            outcome(exited(128), found(Tool::GitGrep, 0, false), b"fatal"),
            Attempt::Unavailable
        );
        let attempt = outcome(exited(128), found(Tool::Grep, 0, false), b"x");
        assert!(
            matches!(attempt, Attempt::Done(Err(GrepError::Failed { .. }))),
            "{attempt:?}"
        );
    }

    #[test]
    fn a_killed_tool_names_its_signal() {
        use std::os::unix::process::ExitStatusExt;
        let attempt = outcome(ExitStatus::from_raw(9), found(Tool::GitGrep, 0, false), b"");
        let Attempt::Done(Err(error)) = attempt else {
            panic!("{attempt:?}")
        };
        assert!(error.to_string().starts_with("git grep "), "{error}");
    }

    #[test]
    fn a_leading_dash_query_is_the_argument_of_dash_e() {
        for tool in TOOLS {
            for query in ["--pre=x", "-e"] {
                let args = argv(tool, query, Syntax::Literal);
                let args = strings(&args);

                let at = args.iter().position(|&arg| arg == "-e").unwrap();
                assert_eq!(args.get(at + 1), Some(&query), "{tool:?} {args:?}");
                assert_eq!(args.get(at + 2), Some(&"--"), "{tool:?} {args:?}");
            }
        }
    }

    #[test]
    fn smart_case_adds_dash_i_only_for_a_lowercase_query() {
        for tool in TOOLS {
            assert!(strings(&argv(tool, "foo", Syntax::Literal)).contains(&"-i"));
            assert!(!strings(&argv(tool, "Foo", Syntax::Literal)).contains(&"-i"));
            assert!(strings(&argv(tool, r"\Bfoo", Syntax::Regex)).contains(&"-i"));
        }
    }

    #[test]
    fn literal_and_regex_pick_each_tools_flag() {
        for (tool, literal, regex) in [
            (Tool::Rg, Some("-F"), None),
            (Tool::GitGrep, Some("-F"), Some("-E")),
            (Tool::Grep, Some("-F"), Some("-E")),
        ] {
            for (syntax, flag, other) in [
                (Syntax::Literal, literal, regex),
                (Syntax::Regex, regex, literal),
            ] {
                let args = argv(tool, "q", syntax);
                let args = strings(&args);
                if let Some(flag) = flag {
                    assert!(args.contains(&flag), "{tool:?} {syntax:?} {args:?}");
                }
                if let Some(other) = other {
                    assert!(!args.contains(&other), "{tool:?} {syntax:?} {args:?}");
                }
            }
        }
    }

    #[test]
    fn only_grep_needs_line_buffering() {
        for (tool, buffered) in [
            (Tool::Rg, false),
            (Tool::GitGrep, false),
            (Tool::Grep, true),
        ] {
            let args = argv(tool, "q", Syntax::Literal);

            assert_eq!(
                strings(&args).contains(&"--line-buffered"),
                buffered,
                "{tool:?} {args:?}"
            );
        }
    }

    #[test]
    fn parses_each_tools_record() {
        let root = Path::new("/r");
        let hit = |path: PathBuf, line: usize, snippet: &str| Hit {
            path,
            line: NonZeroUsize::new(line).unwrap(),
            snippet: snippet.to_owned(),
        };

        assert_eq!(
            parse(root, b"./sub/a.txt\x002:\tfoo"),
            Some(hit(root.join("sub/a.txt"), 2, "foo"))
        );
        assert_eq!(
            parse(root, b"sub/a.txt\x001\x00alpha"),
            Some(hit(root.join("sub/a.txt"), 1, "alpha"))
        );
        assert_eq!(
            parse(root, b"caf\xe9.txt\x003:x"),
            Some(hit(root.join(OsStr::from_bytes(b"caf\xe9.txt")), 3, "x"))
        );
        assert_eq!(parse(root, b"no separator"), None);
    }

    #[test]
    fn snippets_drop_control_characters() {
        assert_eq!(snippet(b"a\x1b[31mb\x07c\r"), "a[31mbc");
        assert_eq!(snippet(b"a\tb"), "a b");
        assert_eq!(snippet("x\u{9b}y".as_bytes()), "xy");
        assert_eq!(snippet(&[b'z'; 1000]).chars().count(), 240);
    }
}
