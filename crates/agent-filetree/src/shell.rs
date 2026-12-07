//! Reads an agent's shell command line into sub-commands, with the git actions and writes each
//! is known to perform. It never guesses: whatever it cannot follow yields no path.

use std::path::{Component, Path, PathBuf};
use std::{iter::Peekable, mem, str::CharIndices};

use agent_filetree_core::WriteKind;

/// One sub-command of a command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubCommand {
    /// The sub-command as the agent wrote it, trimmed.
    pub text: String,
    /// Whether its program is `git` or `gh`.
    pub runs_git: bool,
    /// What it is known to do, in order; empty when nothing can be determined.
    pub effects: Vec<Effect>,
}

/// One thing a sub-command is known to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// A git or `gh` action as `Activity::git_action` spells it, with the directory it ran in
    /// when that is known.
    Git {
        action: &'static str,
        dir: Option<PathBuf>,
    },
    /// One write: one path, or a `Moved` source then destination.
    Write {
        paths: Vec<PathBuf>,
        kind: Option<WriteKind>,
    },
}

/// Splits `command`, run in `workdir`, into sub-commands and what each is known to do.
#[must_use]
pub fn parse(command: &str, workdir: &Path) -> Vec<SubCommand> {
    let mut dir = Some(normalize(workdir));
    let mut subs = Vec::new();
    for segment in split(command) {
        let (sub, next) = classify(&segment, dir.as_deref());
        subs.push(sub);
        dir = next;
    }

    subs
}

/// The SHAs `git commit` printed in `output`, in order.
#[must_use]
pub fn commit_shas(output: &str) -> Vec<&str> {
    output
        .lines()
        .filter_map(|line| {
            let inside = line.trim_start().strip_prefix('[')?.split_once("] ")?.0;
            let sha = inside.rsplit(' ').next()?;
            let hex = sha
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
            (hex && (7..=64).contains(&sha.len())).then_some(sha)
        })
        .collect()
}

/// `path` with `.` and `..` folded lexically, as the shell's own `cd` folds them.
pub(crate) fn normalize(path: &Path) -> PathBuf {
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
        pipe: bool,
    },
}

struct Lexed {
    tokens: Vec<Token>,
    stopped: bool,
}

/// Lexing hit something it cannot follow; see [`Lexer::run`].
struct Stopped;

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
                '\n' | ';' => self.separate(at, at + 1, false),
                '|' if self.eat('|') => self.separate(at, at + 2, false),
                '|' => self.separate(at, at + 1, true),
                '&' if self.eat('&') => self.separate(at, at + 2, false),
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

    fn separate(&mut self, start: usize, end: usize, pipe: bool) {
        self.end_word();
        self.tokens.push(Token::Separator { start, end, pipe });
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
                end: next,
                pipe,
            } => {
                current.text = command[start..end].trim();
                current.piped = piped_in || pipe;
                if reserved(&current) {
                    break;
                }
                if !current.text.is_empty() {
                    segments.push(mem::take(&mut current));
                }
                current = Segment::default();
                start = next;
                piped_in = pipe;
            }
        }
    }

    current.text = command[start..].trim();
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
        effects: Vec::new(),
    };

    let git_env = segment.words[..assignments(&segment.words)]
        .iter()
        .any(|word| word.text.starts_with("GIT_DIR=") || word.text.starts_with("GIT_WORK_TREE="));
    let Some((program, args)) = program(&segment.words) else {
        return (sub, dir.map(Path::to_path_buf));
    };
    if !program.resolvable {
        return (sub, None);
    }

    sub.runs_git = matches!(program.text.as_str(), "git" | "gh");
    sub.effects
        .extend(git_action(&program.text, args, dir, git_env));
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
        _ => dir.map(Path::to_path_buf),
    };

    (sub, next)
}

fn cd_target(args: &[Word], dir: Option<&Path>) -> Option<PathBuf> {
    let first = args
        .iter()
        .position(|arg| !matches!(arg.text.as_str(), "-L" | "-P"))
        .unwrap_or(args.len());
    match &args[first..] {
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
        dir.map(|dir| normalize(&dir.join(path)))
    }
}

fn git_action(program: &str, args: &[Word], dir: Option<&Path>, git_env: bool) -> Option<Effect> {
    let (action, dir) = match program {
        "git" => git_subcommand(args, if git_env { None } else { dir })?,
        "gh" => (gh_subcommand(args)?, dir.map(Path::to_path_buf)),
        _ => return None,
    };

    Some(Effect::Git { action, dir })
}

fn git_subcommand(args: &[Word], dir: Option<&Path>) -> Option<(&'static str, Option<PathBuf>)> {
    let mut dir = dir.map(Path::to_path_buf);
    let mut args = args.iter();
    let subcommand = loop {
        let arg = args.next()?;
        match arg.text.as_str() {
            "-C" => dir = resolve(dir.as_deref(), args.next()?),
            "-c" => {
                args.next()?;
            }
            "--no-pager" | "-P" => {}
            option if option.starts_with('-') => dir = None,
            _ => break arg,
        }
    };

    let dry = || {
        args.as_slice()
            .iter()
            .any(|arg| matches!(arg.text.as_str(), "-n" | "--dry-run" | "-d" | "--delete"))
    };
    let action = match subcommand.text.as_str() {
        "commit" => "commit",
        "push" if !dry() => "push",
        "switch" => "switch",
        "checkout" => "checkout",
        _ => return None,
    };

    Some((action, dir))
}

fn gh_subcommand(args: &[Word]) -> Option<&'static str> {
    match (args.first()?.text.as_str(), args.get(1)?.text.as_str()) {
        ("pr", "create") => Some("pr create"),
        ("pr", "merge") => Some("pr merge"),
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
        "mv" => transfers(args, dir, "finuv")
            .into_iter()
            .map(|(src, dst)| Effect::Write {
                paths: vec![src, dst],
                kind: Some(WriteKind::Moved),
            })
            .collect(),
        "cp" => transfers(args, dir, "finuvrRpaLP")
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
/// lands, when every destination is certain.
fn transfers(args: &[Word], dir: Option<&Path>, cluster: &str) -> Vec<(PathBuf, PathBuf)> {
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

    let into_dir =
        operands.len() >= 3 || operands.last().is_some_and(|last| last.text.ends_with('/'));
    match paths.as_slice() {
        [src, dst] if flags.contains(&"-T") => vec![(src.clone(), dst.clone())],
        [sources @ .., dest] if into_dir && !sources.is_empty() && !flags.contains(&"-T") => {
            sources
                .iter()
                .map(|src| Some((src.clone(), dest.join(src.file_name()?))))
                .collect::<Option<Vec<_>>>()
                .unwrap_or_default()
        }
        _ => Vec::new(),
    }
}
