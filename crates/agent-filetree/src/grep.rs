//! Content search: runs `rg`, else `git grep`, else `grep` over a folder on a background
//! thread, passing the query only as an argument, and keeps the first [`LIMIT`] hits.

use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, Read};
use std::num::NonZeroUsize;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::search::{Syntax, ignores_case};
use crate::tree::{CancelToken, HEAVY_DIRS};

/// The most hits one search keeps.
pub const LIMIT: usize = 200;

/// The most characters a snippet keeps.
const SNIPPET_CHARS: usize = 240;

/// How often a running search checks whether it should stop.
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

/// A request to search the files under `root` for `query`.
#[derive(Clone, Debug)]
pub struct GrepJob {
    /// Tags the [`Grepped`] this job sends.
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

/// A finished search's hits; `more` is set when it stopped at [`LIMIT`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hits {
    pub tool: Tool,
    pub hits: Vec<Hit>,
    pub more: bool,
}

/// One job's outcome, or the error that ended it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grepped {
    pub generation: u64,
    pub outcome: Result<Hits, String>,
}

/// Searches `job.root` with the first tool found on `search_path`; `None` once `stop()` is
/// true.
pub fn run(
    job: &GrepJob,
    search_path: &OsStr,
    stop: &dyn Fn() -> bool,
) -> Option<Result<Hits, String>> {
    for tool in [Tool::Rg, Tool::GitGrep, Tool::Grep] {
        match search(tool, job, search_path, stop) {
            Attempt::Unavailable => {}
            Attempt::Stopped => return None,
            Attempt::Done(outcome) => return Some(outcome),
        }
    }

    Some(Err(
        "no search tool found: install rg, git or grep".to_owned()
    ))
}

/// How one tool's attempt at a search ended.
enum Attempt {
    /// The tool is not installed, or is `git` outside a repository: try the next.
    Unavailable,
    Stopped,
    Done(Result<Hits, String>),
}

/// Runs `tool` over `job.root`, reading at most [`LIMIT`] hits and killing it once it has
/// more or `stop()` is true.
fn search(tool: Tool, job: &GrepJob, search_path: &OsStr, stop: &dyn Fn() -> bool) -> Attempt {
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
        Err(error) => return Attempt::Done(Err(format!("{}: {error}", tool.program()))),
    };
    let stdout = child.stdout.take().expect("stdout is piped");
    let stderr = child.stderr.take().expect("stderr is piped");

    thread::scope(|scope| {
        let (records, received) = mpsc::channel();
        scope.spawn(move || {
            for record in BufReader::new(stdout).split(b'\n') {
                let Ok(record) = record else { return };
                if records.send(record).is_err() {
                    return;
                }
            }
        });
        let errors = scope.spawn(move || {
            let mut errors = Vec::new();
            let _ = BufReader::new(stderr).read_to_end(&mut errors);
            errors
        });

        let mut hits = Vec::new();
        let more = loop {
            if stop() {
                kill(&mut child);
                return Attempt::Stopped;
            }
            match received.recv_timeout(POLL) {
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
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break false,
            }
        };

        let status = child.wait();
        let errors = errors.join().unwrap_or_default();
        let hits = Hits { tool, hits, more };
        if more {
            return Attempt::Done(Ok(hits));
        }

        match status.map(|status| status.code()) {
            Ok(Some(0 | 1)) => Attempt::Done(Ok(hits)),
            Ok(Some(2)) if !hits.hits.is_empty() => Attempt::Done(Ok(hits)),
            Ok(Some(128)) if tool == Tool::GitGrep => Attempt::Unavailable,
            status => Attempt::Done(Err(failure(tool, &status, &errors))),
        }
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

/// The first line `tool` wrote to stderr, else how it exited.
fn failure(tool: Tool, status: &std::io::Result<Option<i32>>, errors: &[u8]) -> String {
    let errors = String::from_utf8_lossy(errors);
    match errors.lines().map(str::trim).find(|line| !line.is_empty()) {
        Some(line) => snippet(line.as_bytes()),
        None => format!("{} failed: {status:?}", tool.program()),
    }
}

/// The arguments after the program.
fn argv(tool: Tool, query: &str, syntax: Syntax) -> Vec<OsString> {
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
            "--line-number",
            "--with-filename",
            "--null",
            "--color=never",
            "-s",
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
    args.extend(["-e".into(), query.into(), "--".into()]);
    if tool != Tool::GitGrep {
        args.push(".".into());
    }

    args.into_iter().map(OsString::from).collect()
}

/// Reads one `path\0line:text` or `path\0line\0text` record printed from `root`.
fn parse(root: &Path, record: &[u8]) -> Option<Hit> {
    let nul = record.iter().position(|&byte| byte == 0)?;
    let path = &record[..nul];
    let path = path.strip_prefix(b"./").unwrap_or(path);
    let rest = &record[nul + 1..];

    let digits = rest.iter().take_while(|byte| byte.is_ascii_digit()).count();
    let line = std::str::from_utf8(&rest[..digits]).ok()?.parse().ok()?;
    let line = NonZeroUsize::new(line)?;
    let (b':' | 0) = *rest.get(digits)? else {
        return None;
    };

    Some(Hit {
        path: root.join(OsStr::from_bytes(path)),
        line,
        snippet: snippet(&rest[digits + 1..]),
    })
}

/// `text` made safe to render: no control characters, so no escape sequence, and at most
/// [`SNIPPET_CHARS`] characters.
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
                    let Some(outcome) = run(&job, &search_path, &stop) else {
                        continue;
                    };
                    let grepped = Grepped {
                        generation: job.generation,
                        outcome,
                    };
                    if results.send(grepped).is_err() {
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

    /// Queues a search; its result arrives on the receiver from [`Grepper::spawn`], unless
    /// the job is cancelled first.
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

    fn strings(args: &[OsString]) -> Vec<&str> {
        args.iter().map(|arg| arg.to_str().unwrap()).collect()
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
                assert!(!args.iter().any(|&arg| arg == "sh" || arg == "bash"));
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
