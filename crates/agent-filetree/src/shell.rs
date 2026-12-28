//! Reads an agent's shell command line into sub-commands, with the git actions and writes each
//! is known to perform and the files and folders it names, and builds the Activities a succeeded
//! call produced. It never guesses: whatever it cannot follow yields no path. It also reads a
//! sub-command's text back for the words that name it and its commit message.

use std::path::{Component, Path, PathBuf};

use agent_filetree_core::{Activity, GitAction, Kind, WriteKind};

mod line;
mod programs;
mod word;
mod written;

use line::{Certainty, Segment, Step};
use programs::Call;
use word::{Form, Word};
pub(crate) use written::is_assignment;
pub use written::{commit_message, written_words};

/// One sub-command of a command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubCommand {
    /// The sub-command as the agent wrote it, trimmed, then each heredoc it opens, down to its
    /// closing tag.
    pub text: String,
    /// Whether its program is `git` or `gh`.
    pub runs_git: bool,
    /// Whether the line exiting 0 proves this sub-command ran and succeeded.
    pub proven_by_exit: bool,
    /// What it is known to do, in order; empty when nothing can be determined.
    pub effects: Vec<Effect>,
    /// What it takes of the paths it deletes; `None` when it deletes nothing or may never have run.
    pub deletes: Option<Takes>,
    /// What it names; `None` when it may never have run, could not be read, only does what
    /// `effects` says, or only changes folder.
    pub names: Option<Names>,
}

impl SubCommand {
    /// Whether its line ending as `finish` says proves it ran and succeeded.
    pub(crate) fn is_proven_by(&self, finish: &Finish) -> bool {
        finish.exited_cleanly && self.proven_by_exit
    }
}

/// The files and folders a sub-command names, and what it does to them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Names {
    pub access: Access,
    /// Against the folder it ran in, unchecked: an option's value may be among them.
    pub paths: Vec<PathBuf>,
    /// The globs among what it reads, edits or runs, against the folder it ran in. A search has the
    /// folder that its glob starts from among `paths` instead.
    pub globs: Vec<PathBuf>,
    pub prints: Prints,
    /// Whether exit 1 is an answer, such as no match, rather than a failure.
    pub answers_with_exit_1: bool,
}

/// What a program does to the paths it is given.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Access {
    Read,
    Edit,
    Search,
    /// Something else, such as running or building them.
    Run,
}

/// What a program's output says about files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prints {
    /// Also when the folder it ran in is unknown.
    Nothing,
    /// Each line starts with a file it found, relative to `dir`.
    Files { dir: PathBuf },
    /// Text that can name files anywhere.
    Text,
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
    /// One write of one path.
    Write {
        paths: Vec<PathBuf>,
        kind: Option<WriteKind>,
    },
    /// A delete of what these globs stand for before it runs, unless it may never run.
    Delete { globs: Vec<Glob> },
    /// A move of `from`, to `to` or into it: only the disk says whether `to` is a folder.
    Move { from: PathBuf, to: PathBuf },
}

/// A glob, and which of its matches the program it is given to takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Glob {
    /// Absolute.
    pub pattern: PathBuf,
    pub takes: Takes,
}

/// Which of the paths a command names, or its glob matches, count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Takes {
    Files,
    Folders,
    FilesAndFolders,
}

/// Splits `command`, run in `workdir`, into sub-commands and what each is known to do.
/// `workdir` must be absolute.
#[must_use]
pub fn parse(command: &str, workdir: &Path) -> Vec<SubCommand> {
    let mut subs = Vec::new();
    follow(&line::read(command), Some(normalize(workdir)), &mut subs);

    subs
}

/// Adds to `subs` each sub-command `steps` run, the first of them in `dir`.
fn follow(steps: &[Step], mut dir: Option<PathBuf>, subs: &mut Vec<SubCommand>) {
    for step in steps {
        match step {
            Step::Run(segment) => {
                let (sub, next) = classify(segment, dir.as_deref());
                subs.push(sub);
                dir = next;
            }
            Step::Scope(steps) => follow(steps, dir.clone(), subs),
            Step::Lost => dir = None,
        }
    }
}

