//! Reads an agent's shell command line into sub-commands, with the git actions and writes each
//! is known to perform, and builds the Activities a succeeded call produced. It never guesses:
//! whatever it cannot follow yields no path.

use std::path::{Component, Path, PathBuf};
use std::{iter::Peekable, mem, str::CharIndices};

use agent_filetree_core::{Activity, GitAction, Kind, WriteKind};

/// One sub-command of a command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubCommand {
    /// The sub-command as the agent wrote it, trimmed.
    pub text: String,
    /// Whether its program is `git` or `gh`.
    pub runs_git: bool,
    /// Whether the line exiting 0 proves this sub-command ran and succeeded.
    pub proven_by_exit: bool,
    /// What it is known to do, in order; empty when nothing can be determined.
    pub effects: Vec<Effect>,
}

/// One thing a sub-command is known to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// A git or `gh` action, as [`Activity::git_action`](agent_filetree_core::Activity::git_action)
    /// carries it, with the directory it ran in when that is known.
    Git {
        action: GitAction,
        dir: Option<PathBuf>,
    },
    /// One write: one path, or a `Moved` source then destination.
    Write {
        paths: Vec<PathBuf>,
        kind: Option<WriteKind>,
    },
}

/// Splits `command`, run in `workdir`, into sub-commands and what each is known to do.
/// `workdir` must be absolute.
#[must_use]
pub fn parse(command: &str, workdir: &Path) -> Vec<SubCommand> {
    let segments = split(command);
    let proven = proven_by_exit(&segments);
    let mut dir = Some(normalize(workdir));
    let mut subs = Vec::new();
    for (segment, proven_by_exit) in segments.iter().zip(proven) {
        let (sub, next) = classify(segment, dir.as_deref());
        subs.push(SubCommand {
            proven_by_exit,
            ..sub
        });
        dir = next;
    }

    subs
}

/// The SHA `git commit` printed on `line`, if it is the commit's summary line.
#[must_use]
pub fn commit_sha(line: &str) -> Option<&str> {
    let inside = line.trim_start().strip_prefix('[')?.split_once("] ")?.0;
    let sha = inside.rsplit(' ').next()?;
    let hex = sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));

    (hex && (7..=64).contains(&sha.len())).then_some(sha)
}

/// How a shell call that ran to its end finished.
#[derive(Debug, Clone)]
pub struct Finish<'a> {
    /// Whether it exited `0`.
    pub exited_cleanly: bool,
    /// What it printed, line by line; a `git commit` prints its SHA on one.
    pub output: Vec<&'a str>,
}

/// The Activities a succeeded shell call is known to have produced, each built from `base`, its
/// plain Activity at its workdir: one per write or git action of `subs`, in order, after `base`
/// unless the first of those sits at `base.location`. So the first Activity always sits where the
/// call ended, and the workdir is always rescanned. A commit counts when it printed its SHA;
/// anything else only when the call exited `0` and that exit proves its sub-command ran.
#[must_use]
pub fn succeeded_activities(
    base: Activity,
    subs: Vec<SubCommand>,
    finish: &Finish,
) -> Vec<Activity> {
    let effects: Vec<(Effect, bool)> = subs
        .into_iter()
        .flat_map(|sub| {
            let proven = finish.exited_cleanly && sub.proven_by_exit;
            sub.effects.into_iter().map(move |effect| (effect, proven))
        })
        .collect();

    let commit_count = effects
        .iter()
        .filter(|(effect, _)| {
            matches!(
                effect,
                Effect::Git {
                    action: GitAction::Commit,
                    ..
                }
            )
        })
        .count();
    let shas: Vec<&str> = if commit_count == 0 {
        Vec::new()
    } else {
        finish
            .output
            .iter()
            .copied()
            .filter_map(commit_sha)
            .collect()
    };
    // Pairing in order is only safe when every commit printed exactly one SHA.
    let mut shas = (shas.len() == commit_count).then(|| shas.into_iter());

    let workdir = base.location.clone();
    let produced: Vec<Activity> = effects
        .into_iter()
        .filter_map(|(effect, proven)| match effect {
            Effect::Git {
                action: GitAction::Commit,
                dir,
            } => {
                let sha = shas.as_mut().and_then(Iterator::next);
                (sha.is_some() || proven).then(|| Activity {
                    kind: Kind::Git,
                    git_action: Some(GitAction::Commit),
                    commit: sha.filter(|_| dir.is_some()).map(str::to_owned),
                    location: dir.unwrap_or_else(|| workdir.clone()),
                    ..base.clone()
                })
            }
            Effect::Git { action, dir } => proven.then(|| Activity {
                kind: Kind::Git,
                git_action: Some(action),
                location: dir.unwrap_or_else(|| workdir.clone()),
                ..base.clone()
            }),
            Effect::Write { paths, kind } => proven.then(|| Activity {
                kind: Kind::Write,
                write_kind: kind,
                paths,
                ..base.clone()
            }),
        })
        .collect();

    if produced
        .first()
        .is_some_and(|first| first.location == workdir)
    {
        produced
    } else {
        std::iter::once(base).chain(produced).collect()
    }
}

