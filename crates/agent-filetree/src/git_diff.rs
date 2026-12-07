//! Reads a file's or folder's git diff against HEAD, with plumbing only so the index stays
//! untouched.

use std::fs::File;
use std::path::{Path, PathBuf};

use crate::git_status::{GitRunner, path_from};
use crate::preview::{MAX_BYTES, Start, read_start};

/// What `d` shows for one path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepoDiff {
    /// The path is in no git work tree.
    NotARepo,
    /// The repo has no commit yet, so there is no HEAD to diff against.
    NoCommits,
    /// Each changed file at or under the path, sorted by repo-relative path; `truncated`
    /// when the lines passed [`MAX_BYTES`] and the rest were left out.
    Files {
        files: Vec<FileDiff>,
        truncated: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDiff {
    /// Repo-relative.
    pub path: PathBuf,
    pub change: Change,
    pub body: Body,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Modified,
    Added,
    Deleted,
    Renamed { from: PathBuf },
    Untracked,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    Lines(Vec<DiffLine>),
    Binary,
}

/// One patch line, without its `+`/`-`/space marker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffLine {
    /// `@@ -a,b +c,d @@ context`, whole.
    Hunk(String),
    Added(String),
    Deleted(String),
    Context(String),
    /// `\ No newline at end of file`, `old mode …`/`new mode …`, or a read failure.
    Note(String),
}

/// The diff of `path` against HEAD, staged and unstaged changes together, with untracked
/// files as wholly added; `Ok(None)` once `stop` returns true.
///
/// # Errors
///
/// When `git diff-index` or `git ls-files` fails inside a work tree with commits.
pub fn read(
    path: &Path,
    git: GitRunner,
    stop: &dyn Fn() -> bool,
) -> anyhow::Result<Option<RepoDiff>> {
    let (dir, name) = if path.is_dir() {
        (path, None)
    } else {
        (path.parent().unwrap_or(path), path.file_name())
    };

    // --no-optional-locks: a rewritten index reaches the watcher as a git change and asks for
    // another read.
    let Ok(prefix) = git(dir, &["--no-optional-locks", "rev-parse", "--show-prefix"]) else {
        return Ok(Some(RepoDiff::NotARepo));
    };
    let prefix = path_from(prefix.strip_suffix(b"\n").unwrap_or(&prefix));
    let target = name.map_or_else(|| prefix.clone(), |name| prefix.join(name));

    // ponytail: an unborn branch shows a notice; diff against the empty tree if wanted.
    if git(
        dir,
        &[
            "--no-optional-locks",
            "rev-parse",
            "--verify",
            "--quiet",
            "HEAD",
        ],
    )
    .is_err()
    {
        return Ok(Some(RepoDiff::NoCommits));
    }

    // Plumbing: porcelain diff refreshes the index even under --no-optional-locks.
    let name_status = git(
        dir,
        &[
            "--no-optional-locks",
            "diff-index",
            "-z",
            "--name-status",
            "-M",
            "HEAD",
            "--",
        ],
    )?;
    let mut files = Vec::new();
    // ponytail: one diff-index call per changed file; batch them if a folder with hundreds of
    // changes lags.
    for (change, path) in parse_name_status(&name_status) {
        let from = match &change {
            Change::Renamed { from } => Some(from.as_path()),
            _ => None,
        };
        if !path.starts_with(&target) && !from.is_some_and(|from| from.starts_with(&target)) {
            continue;
        }
        if stop() {
            return Ok(None);
        }
        let body = tracked_body(dir, git, &path, from)?;
        if change == Change::Modified && body == Body::Lines(Vec::new()) {
            // Only the stat changed.
            continue;
        }
        files.push(FileDiff { path, change, body });
    }

    let pathspec = name.map(|name| format!(":(literal){}", name.to_string_lossy()));
    let mut args = vec![
        "--no-optional-locks",
        "ls-files",
        "--others",
        "--exclude-standard",
        "-z",
    ];
    if let Some(pathspec) = &pathspec {
        args.extend(["--", pathspec]);
    }
    let untracked = git(dir, &args)?;
    for rel in untracked.split(|&b| b == 0).filter(|rel| !rel.is_empty()) {
        if stop() {
            return Ok(None);
        }
        let rel = path_from(rel);
        files.push(FileDiff {
            path: prefix.join(&rel),
            change: Change::Untracked,
            body: untracked_body(&dir.join(&rel)),
        });
    }

    files.sort_by(|a, b| a.path.cmp(&b.path));
    let (files, truncated) = within_max_bytes(files);

    Ok(Some(RepoDiff::Files { files, truncated }))
}

