//! What each program does with the files and folders on its command line.

use std::path::{Path, PathBuf};

use super::{Access, Form, Names, Prints, Word, git_call, join_text, resolve};

/// One program as a sub-command runs it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Call<'a> {
    pub program: &'a Word,
    pub args: &'a [Word],
    /// The folder it runs in, when that is known.
    pub dir: Option<&'a Path>,
    pub input: Input,
}

/// Where a program's standard input comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Input {
    Inherited,
    Piped,
    File,
}

/// What `call` names, besides its redirects; `None` for a program whose effects say it all.
pub(super) fn names(call: &Call) -> Option<Names> {
    let program = call.program.text.as_str();
    let name = Path::new(program)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(program);
    if name != "git" {
        return named(name, call);
    }

    let Some(git) = git_call(call.args, call.dir) else {
        return named(name, &Call { args: &[], ..*call });
    };
    let name = if git.subcommand == "grep" {
        "git grep"
    } else {
        name
    };

    named(
        name,
        &Call {
            args: git.args,
            dir: git.dir.as_deref(),
            ..*call
        },
    )
}

fn named(name: &str, call: &Call) -> Option<Names> {
    let access = access(name, call.args)?;
    let parsed = match name {
        "find" => Parsed::starting_points(call.args),
        _ => Parsed::new(name, call.args),
    };

    let mut paths: Vec<PathBuf> = parsed
        .operands
        .iter()
        .filter_map(|operand| match access {
            Access::Search => searched(call.dir, operand),
            Access::Read | Access::Edit | Access::Run => resolve(call.dir, operand),
        })
        .collect();
    if access == Access::Search
        && parsed.operands.is_empty()
        && searches_current_folder(name, &parsed.options, call.input)
    {
        paths.extend(call.dir.map(Path::to_path_buf));
    }
    if access == Access::Run && name != "codegraph" {
        paths.extend(own_path(call));
        paths.extend(option_values(call));
    }

    Some(Names {
        access,
        paths,
        prints: prints(name, call.dir),
        answers_with_exit_1: matches!(
            name,
            "grep" | "egrep" | "fgrep" | "git grep" | "rg" | "diff" | "cmp"
        ),
    })
}

fn access(name: &str, args: &[Word]) -> Option<Access> {
    match name {
        "rm" | "mkdir" | "touch" | "mv" | "cp" | "cd" | "pushd" | "popd" => None,
        // The letters are the options that take a value, which may itself hold an `i`.
        "sed" if edits_in_place(args, "ef") => Some(Access::Edit),
        "perl" if edits_in_place(args, "eEFIMmxCD") => Some(Access::Edit),
        "cat" | "head" | "tail" | "wc" | "nl" | "tac" | "sed" | "awk" | "gawk" | "jq" | "yq"
        | "sort" | "uniq" | "cut" | "diff" | "cmp" | "less" | "more" | "bat" => Some(Access::Read),
        "grep" | "egrep" | "fgrep" | "git grep" | "rg" | "fd" | "fdfind" | "find" | "ls"
        | "tree" => Some(Access::Search),
        _ => Some(Access::Run),
    }
}

fn edits_in_place(args: &[Word], takes_value: &str) -> bool {
    before_dashes(args).any(|arg| match arg.strip_prefix("--") {
        Some(long) => long.split('=').next() == Some("in-place"),
        None => arg.strip_prefix('-').is_some_and(|letters| {
            letters
                .chars()
                .take_while(|&letter| !takes_value.contains(letter))
                .any(|letter| letter == 'i')
        }),
    })
}

fn before_dashes(args: &[Word]) -> impl Iterator<Item = &str> {
    args.iter()
        .map(|arg| arg.text.as_str())
        .take_while(|&arg| arg != "--")
}

fn prints(name: &str, dir: Option<&Path>) -> Prints {
    match (name, dir) {
        ("codegraph", _) => Prints::Text,
        ("grep" | "egrep" | "fgrep" | "git grep" | "rg" | "fd" | "fdfind" | "find", Some(dir)) => {
            Prints::Files {
                dir: dir.to_path_buf(),
            }
        }
        _ => Prints::Nothing,
    }
}

/// Whether a search given no operand looks through the folder it runs in.
fn searches_current_folder(name: &str, options: &[&str], input: Input) -> bool {
    match name {
        _ if input == Input::File => false,
        "grep" | "egrep" | "fgrep" => options
            .iter()
            .any(|option| matches!(*option, "r" | "R" | "recursive" | "dereference-recursive")),
        "rg" | "fd" | "fdfind" => input == Input::Inherited,
        _ => true,
    }
}

/// `word` as a path to search, which for a glob is the folder its matches lie under.
fn searched(dir: Option<&Path>, word: &Word) -> Option<PathBuf> {
    let Form::Glob(at) = word.form else {
        return resolve(dir, word);
    };
    let folder = word.text[..at]
        .rfind('/')
        .map_or(".", |slash| &word.text[..=slash]);

    join_text(dir, folder)
}

/// The program itself, when it is a relative path such as `./check.sh`.
fn own_path(call: &Call) -> Option<PathBuf> {
    let text = &call.program.text;
    let relative = text.contains('/') && !text.starts_with('/');

    relative.then(|| resolve(call.dir, call.program)).flatten()
}

/// The value of each `--option=value`.
fn option_values(call: &Call) -> impl Iterator<Item = PathBuf> {
    call.args
        .iter()
        .take_while(|arg| arg.text != "--")
        .filter(|arg| arg.form == Form::Literal)
        .filter_map(|arg| arg.text.strip_prefix("--")?.split_once('='))
        .filter_map(|(_, value)| join_text(call.dir, value))
}

