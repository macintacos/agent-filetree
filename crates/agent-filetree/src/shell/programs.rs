//! What each program does with the files and folders on its command line.

use std::path::{Path, PathBuf};

use super::{Access, Form, Names, Prints, Word, git_call, glob, join_text, resolve};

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
    /// A file, a heredoc or a here-string.
    Given,
}

/// What `call` names, besides its redirects; `None` for a program whose effects say it all, or
/// that only changes folder.
pub(super) fn names(call: &Call) -> Option<Names> {
    let program = call.program.text.as_str();
    let name = Path::new(program)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(program);
    if name != "git" {
        return Some(named(&Program::find(name, call.args)?, call));
    }

    let git = git_call(call.args, call.dir)?;
    let program = match git.subcommand {
        "mv" => return None,
        "grep" => Program::GIT_GREP,
        _ => Program::OTHER,
    };
    let call = Call {
        args: git.args,
        dir: git.dir.as_deref(),
        ..*call
    };

    Some(named(&program, &call))
}

fn named(program: &Program, call: &Call) -> Names {
    let parsed = program.args.parse(call.args, call.input);

    let mut paths: Vec<PathBuf> = parsed
        .operands
        .iter()
        // A bare `-` is standard input.
        .filter(|operand| operand.text != "-")
        .filter_map(|operand| match program.access {
            Access::Search => searched(call.dir, operand),
            Access::Read | Access::Edit | Access::Run => resolve(call.dir, operand),
        })
        .collect();
    let globs = parsed
        .operands
        .iter()
        .filter(|_| program.access != Access::Search)
        .filter_map(|operand| glob(call.dir, operand))
        .collect();
    if parsed.operands.is_empty()
        && program
            .by_default
            .is_current_folder(&parsed.options, call.input)
    {
        paths.extend(call.dir.map(Path::to_path_buf));
    }
    if matches!(program.args, Args::Any) {
        paths.extend(own_path(call));
        paths.extend(option_values(call));
    }

    Names {
        access: program.access,
        paths,
        globs,
        prints: program.output.prints(call.dir),
        answers_with_exit_1: program.answers_with_exit_1,
    }
}

/// What the reader knows of one program.
#[derive(Debug, Clone, Copy)]
struct Program {
    access: Access,
    args: Args,
    output: Output,
    by_default: ByDefault,
    answers_with_exit_1: bool,
}

/// How a program's arguments read.
#[derive(Debug, Clone, Copy)]
enum Args {
    /// Of a program the reader doesn't know: its own path and each `--option=value` count too.
    Any,
    Operands(&'static ValueOptions),
    /// `cp`'s: every operand but the last, which is the destination unless an option gives it.
    CopySources,
    /// The first operand is a pattern or a script, unless one of `given_by` gives it.
    AfterPattern {
        options: &'static ValueOptions,
        given_by: &'static [&'static str],
    },
    /// `sed -i`'s: BSD's takes its suffix, often empty, as a word before the script.
    SedInPlace,
    /// `yq`'s: a script first, but a lone operand is a file when no other input is given.
    Yq,
    /// `fd`'s: a pattern first, and another command after `-x`.
    BeforeExec,
    /// `find`'s: the words before its expression.
    StartingPoints,
}

/// What a program's output says about files.
#[derive(Debug, Clone, Copy)]
enum Output {
    Nothing,
    Files,
    Text,
}

/// What a program given no operand looks through.
#[derive(Debug, Clone, Copy)]
enum ByDefault {
    Nothing,
    Folder,
    FolderIfRecursive,
    FolderUnlessPiped,
}

impl Program {
    const OTHER: Self = Self {
        access: Access::Run,
        args: Args::Any,
        output: Output::Nothing,
        by_default: ByDefault::Nothing,
        answers_with_exit_1: false,
    };