/// `git diff-index -z --name-status -M` output, repo-relative; statuses other than
/// modified, type-changed, added, deleted and renamed are skipped.
#[must_use]
pub fn parse_name_status(output: &[u8]) -> Vec<(Change, PathBuf)> {
    let mut entries = Vec::new();

    let mut fields = output.split(|&b| b == 0);
    while let Some(status) = fields.next() {
        let change = match status.first() {
            None => continue,
            Some(b'R' | b'C') => {
                let from = path_from(fields.next().unwrap_or_default());
                let to = path_from(fields.next().unwrap_or_default());
                if status[0] == b'R' {
                    entries.push((Change::Renamed { from }, to));
                }
                continue;
            }
            Some(b'M' | b'T') => Change::Modified,
            Some(b'A') => Change::Added,
            Some(b'D') => Change::Deleted,
            Some(_) => {
                fields.next();
                continue;
            }
        };
        entries.push((change, path_from(fields.next().unwrap_or_default())));
    }

    entries
}

/// One file's `git diff-index -p` output: file meta before the first hunk is dropped, except
/// mode lines (kept as notes) and git's binary notice.
#[must_use]
pub fn parse_patch(patch: &[u8]) -> Body {
    let mut lines = Vec::new();
    let mut in_hunks = false;

    let patch = patch.strip_suffix(b"\n").unwrap_or(patch);
    for line in patch.split(|&b| b == b'\n').filter(|_| !patch.is_empty()) {
        let line = String::from_utf8_lossy(line);
        if line.starts_with("@@") {
            in_hunks = true;
        }
        if !in_hunks {
            if line.starts_with("Binary files ") && line.ends_with(" differ") {
                return Body::Binary;
            }
            if line.starts_with("old mode ") || line.starts_with("new mode ") {
                lines.push(DiffLine::Note(line.into_owned()));
            }
            continue;
        }
        let rest = line.get(1..).unwrap_or_default().to_owned();
        lines.push(match line.as_bytes().first() {
            Some(b'@') => DiffLine::Hunk(line.into_owned()),
            Some(b'+') => DiffLine::Added(rest),
            Some(b'-') => DiffLine::Deleted(rest),
            Some(b'\\') => DiffLine::Note(line.into_owned()),
            _ => DiffLine::Context(rest),
        });
    }

    Body::Lines(lines)
}

/// The patch of one changed tracked file; a rename names both paths so git pairs them.
fn tracked_body(
    dir: &Path,
    git: GitRunner,
    path: &Path,
    from: Option<&Path>,
) -> anyhow::Result<Body> {
    // ponytail: GitRunner takes &str arguments; widen it to OsStr if non-UTF-8 paths matter.
    let pathspec = |path: &Path| path.to_str().map(|path| format!(":(top,literal){path}"));
    let (Some(to), Some(from)) = (
        pathspec(path),
        from.map_or(Some(None), |from| pathspec(from).map(Some)),
    ) else {
        return Ok(Body::Lines(vec![DiffLine::Note(
            "can't diff a path that is not UTF-8".into(),
        )]));
    };

    let mut args = vec![
        "--no-optional-locks",
        "diff-index",
        "-p",
        "-M",
        "HEAD",
        "--",
        &to,
    ];
    args.extend(from.as_deref());
    Ok(parse_patch(&git(dir, &args)?))
}