/// Whether `command` holds a program that may leave the shell in another folder, or can't be
/// read.
pub(crate) fn may_change_folder(command: &str) -> bool {
    line::may_change_folder(&line::read(command))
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

/// The Activities a finished shell call is known to have produced, each built from `base`, its
/// plain Activity at its workdir: one per write or git action of `subs`, in order, with the index
/// of its sub-command. An [`Effect::Delete`] or [`Effect::Move`] is left out, because the finish
/// alone doesn't name its paths. A commit counts when it printed its SHA; anything else only when
/// its sub-command [is proven](SubCommand::is_proven_by).
pub(crate) fn proven_activities(
    base: &Activity,
    subs: &[SubCommand],
    finish: &Finish,
) -> Vec<(usize, Activity)> {
    let effects: Vec<(usize, &Effect, bool)> = subs
        .iter()
        .enumerate()
        .flat_map(|(sub_index, sub)| {
            let proven = sub.is_proven_by(finish);
            sub.effects
                .iter()
                .map(move |effect| (sub_index, effect, proven))
        })
        .collect();

    let commit_count = effects
        .iter()
        .filter(|(_, effect, _)| {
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

    let ran_in = |dir: &Option<PathBuf>| dir.as_ref().unwrap_or(&base.location).clone();
    effects
        .into_iter()
        .filter_map(|(sub_index, effect, proven)| {
            let activity = match effect {
                Effect::Git {
                    action: GitAction::Commit,
                    dir,
                } => {
                    let sha = shas.as_mut().and_then(Iterator::next);
                    (sha.is_some() || proven).then(|| Activity {
                        kind: Kind::Git,
                        git_action: Some(GitAction::Commit),
                        commit: sha.filter(|_| dir.is_some()).map(str::to_owned),
                        location: ran_in(dir),
                        ..base.clone()
                    })
                }
                Effect::Git { action, dir } => proven.then(|| Activity {
                    kind: Kind::Git,
                    git_action: Some(*action),
                    location: ran_in(dir),
                    ..base.clone()
                }),
                Effect::Write { paths, kind } => proven.then(|| Activity {
                    kind: Kind::Write,
                    write_kind: *kind,
                    paths: paths.clone(),
                    ..base.clone()
                }),
                Effect::Delete { .. } | Effect::Move { .. } => None,
            };

            activity.map(|activity| (sub_index, activity))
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

/// What `segment` does when run in `dir`, and the directory the next sub-command runs in.
fn classify(segment: &Segment, dir: Option<&Path>) -> (SubCommand, Option<PathBuf>) {
    let mut sub = SubCommand {
        text: segment.text(),
        runs_git: false,
        proven_by_exit: segment.reach.certainty == Certainty::Proven,
        effects: Vec::new(),
        deletes: None,
        names: None,
    };
    let Some((program, args)) = segment.program() else {
        sub.effects.extend(redirected_writes(segment, dir));
        sub.names = redirected_reads(segment, dir);
        return (sub, dir.map(Path::to_path_buf));
    };
    if !program.is_known_program() {
        return (sub, None);
    }

    let git_env = segment
        .assignments
        .iter()
        .any(|word| word.text.starts_with("GIT_DIR=") || word.text.starts_with("GIT_WORK_TREE="));
    sub.runs_git = matches!(program.text.as_str(), "git" | "gh");
    let git = match program.text.as_str() {
        "git" => git_subcommand(args, dir).map(|(action, dir)| (action, dir.filter(|_| !git_env))),
        "gh" => gh_subcommand(args).map(|action| (action, dir.map(Path::to_path_buf))),
        _ => None,
    };
    sub.effects
        .extend(git.map(|(action, dir)| Effect::Git { action, dir }));
    sub.effects.extend(writes(&program.text, args, dir));
    sub.effects.extend(redirected_writes(segment, dir));
    if segment.reach.certainty >= Certainty::Runs {
        sub.effects.extend(globbed_delete(&program.text, args, dir));
        sub.deletes = deleted_words(&program.text, args, dir).map(|deleted| deleted.takes);
        sub.names = names(segment, program, args, dir);
    }

    let next_dir = if program.text == "cd" {
        cd_target(args, dir)
    } else if segment.may_change_folder() {
        None
    } else {
        dir.map(Path::to_path_buf)
    };

    (sub, next_dir)
}

/// The write of each file `segment` redirects output to.
fn redirected_writes(segment: &Segment, dir: Option<&Path>) -> impl Iterator<Item = Effect> {
    segment
        .write_targets
        .iter()
        .filter_map(move |target| resolve(dir, target))
        .filter(|path| !path.starts_with("/dev"))
        .map(|path| Effect::Write {
            paths: vec![path],
            kind: None,
        })
}

/// The files `segment`, which runs no program, redirects input from.
fn redirected_reads(segment: &Segment, dir: Option<&Path>) -> Option<Names> {
    let reads_files =
        segment.reach.certainty >= Certainty::Runs && !segment.read_sources.is_empty();

    reads_files.then(|| Names {
        access: Access::Read,
        paths: resolve_all(dir, &segment.read_sources),
        globs: Vec::new(),
        prints: Prints::Nothing,
        answers_with_exit_1: false,
    })
}

/// What `program` names when `segment` runs it in `dir`, its input redirects included.
fn names(segment: &Segment, program: &Word, args: &[Word], dir: Option<&Path>) -> Option<Names> {
    let mut names = programs::names(&Call {
        program,
        args,
        dir,
        input: segment.reach.input,
    })?;
    names.paths.extend(resolve_all(dir, &segment.read_sources));

    Some(names)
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
    if word.form != Form::Literal {
        return None;
    }

    join_text(dir, &word.text)
}

/// `word` as a glob in `dir`; `None` when it is none, or one that shells read in different ways.
fn glob(dir: Option<&Path>, word: &Word) -> Option<PathBuf> {
    let is_simple = matches!(word.form, Form::Glob(_))
        && !word.text.contains(['[', '(', '|', '~', '#', '^'])
        && !word.text.contains("**");

    is_simple.then(|| join_text(dir, &word.text)).flatten()
}

/// Each of `words` that [`resolve`] can resolve.
fn resolve_all(dir: Option<&Path>, words: &[Word]) -> Vec<PathBuf> {
    words.iter().filter_map(|word| resolve(dir, word)).collect()
}

/// `text` as a path in `dir`, or `None` when it is empty, or relative in an unknown folder.
fn join_text(dir: Option<&Path>, text: &str) -> Option<PathBuf> {
    let path = Path::new(text);
    if text.is_empty() {
        None
    } else if path.is_absolute() {
        Some(normalize(path))
    } else {
        dir.map(|dir| join_normalized(dir, text))
    }
}

/// A `git` command line past git's own options.
#[derive(Debug)]
struct GitCall<'a> {
    subcommand: &'a str,
    args: &'a [Word],
    /// The folder it runs in, after each `-C`; `None` also after an unknown option, which may
    /// name another repository.
    dir: Option<PathBuf>,
}

fn git_call<'a>(args: &'a [Word], dir: Option<&Path>) -> Option<GitCall<'a>> {
    let mut dir = dir.map(Path::to_path_buf);
    let mut has_unknown_option = false;
    let mut args = args.iter();
    let subcommand = loop {
        let arg = args.next()?;
        match arg.text.as_str() {
            "-C" => dir = resolve(dir.as_deref(), args.next()?),
            "-c" => {
                args.next()?;
            }
            "--no-pager" | "-P" | "--no-optional-locks" => {}
            option if option.starts_with('-') => has_unknown_option = true,
            subcommand => break subcommand,
        }
    };

    Some(GitCall {
        subcommand,
        args: args.as_slice(),
        // No `-C` can bring back a repository an unknown option replaced.
        dir: dir.filter(|_| !has_unknown_option),
    })
}

fn git_subcommand(args: &[Word], dir: Option<&Path>) -> Option<(GitAction, Option<PathBuf>)> {
    let git = git_call(args, dir)?;
    let pushes_nothing = || {
        git.args
            .iter()
            .any(|arg| matches!(arg.text.as_str(), "-n" | "--dry-run" | "-d" | "--delete"))
    };
    let action = match git.subcommand {
        "commit" => GitAction::Commit,
        "push" if !pushes_nothing() => GitAction::Push,
        "switch" => GitAction::Switch,
        "checkout" => GitAction::Checkout,
        _ => return None,
    };

    Some((action, git.dir))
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
        "rm" | "git" if let Some(deleted) = deleted_words(program, args, dir) => deleted
            .words
            .into_iter()
            .filter_map(|word| resolve(deleted.dir.as_deref(), word))
            .map(|path| Effect::Write {
                paths: vec![path],
                kind: Some(WriteKind::Deleted),
            })
            .collect(),
        "mkdir" => each(
            |o| matches!(o, "-p" | "-v" | "--parents" | "--verbose"),
            Some(WriteKind::Created),
        ),
        "touch" => each(|_| false, None),
        "mv" => moves(args, dir, "finuv"),
        "git" => git_call(args, dir)
            .filter(|git| git.subcommand == "mv")
            .map_or_default(|git| moves(git.args, git.dir.as_deref(), "fkv")),
        "cp" => copies(args, dir)
            .into_iter()
            .map(|path| Effect::Write {
                paths: vec![path],
                kind: None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// What an `rm` or a `git rm` is told to delete.
struct DeletedWords<'a> {
    words: Vec<&'a Word>,
    /// What it takes of whatever `words` match: without `-r`, it leaves each folder in place.
    takes: Takes,
    dir: Option<PathBuf>,
}

/// What `program` deletes when run in `dir`; `None` when it deletes nothing on disk.
fn deleted_words<'a>(
    program: &str,
    args: &'a [Word],
    dir: Option<&Path>,
) -> Option<DeletedWords<'a>> {
    let taken_with = |flags: &[&str]| {
        let is_recursive = |flag: &&str| match flag.strip_prefix("--") {
            Some(long) => long == "recursive",
            None => flag.contains(['r', 'R']),
        };
        if flags.iter().any(is_recursive) {
            Takes::FilesAndFolders
        } else {
            Takes::Files
        }
    };

    if program == "rm" {
        let (flags, words) = options(args, |_| true)?;
        return Some(DeletedWords {
            words,
            takes: taken_with(&flags),
            dir: dir.map(Path::to_path_buf),
        });
    }

    let git = (program == "git").then(|| git_call(args, dir)).flatten()?;
    if git.subcommand != "rm" {
        return None;
    }
    let deletes_files = |flag: &str| match flag.strip_prefix("--") {
        Some(long) => !matches!(long, "cached" | "dry-run"),
        None => !flag.contains('n'),
    };
    let (flags, mut words) = options(git.args, deletes_files)?;
    // Git matches a quoted pattern itself, and its `*` crosses folders.
    words.retain(|word| word.form != Form::Literal || !word.text.contains(['*', '?', '[', ':']));

    Some(DeletedWords {
        words,
        takes: taken_with(&flags),
        dir: git.dir,
    })
}

/// The delete of what the globs among the operands of `program` match.
fn globbed_delete(program: &str, args: &[Word], dir: Option<&Path>) -> Option<Effect> {
    let deleted = deleted_words(program, args, dir)?;
    let globs: Vec<Glob> = deleted
        .words
        .into_iter()
        .filter_map(|word| {
            let pattern = glob(deleted.dir.as_deref(), word)?;
            // `pattern` has lost a last `/`, which makes a glob match only folders.
            let takes = match deleted.takes {
                Takes::FilesAndFolders if word.text.ends_with('/') => Takes::Folders,
                takes => takes,
            };
            Some(Glob { pattern, takes })
        })
        .collect();

    (!globs.is_empty()).then_some(Effect::Delete { globs })
}

/// What an `mv` with option letters `cluster` moves.
fn moves(args: &[Word], dir: Option<&Path>, cluster: &str) -> Vec<Effect> {
    let paths = operands(args, dir, cluster).map_or_default(|operands| operands.paths);
    let Some((to, sources)) = paths.split_last() else {
        return Vec::new();
    };

    sources
        .iter()
        .map(|from| Effect::Move {
            from: from.clone(),
            to: to.clone(),
        })
        .collect()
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

/// What an `mv` or `cp` is given.
struct Operands<'a> {
    flags: Vec<&'a str>,
    words: Vec<&'a Word>,
    /// The path of each of `words`.
    paths: Vec<PathBuf>,
}

/// `args` of an `mv` or `cp` with option letters `cluster`; `None` when it has another option or
/// a path is unknown.
fn operands<'a>(args: &'a [Word], dir: Option<&Path>, cluster: &str) -> Option<Operands<'a>> {
    let accept = |flag: &str| {
        flag == "-T"
            || flag
                .strip_prefix('-')
                .is_some_and(|letters| letters.chars().all(|c| cluster.contains(c)))
    };
    let (flags, words) = options(args, accept)?;
    let paths = words
        .iter()
        .map(|word| resolve(dir, word))
        .collect::<Option<Vec<_>>>()?;

    Some(Operands {
        flags,
        words,
        paths,
    })
}

/// Each file a `cp` writes, when every destination is certain.
fn copies(args: &[Word], dir: Option<&Path>) -> Vec<PathBuf> {
    let Some(Operands {
        flags,
        words,
        paths,
    }) = operands(args, dir, "finuvrRpaLP")
    else {
        return Vec::new();
    };

    // A recursive copy onto a missing destination creates it, and BSD `cp` copies a `src/`
    // source's contents; only a plain file copy proves the destination is a directory.
    let recursive = flags.iter().any(|flag| flag.contains(['r', 'R', 'a']));
    let into_dir = !recursive
        && (words.len() >= 3 || words.last().is_some_and(|last| last.text.ends_with('/')));

    match paths.as_slice() {
        [_, dst] if flags.contains(&"-T") => vec![dst.clone()],
        [sources @ .., dst] if into_dir && !flags.contains(&"-T") => sources
            .iter()
            .map(|src| Some(dst.join(src.file_name()?)))
            .collect::<Option<Vec<_>>>()
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_which_lines_may_change_folder() {
        let rows = [
            ("# only a comment", false),
            ("ls", false),
            ("(cd x)", false),
            ("cd x", true),
            ("echo 'unclosed", true),
        ];
        for (command, expected) in rows {
            assert_eq!(may_change_folder(command), expected, "{command}");
        }
    }
}