    const GREP: Self = Self {
        access: Access::Search,
        args: Args::AfterPattern {
            options: &GREP,
            given_by: &["e", "f", "regexp", "file"],
        },
        output: Output::Files,
        by_default: ByDefault::FolderIfRecursive,
        answers_with_exit_1: true,
    };

    const GIT_GREP: Self = Self {
        by_default: ByDefault::Folder,
        ..Self::GREP
    };

    /// The program called `name`; `None` when its effects say it all, or it only changes folder.
    fn find(name: &str, args: &[Word]) -> Option<Self> {
        let program = match name {
            "rm" | "mkdir" | "touch" | "mv" | "cd" | "pushd" | "popd" => return None,
            "cp" => Self::reads(Args::CopySources),
            "sed" if edits_in_place(args, &SED) => Self::edits(Args::SedInPlace),
            "perl" if edits_in_place(args, &PERL) => Self::edits(Args::AfterPattern {
                options: &PERL,
                given_by: &["e", "E"],
            }),
            "sed" => Self::reads(Args::AfterPattern {
                options: &SED,
                given_by: SED_SCRIPT,
            }),
            "awk" | "gawk" => Self::reads(Args::AfterPattern {
                options: &AWK,
                given_by: &["f", "e", "E", "file", "source", "exec"],
            }),
            "jq" => Self::reads(Args::AfterPattern {
                options: &JQ,
                given_by: &["f", "from-file"],
            }),
            "yq" if edits_in_place(args, &YQ) => Self::edits(Args::Yq),
            "yq" => Self::reads(Args::Yq),
            "head" | "tail" => Self::reads(Args::Operands(&HEAD_AND_TAIL)),
            "sort" => Self::reads(Args::Operands(&SORT)),
            "cut" => Self::reads(Args::Operands(&CUT)),
            "uniq" => Self::reads(Args::Operands(&UNIQ)),
            "bat" => Self::reads(Args::Operands(&BAT)),
            "cat" | "wc" | "nl" | "tac" | "less" | "more" => Self::reads(Args::Operands(&UNLISTED)),
            "diff" | "cmp" => Self {
                answers_with_exit_1: true,
                ..Self::reads(Args::Operands(&UNLISTED))
            },
            "grep" | "egrep" | "fgrep" => Self::GREP,
            "rg" => Self {
                access: Access::Search,
                args: Args::AfterPattern {
                    options: &RG,
                    given_by: &["e", "f", "regexp", "file", "files"],
                },
                output: Output::Files,
                by_default: ByDefault::FolderUnlessPiped,
                answers_with_exit_1: true,
            },
            "fd" | "fdfind" => Self {
                access: Access::Search,
                args: Args::BeforeExec,
                output: Output::Files,
                by_default: ByDefault::FolderUnlessPiped,
                answers_with_exit_1: false,
            },
            "find" => Self {
                access: Access::Search,
                args: Args::StartingPoints,
                output: Output::Files,
                by_default: ByDefault::Folder,
                answers_with_exit_1: false,
            },
            "ls" => Self::lists(&UNLISTED),
            "tree" => Self::lists(&TREE),
            "codegraph" => Self {
                access: Access::Run,
                args: Args::Operands(&UNLISTED),
                output: Output::Text,
                by_default: ByDefault::Nothing,
                answers_with_exit_1: false,
            },
            _ => Self::OTHER,
        };

        Some(program)
    }

    fn reads(args: Args) -> Self {
        Self {
            access: Access::Read,
            args,
            output: Output::Nothing,
            by_default: ByDefault::Nothing,
            answers_with_exit_1: false,
        }
    }

    fn edits(args: Args) -> Self {
        Self {
            access: Access::Edit,
            ..Self::reads(args)
        }
    }

    fn lists(options: &'static ValueOptions) -> Self {
        Self {
            access: Access::Search,
            args: Args::Operands(options),
            output: Output::Nothing,
            by_default: ByDefault::Folder,
            answers_with_exit_1: false,
        }
    }
}

