//! Reads the git diff of a file, a folder or a whole work tree against a commit, with plumbing only
//! so the index stays untouched.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::git_status::{GitRunner, path_from, show_prefix};
use crate::preview::{DiffGroups, MAX_BYTES, Start, read_start};
use crate::review::Base;

/// Where the branch checked out in one work tree started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeBase {
    /// The top of the work tree.
    pub root: PathBuf,
    pub base: Base,
}

/// The changes to read: those at or under `path`, a file or a folder, since the branch of its work
/// tree started, in the order `groups` gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiffScope<'a> {
    pub path: &'a Path,
    /// A base found before, which git is not asked for again when `path` is in its work tree.
    pub known: Option<&'a TreeBase>,
    pub groups: DiffGroups,
}

/// The diff of one path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepoDiff {
    /// The path is in no git work tree.
    NotARepo,
    /// The repo has no commit yet, so there is no HEAD to diff against.
    NoCommits,
    /// Each changed file at or under the path, in the order its [`DiffScope`] gives;
    /// `truncated` when the lines passed [`MAX_BYTES`] and the rest were left out. `base` is the
    /// [`Base::name`] of what they are against.
    Files {
        files: Vec<FileDiff>,
        truncated: bool,
        base: Option<String>,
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

/// How the file differs from the commit it is compared with.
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

/// The diff of `scope`, committed, staged and unstaged changes together, with untracked files as
/// wholly added; `Ok(None)` once `stop` returns true.
///
/// Costs three git calls to list the changes, then one per changed tracked file, in `scope`'s
/// order until [`MAX_BYTES`] of lines are read. Finding a base that is not known costs about ten
/// more.
///
/// # Errors
///
/// When `git diff-index` or `git ls-files` fails inside a work tree with commits.
pub fn read(
    scope: DiffScope<'_>,
    git: GitRunner,
    stop: &dyn Fn() -> bool,
) -> anyhow::Result<Option<RepoDiff>> {
    let (dir, prefix, base, entries) = match list(scope, git)? {
        Listing::NotARepo => return Ok(Some(RepoDiff::NotARepo)),
        Listing::NoCommits => return Ok(Some(RepoDiff::NoCommits)),
        Listing::Changes {
            dir,
            prefix,
            base,
            entries,
        } => (dir, prefix, base, entries),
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

        let source = Source {
            dir,
            prefix: &prefix,
            base: &base.commit,
            git,
        };
        let (mut body, cut) = body_of(source, &path, &change)?;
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

    Ok(Some(RepoDiff::Files {
        files,
        truncated,
        base: base.name,
    }))
}

/// The diff of the whole work tree at `root` against the commit `base`, whether committed since or
/// not, with untracked files as wholly added, in path order; `Ok(None)` once `stop` returns true.
/// Each file is read up to [`MAX_BYTES`] of lines, then ends in a note that says so.
///
/// Costs two git calls, and one more for each file that left the index but not the disk, or whose
/// name git quotes.
///
/// # Errors
///
/// When `git diff-index` or `git ls-files` fails.
pub fn read_since(
    root: &Path,
    base: &str,
    git: GitRunner,
    stop: &dyn Fn() -> bool,
) -> anyhow::Result<Option<Vec<ChangedFile>>> {
    let source = Source {
        dir: root,
        prefix: Path::new(""),
        base,
        git,
    };
    let output = git(
        root,
        &[
            "--no-optional-locks",
            "-c",
            "core.quotePath=false",
            "diff-index",
            "-p",
            "--raw",
            "-z",
            "-M",
            "--full-index",
            "--no-ext-diff",
            "--color=never",
            base,
            "--",
        ],
    )?;
    let (entries, sections) = split_raw_and_patch(&output);
    let mut untracked: BTreeSet<_> = untracked(root, git, Path::new(""), None)?
        .into_iter()
        .map(|(path, _)| path)
        .collect();

    let mut files = Vec::new();
    for (mut change, path) in entries {
        if stop() {
            return Ok(None);
        }

        let patch = if change == Change::Deleted && untracked.contains(&path) {
            let Some(patch) = rewritten_patch(source, &path) else {
                continue;
            };
            untracked.remove(&path);
            change = Change::Modified;
            Some(patch)
        } else {
            patch_since(source, &path, &change, &sections)?
        };
        files.extend(tracked_since(path, change, patch.as_deref()));
    }
    for path in untracked {
        if stop() {
            return Ok(None);
        }

        files.push(untracked_since(root, path));
    }
    if stop() {
        return Ok(None);
    }
    files.sort_by(|a, b| a.diff.path.cmp(&b.diff.path));

    Ok(Some(files))
}

/// One file [`read_since`] found changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    pub diff: FileDiff,
    /// Tells the file's content from its next when the diff has no lines to: the blob IDs git
    /// gives, or an untracked file's size and time of change.
    pub version: String,
}

/// Where a diff is read from, and against what.
#[derive(Clone, Copy)]
struct Source<'a> {
    /// The folder git runs in.
    dir: &'a Path,
    /// `dir`'s path from the work tree's root.
    prefix: &'a Path,
    /// The commit to diff against.
    base: &'a str,
    git: GitRunner,
}

