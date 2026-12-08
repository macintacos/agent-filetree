//! The scrub check: no fixture under `tests/fixtures/` holds personal data.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context, anyhow, bail};
use regex::bytes::{Regex, RegexBuilder};

use crate::git;

// ponytail: POSIX classes here are ASCII-only, unlike git grep's locale-aware ones, so an
// address with only non-ASCII letters before a dot slips through; add \p{Alphabetic} and
// \p{N} to those bracket classes with Unicode on if fixtures ever hold such text.
const CLASSES: [(&str, &str); 5] = [
    ("home path", r"/(Users|home)/"),
    (
        "email address",
        r"[[:alnum:]._%+-]+@[[:alnum:].-]+\.[[:alpha:]]{2,}",
    ),
    ("Authorization header", r#"authorization"?[[:space:]]*[:=]"#),
    ("password value", r#"password"?[[:space:]]*[:=]"#),
    (
        "git remote URL",
        r#"(ssh|git)://|[[:alnum:]._-]+@[[:alnum:].-]+:[[:alnum:]~]|https?://[^[:space:]"]+\.git([^[:alnum:]]|$)"#,
    ),
];

const ENTRY_CLASS: &str = "a .scrub-patterns entry";

/// One line of one fixture that a class matched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub path: String,
    pub line: usize,
    pub class: &'static str,
}

impl fmt::Display for Hit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.path, self.line, self.class)
    }
}

/// The fixtures under `tests/fixtures/` of the repository around `dir` that hold personal data.
///
/// # Errors
///
/// Fails outside a git repository, with no fixtures, when git fails, or when a file cannot be
/// read.
pub fn check(dir: &Path) -> anyhow::Result<Vec<Hit>> {
    let root = git::toplevel(dir).map_err(|_| anyhow!("not inside a git repo"))?;

    let fixtures = fixtures(&root)?;
    if fixtures.is_empty() {
        bail!("found no fixtures under tests/fixtures/");
    }

    let mut files = Vec::new();
    for path in fixtures {
        match fs::read(root.join(&path)) {
            Ok(bytes) => files.push((path, bytes)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err).with_context(|| format!("reading {path}")),
        }
    }

    let classes = classes(&patterns_file(&root)?)?;

    let mut hits = Vec::new();
    for (class, regex) in &classes {
        for (path, bytes) in &files {
            for (index, line) in bytes.split(|&b| b == b'\n').enumerate() {
                if regex.is_match(line) {
                    hits.push(Hit {
                        path: path.clone(),
                        line: index + 1,
                        class,
                    });
                }
            }
        }
    }

    Ok(hits)
}

/// Tracked and untracked files under `tests/fixtures/`, sorted.
fn fixtures(root: &Path) -> anyhow::Result<Vec<String>> {
    let listing = git::git(
        root,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
            "--",
            "tests/fixtures/",
        ],
    )?;
    let mut paths: Vec<String> = listing
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .collect();
    paths.sort();
    paths.dedup();

    Ok(paths)
}

/// `.scrub-patterns` at the root of the main checkout, shared by every linked worktree.
fn patterns_file(root: &Path) -> anyhow::Result<PathBuf> {
    let common = git::git(
        root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    let common = PathBuf::from(common.trim());
    let main = common.parent().unwrap_or(&common);

    Ok(main.join(".scrub-patterns"))
}

/// The built-in classes in report order, then the `.scrub-patterns` entries when any exist.
///
/// Never puts an entry into an error, since entries are personal data.
fn classes(patterns_file: &Path) -> anyhow::Result<Vec<(&'static str, Regex)>> {
    let mut classes = Vec::new();
    for (name, pattern) in CLASSES {
        let regex = RegexBuilder::new(pattern)
            .case_insensitive(true)
            .unicode(false)
            .build()
            .expect("built-in scrub class should compile");
        classes.push((name, regex));
    }

    let entries = match fs::read_to_string(patterns_file) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(err).context("reading .scrub-patterns"),
    };
    let alternation = entries
        .lines()
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(regex::escape)
        .collect::<Vec<_>>()
        .join("|");
    if !alternation.is_empty() {
        let regex = RegexBuilder::new(&alternation)
            .case_insensitive(true)
            .build()
            .map_err(|_| anyhow!("could not compile the .scrub-patterns entries"))?;
        classes.push((ENTRY_CLASS, regex));
    }

    Ok(classes)
}