/// For each segment, whether a zero exit of the whole line proves it succeeded. Without
/// `pipefail` a pipeline's status is its last command's, `|` binds tighter than `&&`/`||`,
/// and those bind tighter than `;`/newline.
fn proven_by_exit(segments: &[Segment]) -> Vec<bool> {
    let n = segments.len();
    if segments.last().is_none_or(|last| last.stopped) {
        return vec![false; n];
    }
    let join = |i: usize| (i + 1 < n).then_some(segments[i].join);

    (0..n)
        .map(|i| {
            let mut pipeline_start = i;
            while pipeline_start > 0 && join(pipeline_start - 1) == Some(Join::Pipe) {
                pipeline_start -= 1;
            }
            let nothing_after_masks_exit =
                (i..n).all(|j| !matches!(join(j), Some(Join::List | Join::Or)));
            let not_an_or_fallback =
                pipeline_start == 0 || join(pipeline_start - 1) != Some(Join::Or);

            join(i) != Some(Join::Pipe) && nothing_after_masks_exit && not_an_or_fallback
        })
        .collect()
}

/// `path` with `.` and `..` folded lexically, as the shell's own `cd` folds them.
#[must_use]
pub fn normalize(path: &Path) -> PathBuf {
    let mut folded = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                folded.pop();
            }
            other => folded.push(other),
        }
    }

    folded
}

/// `path` against `dir`, folded as [`normalize`] folds it. An absolute `path` ignores `dir`.
#[must_use]
pub fn join_normalized(dir: &Path, path: &str) -> PathBuf {
    normalize(&dir.join(path))
}

#[derive(Debug)]
struct Word {
    text: String,
    /// False when the word holds a variable, a glob or a leading `~`.
    resolvable: bool,
}

#[derive(Debug)]
enum Token {
    Word(Word),
    /// A redirect operator; `write` is false for inputs and descriptor duplicates.
    Redirect {
        write: bool,
    },
    /// A separator spanning `start..end` of the command line.
    Separator {
        start: usize,
        end: usize,
        join: Join,
    },
}

/// The separator that ends a segment.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Join {
    And,
    Or,
    /// `;` or a newline.
    #[default]
    List,
    Pipe,
}

#[derive(Debug)]
struct Lexed {
    tokens: Vec<Token>,
    stopped: bool,
}

/// Lexing hit something it cannot follow; see [`Lexer::run`].
#[derive(Debug)]
struct Stopped;

#[derive(Debug)]
struct Lexer<'a> {
    chars: Peekable<CharIndices<'a>>,
    tokens: Vec<Token>,
    word: String,
    started: bool,
    quoted: bool,
    resolvable: bool,
}

fn lex(command: &str) -> Lexed {
    let mut lexer = Lexer {
        chars: command.char_indices().peekable(),
        tokens: Vec::new(),
        word: String::new(),
        started: false,
        quoted: false,
        resolvable: true,
    };
    let stopped = lexer.run().is_err();

    Lexed {
        tokens: lexer.tokens,
        stopped,
    }
}

