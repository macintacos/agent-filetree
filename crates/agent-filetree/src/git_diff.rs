//! Reads a file's or folder's git diff against HEAD, with plumbing only so the index stays
//! untouched.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::git_status::{GitRunner, path_from, show_prefix};
use crate::preview::{DiffGroups, MAX_BYTES, Start, cut_at_max, read_start};

/// The changes to read: those at or under `path`, a file or a folder, in the order `groups`
/// gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiffScope<'a> {
    pub path: &'a Path,
    pub groups: DiffGroups,
}

/// The built-in diff of one path, shown when no diff pager draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepoDiff {
    /// The path is in no git work tree.
    NotARepo,
    /// The repo has no commit yet, so there is no HEAD to diff against.
    NoCommits,
    /// Each changed file at or under the path, in the order its [`DiffScope`] gives;
    /// `truncated` when the lines passed [`MAX_BYTES`] and the rest were left out.
    Files {
        files: Vec<FileDiff>,
        truncated: bool,
    },
}

/// One changed file at or under the diffed path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDiff {
    /// Repo-relative; a rename's new path.
    pub path: PathBuf,
    pub change: Change,
    pub body: Body,
}

/// How the file differs from HEAD.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Modified,
    /// New in the index.
    Added,
    Deleted,
    /// `from` is repo-relative.
    Renamed {
        from: PathBuf,
    },
    /// Not in the index; the body is the whole file as added.
    Untracked,
}

/// The file's hunks, or why there are none; `Lines` is empty for a rename with no content
/// change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    Lines(Vec<DiffLine>),
    Binary,
    /// An untracked file that could not be read.
    Unreadable(io::ErrorKind),
    /// An untracked path that is neither a regular file nor a symlink.
    NotAFile,
    /// A path `GitRunner`'s `&str` arguments cannot carry.
    NotUtf8,
}

/// One patch line, without its `+`/`-`/space marker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffLine {
    /// `@@ -a,b +c,d @@ context`, whole.
    Hunk(String),
    Added(String),
    Deleted(String),
    Context(String),
    /// `\ No newline at end of file`, `old mode …` or `new mode …`.
    Note(String),
}

/// The diff of `scope` against HEAD, staged and unstaged changes together, with untracked
/// files as wholly added; `Ok(None)` once `stop` returns true.
///
/// Costs four git calls to list the changes, then one per changed tracked file, in `scope`'s
/// order until [`MAX_BYTES`] of lines are read.
///
/// # Errors
///
/// When `git diff-index` or `git ls-files` fails inside a work tree with commits.
pub fn read(
    scope: DiffScope<'_>,
    git: GitRunner,
    stop: &dyn Fn() -> bool,
) -> anyhow::Result<Option<RepoDiff>> {
    let (dir, prefix, entries) = match list(scope, git)? {
        Listing::NotARepo => return Ok(Some(RepoDiff::NotARepo)),
        Listing::NoCommits => return Ok(Some(RepoDiff::NoCommits)),
        Listing::Changes {
            dir,
            prefix,
            entries,
        } => (dir, prefix, entries),
    };

    let mut files = Vec::new();
    let mut budget = MAX_BYTES;
    let mut truncated = false;
    for (path, change) in entries {
        if budget == 0 {
            truncated = true;
            break;
        }
        if stop() {
            return Ok(None);
        }

        let (mut body, cut) = if change == Change::Untracked {
            let rel = path.strip_prefix(&prefix).unwrap_or(&path);
            untracked_body(&dir.join(rel))
        } else {
            let from = match &change {
                Change::Renamed { from } => Some(from.as_path()),
                _ => None,
            };
            (tracked_body(dir, git, &path, from)?, false)
        };
        if change == Change::Modified && body == Body::Lines(Vec::new()) {
            // Only the stat changed.
            continue;
        }

        let budget_left = fit_to_budget(&mut body, budget);
        truncated |= cut || budget_left.is_none();
        files.push(FileDiff { path, change, body });
        let Some(budget_left) = budget_left else {
            break;
        };
        budget = budget_left;
    }

    Ok(Some(RepoDiff::Files { files, truncated }))
}

/// What `git diff HEAD` would hand a pager for one path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepoPatch {
    /// The path is in no git work tree.
    NotARepo,
    /// The repo has no commit yet, so there is no HEAD to diff against.
    NoCommits,
    /// Each changed file's patch at or under the path, in the order its [`DiffScope`] gives;
    /// `truncated` when it passed [`MAX_BYTES`] and was cut after the last line break within
    /// them.
    Patch { text: Vec<u8>, truncated: bool },
}