/// The sections of a patch by their `diff --git` line, those of one file together.
type Sections<'a> = HashMap<&'a [u8], Vec<u8>>;

/// What `git diff-index --raw -p -z` prints: the changed files, and their patch's sections. A file
/// of which only the stat changed has no section, so the two don't pair up in order.
fn split_raw_and_patch(output: &[u8]) -> (Vec<(Change, PathBuf)>, Sections<'_>) {
    // An empty record ends the list.
    let end = output.windows(2).position(|pair| pair == b"\0\0");
    let (raw, patch) = end.map_or((output, &[][..]), |end| {
        (&output[..end], &output[end + 2..])
    });

    let mut sections = Sections::new();
    let mut section: Option<&mut Vec<u8>> = None;
    // A line of content starts with a space, `+`, `-` or `\`.
    for line in patch.split_inclusive(|&byte| byte == b'\n') {
        if line.starts_with(b"diff --git ") {
            section = Some(sections.entry(line).or_default());
        }
        if let Some(section) = &mut section {
            section.extend_from_slice(line);
        }
    }

    (parse_name_status(raw), sections)
}

/// The patch of a tracked file: its own of `sections`, or read by itself when git quotes its name.
/// `None` for a path `GitRunner`'s `&str` arguments cannot carry.
fn patch_since<'a>(
    source: Source<'_>,
    path: &Path,
    change: &Change,
    sections: &'a Sections<'_>,
) -> anyhow::Result<Option<Cow<'a, [u8]>>> {
    let from = match change {
        Change::Renamed { from } => Some(from.as_path()),
        _ => None,
    };
    let [old, new] = [from.unwrap_or(path), path].map(|path| path.as_os_str().as_bytes());

    let is_quoted = |byte: &u8| byte.is_ascii_control() || matches!(byte, b'"' | b'\\');
    if old.iter().chain(new).any(is_quoted) {
        return Ok(tracked_patch(source, path, from)?.map(Cow::Owned));
    }

    let header = [b"diff --git a/", old, b" b/", new, b"\n"].concat();
    let own = sections.get(&*header).map_or(&[][..], Vec::as_slice);
    Ok(Some(Cow::Borrowed(own)))
}

/// The patch from the base's file to the one at `path` on disk, which the index doesn't have;
/// `None` when git can't read either.
fn rewritten_patch<'a>(source: Source<'_>, path: &Path) -> Option<Cow<'a, [u8]>> {
    let path = path.to_str()?;
    let blob = format!("{}:{path}", source.base);
    let pathspec = format!(":(top,literal){path}");

    // Porcelain, which reads the user's config: each flag overrides a setting that would change
    // what is parsed. A changed prefix is dropped with the file's meta.
    let printed = (source.git)(
        source.dir,
        &[
            "--no-optional-locks",
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--full-index",
            "-U3",
            &blob,
            "--",
            &pathspec,
        ],
    )
    .inspect_err(|error| {
        tracing::debug!(
            error = format!("{error:#}"),
            "file not compared with its base"
        );
    });

    printed.ok().map(Cow::Owned)
}

/// The tracked file that git `printed` the patch of, or could not be asked for by its path; `None`
/// when only its stat changed.
fn tracked_since(path: PathBuf, change: Change, printed: Option<&[u8]>) -> Option<ChangedFile> {
    let body = printed.map_or(Body::NotUtf8, parse_patch);
    if change == Change::Modified && body == Body::Lines(Vec::new()) {
        return None;
    }

    let blobs = printed
        .unwrap_or_default()
        .split(|&byte| byte == b'\n')
        .filter_map(|line| line.strip_prefix(b"index "))
        .map(String::from_utf8_lossy)
        .collect();

    Some(ChangedFile {
        diff: whole_file(path, change, body, false),
        version: blobs,
    })
}

/// The untracked file at `path` under `root`.
fn untracked_since(root: &Path, path: PathBuf) -> ChangedFile {
    let file = root.join(&path);
    let version = fs::symlink_metadata(&file).map_or_else(
        |_| String::new(),
        |meta| format!("{} {}.{}", meta.len(), meta.mtime(), meta.mtime_nsec()),
    );
    let (body, was_cut) = untracked_body(&file);

    ChangedFile {
        diff: whole_file(path, Change::Untracked, body, was_cut),
        version,
    }
}

/// The diff of one file, cut at [`MAX_BYTES`], with a note when that or its reading cut it.
fn whole_file(path: PathBuf, change: Change, mut body: Body, was_cut: bool) -> FileDiff {
    let fits = fit_to_budget(&mut body, MAX_BYTES).is_some() && !was_cut;
    if !fits && let Body::Lines(lines) = &mut body {
        lines.push(DiffLine::Note("the rest is over 1 MiB".into()));
    }

    FileDiff { path, change, body }
}