impl Lexer<'_> {
    // ponytail: no subshells, groups, substitutions, heredocs, control flow or background jobs;
    // the sub-command in progress swallows the rest of the line. Follow them if agents lean on them.
    fn run(&mut self) -> Result<(), Stopped> {
        while let Some((at, c)) = self.chars.next() {
            match c {
                ' ' | '\t' => self.end_word(),
                '\n' | ';' => self.separate(at, at + 1, Join::List),
                '|' if self.eat('|') => self.separate(at, at + 2, Join::Or),
                '|' => self.separate(at, at + 1, Join::Pipe),
                '&' if self.eat('&') => self.separate(at, at + 2, Join::And),
                '&' if self.eat('>') => {
                    self.eat('>');
                    self.redirect(true);
                }
                '>' => {
                    let write = !self.eat('&');
                    if write && !self.eat('>') {
                        self.eat('|');
                    }
                    self.redirect(write);
                }
                '<' if self.eat('<') => {
                    if !self.eat('<') {
                        return Err(Stopped);
                    }
                    self.redirect(false);
                }
                '<' => {
                    self.eat('&');
                    self.redirect(false);
                }
                '\\' => match self.chars.next() {
                    Some((_, '\n')) | None => {}
                    Some((_, escaped)) => self.push(escaped),
                },
                '\'' => self.single_quoted()?,
                '"' => self.double_quoted()?,
                '$' => self.dollar()?,
                '&' | '`' | '(' | ')' | '{' | '}' => return Err(Stopped),
                '*' | '?' | '[' => self.unresolvable(c),
                '~' if !self.started => self.unresolvable(c),
                '#' if !self.started => {
                    while self.chars.next_if(|&(_, next)| next != '\n').is_some() {}
                }
                _ => self.push(c),
            }
        }
        self.end_word();

        Ok(())
    }

    fn single_quoted(&mut self) -> Result<(), Stopped> {
        self.started = true;
        self.quoted = true;
        loop {
            match self.chars.next().ok_or(Stopped)? {
                (_, '\'') => return Ok(()),
                (_, c) => self.word.push(c),
            }
        }
    }

    fn double_quoted(&mut self) -> Result<(), Stopped> {
        self.started = true;
        self.quoted = true;
        loop {
            match self.chars.next().ok_or(Stopped)? {
                (_, '"') => return Ok(()),
                (_, '\\') => match self
                    .chars
                    .next_if(|&(_, c)| matches!(c, '"' | '\\' | '$' | '`'))
                {
                    Some((_, escaped)) => self.word.push(escaped),
                    None => self.word.push('\\'),
                },
                (_, '$') => self.dollar()?,
                (_, '`') => return Err(Stopped),
                (_, c) => self.word.push(c),
            }
        }
    }

    fn dollar(&mut self) -> Result<(), Stopped> {
        if self.eat('(') {
            return Err(Stopped);
        }
        self.unresolvable('$');
        if self.eat('{') {
            let name_start = self
                .chars
                .next_if(|&(_, c)| c.is_ascii_alphabetic() || c == '_');
            while self
                .chars
                .next_if(|&(_, c)| c.is_ascii_alphanumeric() || c == '_')
                .is_some()
            {}
            if name_start.is_none() || !self.eat('}') {
                return Err(Stopped);
            }
        }

        Ok(())
    }

    fn eat(&mut self, expected: char) -> bool {
        self.chars.next_if(|&(_, c)| c == expected).is_some()
    }

    fn push(&mut self, c: char) {
        self.word.push(c);
        self.started = true;
    }

    fn unresolvable(&mut self, c: char) {
        self.push(c);
        self.resolvable = false;
    }

    fn end_word(&mut self) {
        if self.started {
            self.tokens.push(Token::Word(Word {
                text: mem::take(&mut self.word),
                resolvable: self.resolvable,
            }));
        }
        self.started = false;
        self.quoted = false;
        self.resolvable = true;
    }

    fn separate(&mut self, start: usize, end: usize, join: Join) {
        self.end_word();
        self.tokens.push(Token::Separator { start, end, join });
    }

    /// Emits a redirect, first dropping a descriptor number written right before it (`2>`).
    fn redirect(&mut self, write: bool) {
        let descriptor =
            !self.quoted && !self.word.is_empty() && self.word.bytes().all(|b| b.is_ascii_digit());
        if descriptor {
            self.word.clear();
            self.started = false;
        }
        self.end_word();
        self.tokens.push(Token::Redirect { write });
    }
}