/// The unified diff `git diff HEAD` would hand a pager for `scope`, with untracked files as
/// new and git's colours when `color.diff` gives them to a pager; `Ok(None)` once `stop`
/// returns true. Plumbing only, so the index stays untouched.
///
/// Costs five git calls, then one per changed tracked file, in `scope`'s order until
/// [`MAX_BYTES`] are read.
///
/// # Errors
///
/// When `git diff-index` or `git ls-files` fails inside a work tree with commits.
pub fn read_patch(
    scope: DiffScope<'_>,
    git: GitRunner,
    stop: &dyn Fn() -> bool,
) -> anyhow::Result<Option<RepoPatch>> {
    let (dir, prefix, entries) = match list(scope, git)? {
        Listing::NotARepo => return Ok(Some(RepoPatch::NotARepo)),
        Listing::NoCommits => return Ok(Some(RepoPatch::NoCommits)),
        Listing::Changes {
            dir,
            prefix,
            entries,
        } => (dir, prefix, entries),
    };

    // `true`: what git decides for a pager, whose output it treats as a terminal.
    let color = match git(dir, &["config", "--get-colorbool", "color.diff", "true"]) {
        Ok(answer) if answer.starts_with(b"true") => PatchColor::Always,
        _ => PatchColor::Never,
    };

    let mut text = Vec::new();
    let mut cut = false;
    for (path, change) in entries {
        if text.len() > MAX_BYTES {
            break;
        }
        if stop() {
            return Ok(None);
        }

        if change == Change::Untracked {
            let rel = path.strip_prefix(&prefix).unwrap_or(&path);
            let (added, file_cut) = untracked_patch(&dir.join(rel), &path, color);
            text.extend(added);
            cut |= file_cut;
            continue;
        }
        let from = match &change {
            Change::Renamed { from } => Some(from.as_path()),
            _ => None,
        };
        if let Some(args) = diff_index_args(&path, from, color) {
            text.extend(git(
                dir,
                &args.iter().map(String::as_str).collect::<Vec<_>>(),
            )?);
        }
    }

    let truncated = cut_at_max(&mut text) || cut;
    Ok(Some(RepoPatch::Patch { text, truncated }))
}

/// Whether a patch carries git's colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PatchColor {
    Always,
    Never,
}

impl PatchColor {
    fn flag(self) -> &'static str {
        match self {
            PatchColor::Always => "--color=always",
            PatchColor::Never => "--color=never",
        }
    }

    /// `text` in the SGR colour `sgr`, as git paints a patch line's parts.
    fn paint(self, sgr: &str, text: &str) -> String {
        match self {
            PatchColor::Always => format!("\x1b[{sgr}m{text}\x1b[m"),
            PatchColor::Never => text.to_owned(),
        }
    }
}

/// The changed files at or under a path, or why it has none to list.
enum Listing<'a> {
    NotARepo,
    NoCommits,
    /// `entries` are repo-relative, in the order the [`DiffScope`] gives; `dir` is the path's
    /// [`folder`], and `prefix` is `dir`'s path from the work tree's root.
    Changes {
        dir: &'a Path,
        prefix: PathBuf,
        entries: Vec<(PathBuf, Change)>,
    },
}

/// The folder git reads `path`'s diff in: `path` for a folder, else its nearest ancestor
/// that is one, since a deleted file's own folder may be gone too.
#[must_use]
pub fn folder(path: &Path) -> &Path {
    let is_dir = fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir());
    if is_dir {
        return path;
    }

    // Follows symlinks, so a repo opened through a symlinked root is still found.
    path.ancestors()
        .skip(1)
        .find(|dir| dir.is_dir())
        .unwrap_or(path)
}

/// The tracked and untracked files in `scope` that differ from HEAD.
fn list(scope: DiffScope<'_>, git: GitRunner) -> anyhow::Result<Listing<'_>> {
    let DiffScope { path, groups } = scope;
    let dir = folder(path);
    let below = path
        .strip_prefix(dir)
        .ok()
        .filter(|below| !below.as_os_str().is_empty());

    let Some(prefix) = show_prefix(dir, git) else {
        return Ok(Listing::NotARepo);
    };
    let target = below.map_or_else(|| prefix.clone(), |below| prefix.join(below));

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
        return Ok(Listing::NoCommits);
    }

    let mut entries = tracked(dir, git, &target)?;
    entries.extend(untracked(dir, git, &prefix, below)?);
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    if groups == DiffGroups::Kind {
        // Stable, so each group keeps path order.
        entries.sort_by_cached_key(|(path, _)| is_test_or_generated(path));
    }

    Ok(Listing::Changes {
        dir,
        prefix,
        entries,
    })
}