/// The options that take a value, so that a value is never read as a pattern or a path.
#[derive(Debug)]
struct ValueOptions {
    short: &'static str,
    long: &'static [&'static str],
}

const GREP: ValueOptions = ValueOptions {
    short: "efmABCDd",
    long: &[
        "regexp",
        "file",
        "max-count",
        "after-context",
        "before-context",
        "context",
        "label",
        "include",
        "exclude",
        "exclude-dir",
        "exclude-from",
        "directories",
        "devices",
        "binary-files",
        "max-depth",
        "threads",
    ],
};

const RG: ValueOptions = ValueOptions {
    short: "efgGtTABCmMdErj",
    long: &[
        "regexp",
        "file",
        "glob",
        "glob-not",
        "iglob",
        "type",
        "type-not",
        "type-add",
        "type-clear",
        "after-context",
        "before-context",
        "context",
        "max-count",
        "max-columns",
        "max-depth",
        "max-filesize",
        "encoding",
        "replace",
        "threads",
        "pre",
        "pre-glob",
        "engine",
        "ignore-file",
        "color",
        "colors",
        "sort",
        "sortr",
        "path-separator",
        "context-separator",
        "field-match-separator",
        "field-context-separator",
    ],
};

const FD: ValueOptions = ValueOptions {
    short: "dEteSocjC",
    long: &[
        "max-depth",
        "min-depth",
        "exact-depth",
        "exclude",
        "type",
        "extension",
        "size",
        "changed-within",
        "changed-before",
        "owner",
        "format",
        "batch-size",
        "ignore-file",
        "color",
        "threads",
        "max-results",
        "base-directory",
        "path-separator",
        "search-path",
        "and",
    ],
};

const TREE: ValueOptions = ValueOptions {
    short: "LPIoHT",
    long: &[
        "gitfile",
        "infofile",
        "charset",
        "filelimit",
        "timefmt",
        "sort",
    ],
};

/// An unlisted option's value reads as an operand, which is harmless where no operand is a
/// pattern: a value such as `1,80p` is no existing file.
const UNLISTED: ValueOptions = ValueOptions {
    short: "",
    long: &[],
};

/// A program's arguments, told apart.
#[derive(Debug, Default)]
struct Parsed<'a> {
    /// Each option's name, without dashes; a cluster gives one per letter.
    options: Vec<&'a str>,
    /// The files and folders it is given.
    operands: Vec<&'a Word>,
}

impl<'a> Parsed<'a> {
    fn new(name: &str, args: &'a [Word]) -> Self {
        match name {
            "grep" | "egrep" | "fgrep" | "git grep" => {
                Self::split(args, &GREP).without_pattern(&["e", "f", "regexp", "file"])
            }
            "rg" => Self::split(args, &RG).without_pattern(&["e", "f", "regexp", "file", "files"]),
            "fd" | "fdfind" => {
                let end = args.iter().position(|arg| {
                    matches!(arg.text.as_str(), "-x" | "-X" | "--exec" | "--exec-batch")
                });
                Self::split(&args[..end.unwrap_or(args.len())], &FD).without_pattern(&[])
            }
            "tree" => Self::split(args, &TREE),
            _ => Self::split(args, &UNLISTED),
        }
    }

    /// `find`'s operands: the words before its expression.
    fn starting_points(args: &'a [Word]) -> Self {
        let operands = args
            .iter()
            .skip_while(|arg| matches!(arg.text.as_str(), "-H" | "-L" | "-P"))
            .take_while(|arg| !arg.text.starts_with(['-', '(', '!']))
            .collect();

        Self {
            operands,
            ..Self::default()
        }
    }

    fn split(args: &'a [Word], values: &ValueOptions) -> Self {
        let mut parsed = Self::default();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            let takes_next = match arg.text.strip_prefix('-') {
                Some("-") => {
                    parsed.operands.extend(args);
                    break;
                }
                None | Some("") => {
                    parsed.operands.push(arg);
                    false
                }
                Some(option) => match option.strip_prefix('-') {
                    Some(long) => parsed.long(long, values),
                    None => parsed.cluster(option, values),
                },
            };
            if takes_next {
                args.next();
            }
        }

        parsed
    }

    /// Records `--{option}`, and says whether its value is the next word.
    fn long(&mut self, option: &'a str, values: &ValueOptions) -> bool {
        let (name, attached) = match option.split_once('=') {
            Some((name, _)) => (name, true),
            None => (option, false),
        };
        self.options.push(name);

        !attached && values.long.contains(&name)
    }

    /// Records each option of `-{letters}`, and says whether the last one's value is the next
    /// word. Letters after one that takes a value are that value.
    fn cluster(&mut self, letters: &'a str, values: &ValueOptions) -> bool {
        for (at, letter) in letters.char_indices() {
            let end = at + letter.len_utf8();
            self.options.push(&letters[at..end]);
            if values.short.contains(letter) {
                return end == letters.len();
            }
        }

        false
    }

    /// Drops the first operand, which is the pattern unless one of `replaced_by` was given.
    fn without_pattern(mut self, replaced_by: &[&str]) -> Self {
        let has_pattern = !self
            .options
            .iter()
            .any(|option| replaced_by.contains(option));
        if has_pattern && !self.operands.is_empty() {
            self.operands.remove(0);
        }

        self
    }
}