#[derive(Debug, Default)]
struct Segment<'a> {
    text: &'a str,
    words: Vec<Word>,
    write_targets: Vec<Word>,
    /// Joined to a neighbour by `|`.
    piped: bool,
    /// The separator after it; meaningless on the last segment.
    join: Join,
    /// Parsing stopped inside it; its words are those read before the stop.
    stopped: bool,
}

const RESERVED: [&str; 14] = [
    "if", "then", "elif", "else", "fi", "for", "while", "until", "do", "done", "case", "esac",
    "select", "function",
];

fn split(command: &str) -> Vec<Segment<'_>> {
    let Lexed { tokens, stopped } = lex(command);
    let mut segments = Vec::new();
    let mut current = Segment::default();
    let mut start = 0;
    let mut piped_in = false;
    let mut tokens = tokens.into_iter().peekable();
    while let Some(token) = tokens.next() {
        match token {
            Token::Word(word) => current.words.push(word),
            Token::Redirect { write } => {
                if let Some(Token::Word(target)) = tokens.next_if(|t| matches!(t, Token::Word(_)))
                    && write
                {
                    current.write_targets.push(target);
                }
            }
            Token::Separator {
                start: end,
                end: next_start,
                join,
            } => {
                let pipe = join == Join::Pipe;
                current.text = command[start..end].trim();
                current.piped = piped_in || pipe;
                current.join = join;
                // A control keyword: the rest of the line joins this sub-command, unread.
                if reserved(&current) {
                    break;
                }
                let segment = mem::take(&mut current);
                if !segment.text.is_empty() {
                    segments.push(segment);
                }
                start = next_start;
                piped_in = pipe;
            }
        }
    }

    current.text = command[start..].trim();
    current.piped |= piped_in;
    current.stopped = stopped || reserved(&current);
    if !current.text.is_empty() {
        segments.push(current);
    }

    segments
}

fn reserved(segment: &Segment) -> bool {
    program(&segment.words).is_some_and(|(program, _)| RESERVED.contains(&program.text.as_str()))
}

/// The words after any leading `NAME=value` assignments: the program, then its arguments.
fn program(words: &[Word]) -> Option<(&Word, &[Word])> {
    words[assignments(words)..].split_first()
}

fn assignments(words: &[Word]) -> usize {
    words
        .iter()
        .take_while(|word| is_assignment(&word.text))
        .count()
}

