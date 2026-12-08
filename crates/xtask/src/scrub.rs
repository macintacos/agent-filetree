//! The scrub check: no fixture under `tests/fixtures/` holds personal data.

use std::fmt;
use std::fs;
use std::io;
use std::path::Path;

use anyhow::{Context, anyhow, bail};
use regex::bytes::{Regex, RegexBuilder};

use crate::git;

// ponytail: POSIX classes are ASCII-only here, so an address whose letters before a dot are
// all non-ASCII slips through; add \p{Alphabetic} and \p{N} to those classes if fixtures ever
// hold such text (Unicode on changes the negated classes to skip invalid UTF-8).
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

/// The fixtures under `tests/fixtures/` of the repository at `root` that hold personal data.
///
/// # Errors
///
/// Fails with no fixtures, when git fails, or when a fixture or `.scrub-patterns` cannot be
/// read.
pub fn check(root: &Path) -> anyhow::Result<Vec<Hit>> {
    let paths = fixtures(root)?;
    if paths.is_empty() {
        bail!("found no fixtures under tests/fixtures/");
    }
    let files = read_fixtures(root, paths)?;

    let entries = read_entries(&git::main_checkout(root)?.join(".scrub-patterns"))?;
    let classes = classes(&entries)?;

    Ok(scan(&classes, &files))
}

/// Tracked and untracked files under `tests/fixtures/`, sorted.
fn fixtures(root: &Path) -> anyhow::Result<Vec<String>> {
    let listing = git::git(
        root,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--deduplicate",
            "--others",
            "--exclude-standard",
            "--",
            "tests/fixtures/",
        ],
    )?;
    let mut paths: Vec<String> = listing.split_terminator('\0').map(str::to_owned).collect();
    paths.sort();

    Ok(paths)
}

/// The contents of each path that is a regular file, as `git grep` scans them.
fn read_fixtures(root: &Path, paths: Vec<String>) -> anyhow::Result<Vec<(String, Vec<u8>)>> {
    let mut files = Vec::new();
    for path in paths {
        let full_path = root.join(&path);
        match fs::symlink_metadata(&full_path) {
            Ok(meta) if meta.file_type().is_file() => {}
            Ok(_) => continue,
            // A tracked fixture deleted from the worktree has nothing left to leak.
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            Err(err) => return Err(err).with_context(|| format!("reading {path}")),
        }
        let bytes = fs::read(&full_path).with_context(|| format!("reading {path}"))?;
        files.push((path, bytes));
    }

    Ok(files)
}

/// The text of `.scrub-patterns`, or nothing when it does not exist.
fn read_entries(path: &Path) -> anyhow::Result<String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(err) => Err(err).context("reading .scrub-patterns"),
    }
}

/// The built-in classes in report order, then one class for `entries`' non-blank lines.
///
/// Never puts an entry into an error, since entries are personal data.
fn classes(entries: &str) -> anyhow::Result<Vec<(&'static str, Regex)>> {
    let mut classes = Vec::new();
    for (name, pattern) in CLASSES {
        // Byte semantics: a negated class matches any byte, so a binary fixture scans as text.
        let regex = RegexBuilder::new(pattern)
            .case_insensitive(true)
            .unicode(false)
            .build()
            .expect("built-in scrub class should compile");
        classes.push((name, regex));
    }

    let alternation = entries
        .lines()
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(regex::escape)
        .collect::<Vec<_>>()
        .join("|");
    if !alternation.is_empty() {
        // Unicode on, so an entry naming a non-ASCII name folds case.
        let regex = RegexBuilder::new(&alternation)
            .case_insensitive(true)
            .build()
            .map_err(|_| anyhow!("could not compile the .scrub-patterns entries"))?;
        classes.push((ENTRY_CLASS, regex));
    }

    Ok(classes)
}

/// Every line a class matches: class by class, then by path, then by line; a line two
/// classes match is reported once per class.
fn scan(classes: &[(&'static str, Regex)], files: &[(String, Vec<u8>)]) -> Vec<Hit> {
    let mut hits = Vec::new();
    for (class, regex) in classes {
        for (path, bytes) in files {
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

    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The classes that match `line`, in report order.
    fn matching(entries: &str, line: &str) -> Vec<&'static str> {
        classes(entries)
            .unwrap()
            .into_iter()
            .filter(|(_, regex)| regex.is_match(line.as_bytes()))
            .map(|(name, _)| name)
            .collect()
    }

    #[test]
    fn each_built_in_class_matches_its_lines_and_skips_near_misses() {
        let cases: &[(&str, &str, bool)] = &[
            ("home path", "/Users/x/a", true),
            ("home path", "/home/x/a", true),
            ("home path", "/usr/home", false),
            ("email address", "a%b+c@mail.org", true),
            ("email address", "a@b", false),
            ("Authorization header", "Authorization: Bearer x", true),
            ("Authorization header", r#"{"Authorization":"x"}"#, true),
            (
                "Authorization header",
                "Do not infer authorization for work",
                false,
            ),
            ("password value", r#"{"password":"x"}"#, true),
            ("password value", "password reset", false),
            ("git remote URL", "ssh://host/repo", true),
            ("git remote URL", "git://host/repo", true),
            ("git remote URL", "u@host:repo", true),
            ("git remote URL", "https://host/r.git", true),
            ("git remote URL", "https://host/r.github", false),
        ];

        for &(class, line, expected) in cases {
            assert_eq!(
                matching("", line).contains(&class),
                expected,
                "{class} on {line}"
            );
        }
    }

    #[test]
    fn entries_match_literally_and_case_insensitively() {
        assert_eq!(matching("a.b(c\n", "A.B(C"), [ENTRY_CLASS]);
        assert_eq!(matching("a.b(c\n", "axb(c"), Vec::<&str>::new());
    }

    #[test]
    fn entries_ignore_blank_lines_and_surrounding_whitespace() {
        assert_eq!(matching("\n  zz  \r\n\n", "zz/"), [ENTRY_CLASS]);
        assert_eq!(matching("\n  \n", "anything"), Vec::<&str>::new());
    }

    #[test]
    fn empty_entries_add_no_class() {
        assert_eq!(classes("").unwrap().len(), CLASSES.len());
    }

    #[test]
    fn scan_reports_class_by_class_then_path_then_line() {
        let classes = classes("").unwrap();
        let files = [
            ("a".to_owned(), b"clean\n/home/x a@b.io".to_vec()),
            ("b".to_owned(), b"/Users/x".to_vec()),
        ];

        let hits: Vec<String> = scan(&classes, &files)
            .iter()
            .map(ToString::to_string)
            .collect();

        assert_eq!(
            hits,
            ["a:2: home path", "b:1: home path", "a:2: email address"]
        );
    }
}