/// An untracked file as a patch that adds every line.
fn untracked_body(file: &Path) -> Body {
    let text = match File::open(file).and_then(|mut file| read_start(&mut file)) {
        Ok(Start::Binary) => return Body::Binary,
        Ok(Start::Text { text, .. }) => text,
        Err(error) => return Body::Lines(vec![DiffLine::Note(error.kind().to_string())]),
    };

    let added: Vec<_> = text
        .lines()
        .map(|line| DiffLine::Added(line.to_owned()))
        .collect();
    if added.is_empty() {
        return Body::Lines(added);
    }
    let hunk = match added.len() {
        1 => "@@ -0,0 +1 @@".to_owned(),
        n => format!("@@ -0,0 +1,{n} @@"),
    };

    Body::Lines(std::iter::once(DiffLine::Hunk(hunk)).chain(added).collect())
}

/// The files whose lines fit in [`MAX_BYTES`], the one that crosses it cut at a line, and
/// whether anything was left out.
fn within_max_bytes(files: Vec<FileDiff>) -> (Vec<FileDiff>, bool) {
    let mut budget = MAX_BYTES;
    let mut kept = Vec::with_capacity(files.len());

    for mut file in files {
        if let Body::Lines(lines) = &mut file.body {
            let fits = lines
                .iter()
                .take_while(|line| {
                    let len = line_len(line);
                    let fits = len <= budget;
                    if fits {
                        budget -= len;
                    }
                    fits
                })
                .count();
            if fits < lines.len() {
                lines.truncate(fits);
                kept.push(file);
                return (kept, true);
            }
        }
        kept.push(file);
    }

    (kept, false)
}

fn line_len(line: &DiffLine) -> usize {
    match line {
        DiffLine::Hunk(text)
        | DiffLine::Added(text)
        | DiffLine::Deleted(text)
        | DiffLine::Context(text)
        | DiffLine::Note(text) => text.len() + 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_name_status_records() {
        let output =
            b"M\0src/main.rs\0R100\0old name.txt\0new name.txt\0D\0gone.txt\0X\0odd\0A\0new.rs\0";

        assert_eq!(
            parse_name_status(output),
            vec![
                (Change::Modified, PathBuf::from("src/main.rs")),
                (
                    Change::Renamed {
                        from: PathBuf::from("old name.txt")
                    },
                    PathBuf::from("new name.txt")
                ),
                (Change::Deleted, PathBuf::from("gone.txt")),
                (Change::Added, PathBuf::from("new.rs")),
            ]
        );
    }

    #[test]
    fn parses_a_patch_dropping_file_meta() {
        let patch = b"diff --git a/x b/x\n\
old mode 100644\n\
new mode 100755\n\
index 1..2\n\
--- a/x\n\
+++ b/x\n\
@@ -1,2 +1,2 @@ fn\n\x20keep\n\
--- a dashed line\n\
+new\n\
\\ No newline at end of file\n";

        assert_eq!(
            parse_patch(patch),
            Body::Lines(vec![
                DiffLine::Note("old mode 100644".into()),
                DiffLine::Note("new mode 100755".into()),
                DiffLine::Hunk("@@ -1,2 +1,2 @@ fn".into()),
                DiffLine::Context("keep".into()),
                DiffLine::Deleted("-- a dashed line".into()),
                DiffLine::Added("new".into()),
                DiffLine::Note("\\ No newline at end of file".into()),
            ])
        );
    }

    #[test]
    fn parses_a_binary_patch() {
        let patch = b"diff --git a/b.bin b/b.bin\nindex 1..2 100644\nBinary files a/b.bin and b/b.bin differ\n";

        assert_eq!(parse_patch(patch), Body::Binary);
    }

    #[test]
    fn parses_an_empty_patch_as_no_lines() {
        assert_eq!(parse_patch(b""), Body::Lines(vec![]));
    }
}