/// What changed in one file, and whether it was cut.
fn body_of(source: Source<'_>, path: &Path, change: &Change) -> anyhow::Result<(Body, bool)> {
    if change == &Change::Untracked {
        let rel = path.strip_prefix(source.prefix).unwrap_or(path);
        return Ok(untracked_body(&source.dir.join(rel)));
    }

    let from = match change {
        Change::Renamed { from } => Some(from.as_path()),
        _ => None,
    };
    Ok((tracked_body(source, path, from)?, false))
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
        base: Base,
        entries: Vec<(PathBuf, Change)>,
    },
}

/// The folder git reads `path`'s diff in: `path` for a folder, else its nearest ancestor
/// that is one, since a deleted file's own folder may be gone too.
fn folder(path: &Path) -> &Path {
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

/// The tracked and untracked files in `scope` that differ from its base.
fn list(scope: DiffScope<'_>, git: GitRunner) -> anyhow::Result<Listing<'_>> {
    let DiffScope {
        path,
        known,
        groups,
    } = scope;
    let dir = folder(path);
    let below = path
        .strip_prefix(dir)
        .ok()
        .filter(|below| !below.as_os_str().is_empty());

    let Some(prefix) = show_prefix(dir, git) else {
        return Ok(Listing::NotARepo);
    };
    let target = below.map_or_else(|| prefix.clone(), |below| prefix.join(below));

    // A path can be in a repo or a worktree of its own below the root.
    let base = match known.filter(|known| is_top(&known.root, dir, &prefix)) {
        Some(known) => Some(known.base.clone()),
        None => Base::of_work_tree(dir, git),
    };
    // ponytail: an unborn branch shows a notice; diff against the empty tree if wanted.
    let Some(base) = base else {
        return Ok(Listing::NoCommits);
    };

    let source = Source {
        dir,
        prefix: &prefix,
        base: &base.commit,
        git,
    };
    let mut entries = tracked(source, &target)?;
    entries.extend(untracked(dir, git, &prefix, below)?);
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    if groups == DiffGroups::Kind {
        // Stable, so each group keeps path order.
        entries.sort_by_cached_key(|(path, _)| is_test_or_generated(path));
    }

    Ok(Listing::Changes {
        dir,
        prefix,
        base,
        entries,
    })
}

/// Whether `root` is the top of the work tree that has `dir` at `prefix`.
fn is_top(root: &Path, dir: &Path, prefix: &Path) -> bool {
    // Git resolves the symlinks in a prefix, which the paths may go through.
    let (Ok(root), Ok(dir)) = (fs::canonicalize(root), fs::canonicalize(dir)) else {
        return false;
    };

    dir.ancestors().nth(prefix.components().count()) == Some(&*root)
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

/// The tracked files at or under `target`, or renamed from under it, that changed.
fn tracked(source: Source<'_>, target: &Path) -> anyhow::Result<Vec<(PathBuf, Change)>> {
    // Repo-wide, then filtered: a pathspec would hide a rename's other side from -M.
    // Plumbing: porcelain diff refreshes the index even under --no-optional-locks.
    let name_status = (source.git)(
        source.dir,
        &[
            "--no-optional-locks",
            "diff-index",
            "-z",
            "--name-status",
            "-M",
            source.base,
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

/// `git diff-index -z -M` output with `--name-status` or `--raw`, repo-relative; statuses other
/// than modified, type-changed, added, deleted and renamed are skipped.
#[must_use]
pub fn parse_name_status(output: &[u8]) -> Vec<(Change, PathBuf)> {
    let mut entries = Vec::new();

    let mut fields = output.split(|&b| b == 0);
    while let Some(record) = fields.next() {
        // `--raw` puts the modes and the blobs before the status.
        let status = record.rsplit(|&b| b == b' ').next().unwrap_or_default();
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

/// The diff of one changed tracked file.
fn tracked_body(source: Source<'_>, path: &Path, from: Option<&Path>) -> anyhow::Result<Body> {
    let printed = tracked_patch(source, path, from)?;
    Ok(printed.map_or(Body::NotUtf8, |patch| parse_patch(&patch)))
}

/// The patch of one changed tracked file. `None` for a path `GitRunner`'s `&str` arguments cannot
/// carry.
fn tracked_patch(
    source: Source<'_>,
    path: &Path,
    from: Option<&Path>,
) -> anyhow::Result<Option<Vec<u8>>> {
    let Some(args) = diff_index_args(source.base, path, from) else {
        return Ok(None);
    };

    // ponytail: run_git buffers the whole patch before the budget cuts it; stream it if one
    // huge file's diff matters.
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    (source.git)(source.dir, &args).map(Some)
}

/// `git diff-index -p` arguments for one tracked file changed since `base`; a rename names both
/// paths so git pairs them. `None` for a path `GitRunner`'s `&str` arguments cannot carry.
fn diff_index_args(base: &str, path: &Path, from: Option<&Path>) -> Option<Vec<String>> {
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
        "--color=never",
        base,
        "--",
    ]
    .map(String::from)
    .into();
    args.extend(pathspecs);
    Some(args)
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