/// Whether the repo-relative `path` is a test, a build output or a generated file, by
/// claude-code-filetree's list of names, matched case-sensitively. `docs/behaviour.md` §
/// The diff and the file repeats the list for users, so change both.
fn is_test_or_generated(path: &Path) -> bool {
    let in_test_or_build_folder = path.parent().into_iter().flatten().any(|folder| {
        matches!(
            folder.to_str(),
            Some("dist" | "build" | "out" | "test" | "tests" | "__tests__" | "__snapshots__")
        )
    });
    let has_generated_extension = matches!(
        path.extension().and_then(OsStr::to_str),
        Some("lock" | "snap")
    );
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let is_lockfile = matches!(
        &*name,
        "package-lock.json" | "npm-shrinkwrap.json" | "pnpm-lock.yaml" | "bun.lockb" | "go.sum"
    );
    let has_test_or_minified_infix = [".min.", ".test.", "_test."].iter().any(|infix| {
        name.split_once(infix)
            .is_some_and(|(_, rest)| !rest.is_empty())
    });

    in_test_or_build_folder || has_generated_extension || is_lockfile || has_test_or_minified_infix
}

/// The changed tracked files at or under `target`, or renamed from under it.
fn tracked(dir: &Path, git: GitRunner, target: &Path) -> anyhow::Result<Vec<(PathBuf, Change)>> {
    // Repo-wide, then filtered: a pathspec would hide a rename's other side from -M.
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

    Ok(parse_name_status(&name_status)
        .into_iter()
        .filter(|(change, path)| {
            path.starts_with(target)
                || matches!(change, Change::Renamed { from } if from.starts_with(target))
        })
        .map(|(change, path)| (path, change))
        .collect())
}