fn edits_in_place(args: &[Word], options: &ValueOptions) -> bool {
    Parsed::split(args, options)
        .options
        .iter()
        .any(|option| matches!(*option, "i" | "in-place" | "inplace"))
}

impl Output {
    fn prints(self, dir: Option<&Path>) -> Prints {
        match (self, dir) {
            (Self::Text, _) => Prints::Text,
            (Self::Files, Some(dir)) => Prints::Files {
                dir: dir.to_path_buf(),
            },
            (Self::Files, None) | (Self::Nothing, _) => Prints::Nothing,
        }
    }
}

impl ByDefault {
    /// Whether a program run with `options` and `input` looks through the folder it runs in.
    fn is_current_folder(self, options: &[&str], input: Input) -> bool {
        match self {
            _ if input == Input::Given => false,
            Self::Nothing => false,
            Self::Folder => true,
            Self::FolderIfRecursive => options
                .iter()
                .any(|option| matches!(*option, "r" | "R" | "recursive" | "dereference-recursive")),
            Self::FolderUnlessPiped => input == Input::Inherited,
        }
    }
}

/// `word` as a path to search, which for a glob is the folder its matches lie under.
fn searched(dir: Option<&Path>, word: &Word) -> Option<PathBuf> {
    let Form::Glob(glob_start) = word.form else {
        return resolve(dir, word);
    };
    let folder = word.text[..glob_start]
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
    /// Letters whose value is the rest of the word, or else the next word.
    short: &'static str,
    /// Letters whose value is only ever the rest of the word.
    attached: &'static str,
    long: &'static [&'static str],
    /// Whether every word after the first operand is an operand too.
    end_at_operand: bool,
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
    ..UNLISTED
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
    ..UNLISTED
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
    ..UNLISTED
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
    ..UNLISTED
};

const HEAD_AND_TAIL: ValueOptions = ValueOptions {
    short: "nbcs",
    long: &[
        "lines",
        "bytes",
        "sleep-interval",
        "pid",
        "max-unchanged-stats",
    ],
    ..UNLISTED
};

const CP: ValueOptions = ValueOptions {
    short: "tS",
    long: &["target-directory", "suffix"],
    ..UNLISTED
};

const SORT: ValueOptions = ValueOptions {
    short: "ktoST",
    long: &[
        "key",
        "field-separator",
        "output",
        "buffer-size",
        "temporary-directory",
        "sort",
        "parallel",
        "batch-size",
        "compress-program",
        "files0-from",
        "random-source",
    ],
    ..UNLISTED
};

const CUT: ValueOptions = ValueOptions {
    short: "bcdf",
    long: &[
        "bytes",
        "characters",
        "delimiter",
        "fields",
        "output-delimiter",
    ],
    ..UNLISTED
};

const UNIQ: ValueOptions = ValueOptions {
    short: "fsw",
    long: &["skip-fields", "skip-chars", "check-chars"],
    ..UNLISTED
};

const BAT: ValueOptions = ValueOptions {
    short: "lHrm",
    long: &[
        "language",
        "highlight-line",
        "line-range",
        "map-syntax",
        "file-name",
        "diff-context",
        "style",
        "theme",
        "color",
        "decorations",
        "italic-text",
        "paging",
        "pager",
        "tabs",
        "wrap",
        "terminal-width",
    ],
    ..UNLISTED
};

const SED: ValueOptions = ValueOptions {
    short: "ef",
    attached: "i",
    long: &["expression", "file", "line-length"],
    ..UNLISTED
};

/// The options that give `sed` its script.
const SED_SCRIPT: &[&str] = &["e", "f", "expression", "file"];

const PERL: ValueOptions = ValueOptions {
    short: "eEI",
    attached: "iFMmxCD",
    end_at_operand: true,
    ..UNLISTED
};

const AWK: ValueOptions = ValueOptions {
    short: "FvfeEil",
    long: &[
        "field-separator",
        "assign",
        "file",
        "source",
        "exec",
        "include",
        "load",
    ],
    ..UNLISTED
};