fn is_assignment(word: &str) -> bool {
    let Some((name, _)) = word.split_once('=') else {
        return false;
    };
    let mut chars = name.chars();

    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// What `segment` does when run in `dir`, and the directory the next sub-command runs in.
fn classify(segment: &Segment, dir: Option<&Path>) -> (SubCommand, Option<PathBuf>) {
    let mut sub = SubCommand {
        text: segment.text.to_owned(),
        runs_git: false,
        proven_by_exit: false,
        effects: Vec::new(),
    };

    let git_env = segment.words[..assignments(&segment.words)]
        .iter()
        .any(|word| word.text.starts_with("GIT_DIR=") || word.text.starts_with("GIT_WORK_TREE="));
    let Some((program, args)) = program(&segment.words) else {
        return (sub, dir.map(Path::to_path_buf));
    };
    // A lone `[` or `[[` is the test command, not a glob.
    if !program.resolvable && !matches!(program.text.as_str(), "[" | "[[") {
        return (sub, None);
    }

    sub.runs_git = matches!(program.text.as_str(), "git" | "gh");
    let git = match program.text.as_str() {
        "git" => git_subcommand(args, dir).map(|(action, dir)| (action, dir.filter(|_| !git_env))),
        "gh" => gh_subcommand(args).map(|action| (action, dir.map(Path::to_path_buf))),
        _ => None,
    };
    sub.effects
        .extend(git.map(|(action, dir)| Effect::Git { action, dir }));
    if !segment.stopped {
        sub.effects.extend(writes(&program.text, args, dir));
        sub.effects.extend(
            segment
                .write_targets
                .iter()
                .filter_map(|target| resolve(dir, target))
                .filter(|path| !path.starts_with("/dev"))
                .map(|path| Effect::Write {
                    paths: vec![path],
                    kind: None,
                }),
        );
    }

    let next = match program.text.as_str() {
        "cd" if !segment.piped => cd_target(args, dir),
        "cd" | "pushd" | "popd" | "source" | "." | "eval" | "exec" => None,
        "builtin" | "command"
            if args
                .first()
                .is_some_and(|arg| matches!(arg.text.as_str(), "cd" | "pushd" | "popd")) =>
        {
            None
        }
        _ => dir.map(Path::to_path_buf),
    };

    (sub, next)
}

fn cd_target(args: &[Word], dir: Option<&Path>) -> Option<PathBuf> {
    let first_operand = args
        .iter()
        .position(|arg| !matches!(arg.text.as_str(), "-L" | "-P"))
        .unwrap_or(args.len());
    match &args[first_operand..] {
        [target] if target.text != "-" => resolve(dir, target),
        _ => None,
    }
}

/// `word` as a path in `dir`, or `None` when it cannot be resolved.
fn resolve(dir: Option<&Path>, word: &Word) -> Option<PathBuf> {
    if !word.resolvable || word.text.is_empty() {
        return None;
    }
    let path = Path::new(&word.text);
    if path.is_absolute() {
        Some(normalize(path))
    } else {
        dir.map(|dir| join_normalized(dir, &word.text))
    }
}

fn git_subcommand(args: &[Word], dir: Option<&Path>) -> Option<(GitAction, Option<PathBuf>)> {
    let mut dir = dir.map(Path::to_path_buf);
    // An unknown option may name another repository; no later `-C` can bring it back.
    let mut unknown_option = false;
    let mut args = args.iter();
    let subcommand = loop {
        let arg = args.next()?;
        match arg.text.as_str() {
            "-C" => dir = resolve(dir.as_deref(), args.next()?),
            "-c" => {
                args.next()?;
            }
            "--no-pager" | "-P" => {}
            option if option.starts_with('-') => unknown_option = true,
            _ => break arg,
        }
    };

    let pushes_nothing = || {
        args.as_slice()
            .iter()
            .any(|arg| matches!(arg.text.as_str(), "-n" | "--dry-run" | "-d" | "--delete"))
    };
    let action = match subcommand.text.as_str() {
        "commit" => GitAction::Commit,
        "push" if !pushes_nothing() => GitAction::Push,
        "switch" => GitAction::Switch,
        "checkout" => GitAction::Checkout,
        _ => return None,
    };

    Some((action, dir.filter(|_| !unknown_option)))
}

fn gh_subcommand(args: &[Word]) -> Option<GitAction> {
    match (args.first()?.text.as_str(), args.get(1)?.text.as_str()) {
        ("pr", "create") => Some(GitAction::PrCreate),
        ("pr", "merge") => Some(GitAction::PrMerge),
        _ => None,
    }
}

fn writes(program: &str, args: &[Word], dir: Option<&Path>) -> Vec<Effect> {
    let each = |accept: fn(&str) -> bool, kind| {
        let Some((_, operands)) = options(args, accept) else {
            return Vec::new();
        };
        operands
            .into_iter()
            .filter_map(|operand| resolve(dir, operand))
            .map(|path| Effect::Write {
                paths: vec![path],
                kind,
            })
            .collect()
    };
    match program {
        "rm" => each(|_| true, Some(WriteKind::Deleted)),
        "mkdir" => each(
            |o| matches!(o, "-p" | "-v" | "--parents" | "--verbose"),
            Some(WriteKind::Created),
        ),
        "touch" => each(|_| false, None),
        // A trailing `/` proves nothing for `mv`: a directory source renames onto a missing
        // destination.
        "mv" => transfers(args, dir, "finuv", |_, operands| operands.len() >= 3)
            .into_iter()
            .map(|(src, dst)| Effect::Write {
                paths: vec![src, dst],
                kind: Some(WriteKind::Moved),
            })
            .collect(),
        // A recursive copy onto a missing destination creates it, and BSD `cp` copies a `src/`
        // source's contents; only a plain file copy proves the destination is a directory.
        "cp" => transfers(args, dir, "finuvrRpaLP", |flags, operands| {
            let recursive = flags.iter().any(|flag| flag.contains(['r', 'R', 'a']));
            !recursive
                && (operands.len() >= 3
                    || operands.last().is_some_and(|last| last.text.ends_with('/')))
        })
        .into_iter()
        .map(|(_, dst)| Effect::Write {
            paths: vec![dst],
            kind: None,
        })
        .collect(),
        _ => Vec::new(),
    }
}

/// `args` split into options and operands at the first `--`, or `None` when an option fails
/// `accept`.
fn options(args: &[Word], accept: impl Fn(&str) -> bool) -> Option<(Vec<&str>, Vec<&Word>)> {
    let end = args.iter().position(|arg| arg.text == "--");
    let (head, tail) = args.split_at(end.unwrap_or(args.len()));
    let (flags, mut operands): (Vec<&Word>, Vec<&Word>) = head
        .iter()
        .partition(|arg| arg.text.len() > 1 && arg.text.starts_with('-'));
    let flags: Vec<&str> = flags.into_iter().map(|flag| flag.text.as_str()).collect();
    if !flags.iter().all(|flag| accept(flag)) {
        return None;
    }
    operands.extend(tail.iter().skip(1));

    Some((flags, operands))
}

/// The `(source, destination)` of each file an `mv` or `cp` with option letters `cluster`
/// lands, when every destination is certain. `into_dir` says whether the flags and operands
/// prove the last operand is an existing directory.
fn transfers(
    args: &[Word],
    dir: Option<&Path>,
    cluster: &str,
    into_dir: fn(&[&str], &[&Word]) -> bool,
) -> Vec<(PathBuf, PathBuf)> {
    let accept = |flag: &str| {
        flag == "-T"
            || flag
                .strip_prefix('-')
                .is_some_and(|letters| letters.chars().all(|c| cluster.contains(c)))
    };
    let Some((flags, operands)) = options(args, accept) else {
        return Vec::new();
    };
    let Some(paths) = operands
        .iter()
        .map(|operand| resolve(dir, operand))
        .collect::<Option<Vec<_>>>()
    else {
        return Vec::new();
    };

    let into_dir = into_dir(&flags, &operands);
    match paths.as_slice() {
        [src, dst] if flags.contains(&"-T") => vec![(src.clone(), dst.clone())],
        [sources @ .., dst] if into_dir && !sources.is_empty() && !flags.contains(&"-T") => sources
            .iter()
            .map(|src| Some((src.clone(), dst.join(src.file_name()?))))
            .collect::<Option<Vec<_>>>()
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use agent_filetree_core::{Agent, Phase};

    use super::*;

    const WORKDIR: &str = "/work/repo";

    fn succeeded_shell() -> Activity {
        Activity {
            agent: Agent::ClaudeCode,
            session_id: "s1".into(),
            root_session_id: "s1".into(),
            parent_session_id: None,
            agent_id: None,
            agent_type: None,
            call_id: "1".into(),
            tool: "Bash".into(),
            kind: Kind::Shell,
            write_kind: None,
            git_action: None,
            commit: None,
            paths: Vec::new(),
            location: WORKDIR.into(),
            commands: Vec::new(),
            phase: Phase::Succeeded,
            reason: None,
            error: None,
            truncated: None,
            at: 0,
        }
    }

    #[test]
    fn the_first_activity_sits_where_the_call_ended() {
        let finish = Finish {
            exited_cleanly: true,
            output: Vec::new(),
        };

        for (command, expected) in [
            (
                "git -C /work/other push && git push",
                vec![
                    (Kind::Shell, WORKDIR),
                    (Kind::Git, "/work/other"),
                    (Kind::Git, WORKDIR),
                ],
            ),
            (
                "git -C /work/other push && touch notes.md",
                vec![
                    (Kind::Shell, WORKDIR),
                    (Kind::Git, "/work/other"),
                    (Kind::Write, WORKDIR),
                ],
            ),
            (
                "git push && git -C /work/other push",
                vec![(Kind::Git, WORKDIR), (Kind::Git, "/work/other")],
            ),
        ] {
            let subs = parse(command, Path::new(WORKDIR));

            let activities = succeeded_activities(succeeded_shell(), subs, &finish);

            let produced: Vec<_> = activities
                .iter()
                .map(|activity| (activity.kind, activity.location.to_str().unwrap()))
                .collect();
            assert_eq!(produced, expected, "{command}");
        }
    }
}