/// The untracked files under `dir`, or only the one at `below`, a path relative to `dir`;
/// repo-relative.
fn untracked(
    dir: &Path,
    git: GitRunner,
    prefix: &Path,
    below: Option<&Path>,
) -> anyhow::Result<Vec<(PathBuf, Change)>> {
    // ls-files lists only under its working folder, relative to it, so a folder needs no
    // pathspec and a file's is filtered here, which also takes names that are not UTF-8.
    let output = git(
        dir,
        &[
            "--no-optional-locks",
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
        ],
    )?;

    Ok(output
        .split(|&b| b == 0)
        // A trailing `/` marks a nested repo.
        .filter(|rel| !rel.is_empty() && !rel.ends_with(b"/"))
        .map(path_from)
        .filter(|rel| below.is_none_or(|below| rel == below))
        .map(|rel| (prefix.join(rel), Change::Untracked))
        .collect())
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
            Some(b'R') => Change::Renamed {
                from: path_from(fields.next().unwrap_or_default()),
            },
            // Copies are skipped.
            Some(b'C') => {
                fields.next();
                fields.next();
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

/// One file's `git diff-index -p` output: file meta before each section's first hunk is
/// dropped, except mode lines (kept as notes) and git's binary notice.
#[must_use]
pub fn parse_patch(patch: &[u8]) -> Body {
    let mut lines = Vec::new();
    let mut in_hunks = false;

    let patch = String::from_utf8_lossy(patch);
    for line in patch.split_terminator('\n') {
        // A type change is two sections, a deletion then an addition.
        if line.starts_with("diff --git ") {
            in_hunks = false;
            continue;
        }
        if line.starts_with("@@") {
            in_hunks = true;
        }
        if !in_hunks {
            if line.starts_with("Binary files ") && line.ends_with(" differ") {
                return Body::Binary;
            }
            if line.starts_with("old mode ") || line.starts_with("new mode ") {
                lines.push(DiffLine::Note(line.to_owned()));
            }
            continue;
        }
        lines.push(if line.starts_with('@') {
            DiffLine::Hunk(line.to_owned())
        } else if line.starts_with('\\') {
            DiffLine::Note(line.to_owned())
        } else if let Some(rest) = line.strip_prefix('+') {
            DiffLine::Added(rest.to_owned())
        } else if let Some(rest) = line.strip_prefix('-') {
            DiffLine::Deleted(rest.to_owned())
        } else {
            DiffLine::Context(line.get(1..).unwrap_or_default().to_owned())
        });
    }

    Body::Lines(lines)
}

/// The patch of one changed tracked file.
fn tracked_body(
    dir: &Path,
    git: GitRunner,
    path: &Path,
    from: Option<&Path>,
) -> anyhow::Result<Body> {
    let Some(args) = diff_index_args(path, from, PatchColor::Never) else {
        return Ok(Body::NotUtf8);
    };

    // ponytail: run_git buffers the whole patch before the budget cuts it; stream it if one
    // huge file's diff matters.
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    Ok(parse_patch(&git(dir, &args)?))
}

/// `git diff-index -p` arguments for one changed tracked file; a rename names both paths so
/// git pairs them. `None` for a path `GitRunner`'s `&str` arguments cannot carry.
fn diff_index_args(path: &Path, from: Option<&Path>, color: PatchColor) -> Option<Vec<String>> {
    // ponytail: GitRunner takes &str arguments; widen it to OsStr if non-UTF-8 paths matter.
    let pathspecs = std::iter::once(path)
        .chain(from)
        .map(|path| path.to_str().map(|path| format!(":(top,literal){path}")))
        .collect::<Option<Vec<_>>>()?;

    let mut args: Vec<String> = [
        "--no-optional-locks",
        "diff-index",
        "-p",
        "-M",
        color.flag(),
        "HEAD",
        "--",
    ]
    .map(String::from)
    .into();
    args.extend(pathspecs);
    Some(args)
}

/// An untracked file's patch as `git diff --no-index /dev/null <file>` prints it, at `path`,
/// less the `index` line, which needs the blob's hash; nothing past its header for a file
/// that can't be read, isn't UTF-8, or isn't a regular file or a symlink; and whether the
/// file was cut.
// ponytail: an added line takes git's default green whole; read `color.diff.*` and mark
// whitespace errors if a pager ever shows the difference.
fn untracked_patch(file: &Path, path: &Path, color: PatchColor) -> (Vec<u8>, bool) {
    let name = path.to_string_lossy();
    let meta = |text: &str| color.paint(META, text);
    let mode = match fs::symlink_metadata(file) {
        Ok(meta) if meta.is_symlink() => "120000",
        Ok(meta) if meta.permissions().mode() & 0o111 != 0 => "100755",
        _ => "100644",
    };

    let mut lines = vec![
        meta(&format!("diff --git a/{name} b/{name}")),
        meta(&format!("new file mode {mode}")),
    ];
    let (body, cut) = untracked_body(file);
    match body {
        Body::Binary => lines.push(format!("Binary files /dev/null and b/{name} differ")),
        Body::Lines(body) if !body.is_empty() => {
            lines.push(meta("--- /dev/null"));
            lines.push(meta(&format!("+++ b/{name}")));
            lines.extend(body.iter().map(|line| new_file_line(line, color)));
        }
        Body::Lines(_) | Body::Unreadable(_) | Body::NotAFile | Body::NotUtf8 => {}
    }

    let mut text = lines.join("\n").into_bytes();
    text.push(b'\n');
    (text, cut)
}

/// `color.diff.meta`'s default.
const META: &str = "1";
/// `color.diff.frag`'s default.
const FRAG: &str = "36";
/// `color.diff.new`'s default.
const NEW: &str = "32";
/// `color.diff.old`'s default.
const OLD: &str = "31";

/// One line of a new file's patch, painted as git paints it.
fn new_file_line(line: &DiffLine, color: PatchColor) -> String {
    match line {
        DiffLine::Hunk(text) => color.paint(FRAG, text),
        DiffLine::Added(text) if text.is_empty() => color.paint(NEW, "+"),
        DiffLine::Added(text) => color.paint(NEW, "+") + &color.paint(NEW, text),
        DiffLine::Deleted(text) => color.paint(OLD, "-") + &color.paint(OLD, text),
        DiffLine::Context(text) => format!(" {text}"),
        // A lone reset matches git's bytes, which
        // `an_untracked_file_patches_as_git_diffs_a_new_file` compares.
        DiffLine::Note(text) => match color {
            PatchColor::Always => format!("{text}\x1b[m"),
            PatchColor::Never => text.clone(),
        },
    }
}

/// An untracked path as a patch that adds every line, and whether the file was cut.
fn untracked_body(file: &Path) -> (Body, bool) {
    let meta = match fs::symlink_metadata(file) {
        Ok(meta) => meta,
        Err(error) => return (Body::Unreadable(error.kind()), false),
    };
    if meta.is_symlink() {
        return match fs::read_link(file) {
            Ok(target) => (
                Body::Lines(vec![
                    DiffLine::Hunk("@@ -0,0 +1 @@".into()),
                    DiffLine::Added(target.to_string_lossy().into_owned()),
                    DiffLine::Note("\\ No newline at end of file".into()),
                ]),
                false,
            ),
            Err(error) => (Body::Unreadable(error.kind()), false),
        };
    }
    if !meta.is_file() {
        return (Body::NotAFile, false);
    }

    let (text, truncated) = match File::open(file).and_then(|mut file| read_start(&mut file)) {
        Ok(Start::Binary) => return (Body::Binary, false),
        Ok(Start::Text { text, truncated }) => (text, truncated),
        Err(error) => return (Body::Unreadable(error.kind()), false),
    };

    let added: Vec<_> = text
        .lines()
        .map(|line| DiffLine::Added(line.to_owned()))
        .collect();
    if added.is_empty() {
        return (Body::Lines(added), truncated);
    }
    let hunk = match added.len() {
        1 => "@@ -0,0 +1 @@".to_owned(),
        n => format!("@@ -0,0 +1,{n} @@"),
    };

    let lines = std::iter::once(DiffLine::Hunk(hunk)).chain(added).collect();
    (Body::Lines(lines), truncated)
}

/// The budget `body`'s lines leave, or `None` when they did not fit and were cut at the
/// last line that did.
fn fit_to_budget(body: &mut Body, mut budget: usize) -> Option<usize> {
    let Body::Lines(lines) = body else {
        return Some(budget);
    };

    for (index, line) in lines.iter().enumerate() {
        let Some(left) = budget.checked_sub(line_len(line)) else {
            lines.truncate(index);
            return None;
        };
        budget = left;
    }

    Some(budget)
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
    fn parses_a_type_change_as_one_section_after_another() {
        let patch = b"diff --git a/typed.txt b/typed.txt\n\
deleted file mode 100644\n\
index 1..0\n\
--- a/typed.txt\n\
+++ /dev/null\n\
@@ -1,2 +0,0 @@\n\
-one\n\
-two\n\
diff --git a/typed.txt b/typed.txt\n\
new file mode 120000\n\
index 0000000..aa1fcfd\n\
--- /dev/null\n\
+++ b/typed.txt\n\
@@ -0,0 +1 @@\n\
+other.txt\n\
\\ No newline at end of file\n";

        assert_eq!(
            parse_patch(patch),
            Body::Lines(vec![
                DiffLine::Hunk("@@ -1,2 +0,0 @@".into()),
                DiffLine::Deleted("one".into()),
                DiffLine::Deleted("two".into()),
                DiffLine::Hunk("@@ -0,0 +1 @@".into()),
                DiffLine::Added("other.txt".into()),
                DiffLine::Note("\\ No newline at end of file".into()),
            ])
        );
    }

    #[test]
    fn a_body_that_fits_spends_its_bytes() {
        let mut body = Body::Lines(vec![
            DiffLine::Hunk("@@".into()),
            DiffLine::Added("ab".into()),
        ]);

        assert_eq!(fit_to_budget(&mut body, 7), Some(1));
    }

    #[test]
    fn a_body_over_budget_is_cut_at_a_line() {
        let mut body = Body::Lines(vec![
            DiffLine::Hunk("@@".into()),
            DiffLine::Added("ab".into()),
        ]);

        assert_eq!(fit_to_budget(&mut body, 5), None);
        assert_eq!(body, Body::Lines(vec![DiffLine::Hunk("@@".into())]));
    }

    #[test]
    fn tells_tests_and_generated_files_by_path() {
        let cases = [
            ("Cargo.lock", true),
            ("web/package-lock.json", true),
            ("go.sum", true),
            ("src/snapshots/a.snap", true),
            ("tests/it/main.rs", true),
            ("web/dist/app.js", true),
            ("web/app.min.js", true),
            ("web/app.test.ts", true),
            ("pkg/store_test.go", true),
            ("web/build/app.js", true),
            ("web/out/app.js", true),
            ("test/a.rs", true),
            ("web/__tests__/a.txt", true),
            ("web/__snapshots__/a.txt", true),
            ("web/npm-shrinkwrap.json", true),
            ("web/pnpm-lock.yaml", true),
            ("web/bun.lockb", true),
            ("web/app.test.", false),
            ("src/main.rs", false),
            ("src/out.rs", false),
            ("src/contest.rs", false),
            ("tests", false),
            ("latest.test", false),
            ("testing/a.rs", false),
        ];

        for (path, expected) in cases {
            assert_eq!(is_test_or_generated(Path::new(path)), expected, "{path}");
        }
    }

    #[test]
    fn parses_an_empty_patch_as_no_lines() {
        assert_eq!(parse_patch(b""), Body::Lines(vec![]));
    }
}