const JQ: ValueOptions = ValueOptions {
    short: "fL",
    long: &["from-file", "library-path", "indent"],
    ..UNLISTED
};

const YQ: ValueOptions = ValueOptions {
    short: "opIsf",
    long: &[
        "output-format",
        "input-format",
        "indent",
        "split-exp",
        "split-exp-file",
        "front-matter",
        "from-file",
        "expression",
    ],
    ..UNLISTED
};

/// The value of an option listed nowhere reads as an operand. The disk lookup drops it, but a
/// failed call may count it as a named file, so list the options of a program whose failure
/// matters.
const UNLISTED: ValueOptions = ValueOptions {
    short: "",
    attached: "",
    long: &[],
    end_at_operand: false,
};

/// A program's arguments, told apart.
#[derive(Debug, Default)]
struct Parsed<'a> {
    /// Each option's name, without dashes; a cluster gives one per letter.
    options: Vec<&'a str>,
    /// The words that are no option, a pattern too until [`Parsed::without_pattern`] drops it.
    operands: Vec<&'a Word>,
}

impl Args {
    fn parse(self, args: &[Word], input: Input) -> Parsed<'_> {
        match self {
            Self::Any => Parsed::split(args, &UNLISTED),
            Self::Operands(options) => Parsed::split(args, options),
            Self::CopySources => {
                let mut parsed = Parsed::split(args, &CP);
                if !parsed
                    .options
                    .iter()
                    .any(|option| matches!(*option, "t" | "target-directory"))
                {
                    parsed.operands.pop();
                }

                parsed
            }
            Self::AfterPattern { options, given_by } => {
                Parsed::split(args, options).without_pattern(given_by)
            }
            Self::SedInPlace => {
                let mut parsed = Parsed::split(args, &SED);
                if parsed
                    .operands
                    .first()
                    .is_some_and(|word| word.text.is_empty())
                {
                    parsed.operands.remove(0);
                }

                parsed.without_pattern(SED_SCRIPT)
            }
            Self::Yq => {
                let parsed = Parsed::split(args, &YQ);
                if parsed.operands.len() == 1 && input == Input::Inherited {
                    return parsed;
                }

                parsed.without_pattern(&["from-file", "expression"])
            }
            Self::BeforeExec => {
                let end = args.iter().position(|arg| {
                    matches!(arg.text.as_str(), "-x" | "-X" | "--exec" | "--exec-batch")
                });
                Parsed::split(&args[..end.unwrap_or(args.len())], &FD).without_pattern(&[])
            }
            Self::StartingPoints => Parsed::starting_points(args),
        }
    }
}

impl<'a> Parsed<'a> {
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

    fn split(args: &'a [Word], value_options: &ValueOptions) -> Self {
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
                    if value_options.end_at_operand {
                        parsed.operands.extend(args);
                        break;
                    }
                    false
                }
                Some(option) => match option.strip_prefix('-') {
                    Some(long) => parsed.long(long, value_options),
                    None => parsed.cluster(option, value_options),
                },
            };
            if takes_next {
                args.next();
            }
        }

        parsed
    }

    /// Records `--{option}`, and says whether its value is the next word.
    fn long(&mut self, option: &'a str, value_options: &ValueOptions) -> bool {
        let (name, attached) = match option.split_once('=') {
            Some((name, _)) => (name, true),
            None => (option, false),
        };
        self.options.push(name);

        !attached && value_options.long.contains(&name)
    }

    /// Records each option of `-{letters}`, and says whether the last one's value is the next
    /// word. Letters after one that takes a value are that value.
    fn cluster(&mut self, letters: &'a str, value_options: &ValueOptions) -> bool {
        for (at, letter) in letters.char_indices() {
            let end = at + letter.len_utf8();
            self.options.push(&letters[at..end]);
            if value_options.short.contains(letter) {
                return end == letters.len();
            }
            if value_options.attached.contains(letter) {
                return false;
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
