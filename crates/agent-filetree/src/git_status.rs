//! Reads git status for the tree: each path's status, line counts and the branch.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant, SystemTime};

use crate::tree::{GitStatus, RealFs, looks_binary, status_rank};
use crate::watch::git_dir;
use crate::worker::Worker;

mod pace;
mod since;

pub use pace::Attention;
use pace::Pace;
use since::WorkTree;
pub use since::{BranchStart, Since};

/// The most untracked files a read counts the lines of; past it none is counted, since part of
/// a folder's sum would read as the whole.
pub const MAX_COUNTED_FILES: usize = 1_000;

/// The largest untracked file, in bytes, whose lines are counted.
const MAX_COUNTED_BYTES: u64 = 1 << 20;

/// Runs git in a folder and returns its stdout, as [`crate::commits::run_git`] does.
pub type GitRunner = fn(&Path, &[&str]) -> anyhow::Result<Vec<u8>>;

/// One read of the repo holding the root: its branch, and each path's status and line counts,
/// root-relative.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    /// HEAD, its upstream's name and distance, and the count of changed entries.
    pub branch: Branch,
    /// Root-relative; a folder carries its strongest entry's status.
    pub statuses: HashMap<PathBuf, GitStatus>,
    /// Root-relative files changed against HEAD, an untracked one with every line added, and
    /// each folder above them with their sum. Binary files are left out.
    pub line_counts: HashMap<PathBuf, LineCounts>,
    /// What changed since the branch started; `None` before the repo's first commit, or when git
    /// can't say.
    pub since: Option<Since>,
    /// Root-relative files that git tracks although its rules ignore them. [`read`] leaves it empty,
    /// and [`GitReader`] fills it.
    pub tracked_ignored: HashSet<PathBuf>,
}

/// The repo state the header shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Branch {
    pub head: Head,
    /// The upstream's short name, such as origin/main; set even when its branch is gone.
    pub upstream: Option<String>,
    /// Commits (ahead, behind) the upstream; `None` without one, or when its branch is gone.
    pub ahead_behind: Option<(u64, u64)>,
    /// Every changed, untracked and conflicted entry in the repo; ignored ones don't count.
    pub dirty: usize,
}

/// What HEAD points at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Head {
    /// A branch's short name, such as main.
    Branch(String),
    /// The commit's first seven hex digits.
    Detached(String),
}

/// Lines a file, or every file in a folder, adds and deletes against a commit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LineCounts {
    pub added: u64,
    pub deleted: u64,
}

/// What `git status` prints, every path repo-relative.
#[derive(Debug)]
pub struct Status {
    pub branch: Branch,
    /// HEAD's full hash; `None` before the repo's first commit.
    pub commit: Option<String>,
    pub entries: Vec<(PathBuf, GitStatus)>,
    /// Where each renamed entry was.
    pub renamed_from: Vec<PathBuf>,
}

/// Parses `git status --porcelain=v2 -z --branch` output.
#[must_use]
pub fn parse_status(porcelain: &[u8]) -> Status {
    let (mut commit, mut branch_name) = (None, None);
    let (mut upstream, mut ahead_behind) = (None, None);
    let mut entries = Vec::new();
    let mut renamed_from = Vec::new();
    let mut dirty = 0;

    let mut records = porcelain.split(|&b| b == 0);
    while let Some(record) = records.next() {
        if let Some(header) = record.strip_prefix(b"# ") {
            let header = String::from_utf8_lossy(header);
            if let Some(value) = header.strip_prefix("branch.oid ") {
                commit = Some(value.to_owned()).filter(|value| value != "(initial)");
            } else if let Some(value) = header.strip_prefix("branch.head ") {
                branch_name = Some(value.to_owned());
            } else if let Some(value) = header.strip_prefix("branch.upstream ") {
                upstream = Some(value.to_owned());
            } else if let Some(value) = header.strip_prefix("branch.ab +")
                && let Some((ahead, behind)) = value.split_once(" -")
            {
                ahead_behind = ahead.parse().ok().zip(behind.parse().ok());
            }
            continue;
        }

        let entry = match record.first() {
            Some(b'1') => xy_and_path(record, 9).map(|(xy, path)| (ordinary_status(xy), path)),
            Some(b'2') => {
                // A rename's original path follows as its own field.
                renamed_from.extend(records.next().map(path_from));
                xy_and_path(record, 10).map(|(_, path)| (GitStatus::Renamed, path))
            }
            Some(b'u') => xy_and_path(record, 11).map(|(_, path)| (GitStatus::Conflicted, path)),
            Some(b'?') => record.get(2..).map(|path| (GitStatus::Untracked, path)),
            Some(b'!') => record.get(2..).map(|path| (GitStatus::Ignored, path)),
            _ => None,
        };
        let Some((status, path)) = entry else {
            continue;
        };
        if status != GitStatus::Ignored {
            dirty += 1;
        }
        entries.push((path_from(path), status));
    }

    let head = match branch_name {
        Some(branch_name) if branch_name != "(detached)" => Head::Branch(branch_name),
        _ => Head::Detached(commit.iter().flat_map(|it| it.chars()).take(7).collect()),
    };

    Status {
        branch: Branch {
            head,
            upstream,
            ahead_behind,
            dirty,
        },
        commit,
        entries,
        renamed_from,
    }
}

/// One file that differs, repo-relative.
#[derive(Debug, Clone)]
struct Counted {
    path: PathBuf,
    /// Where a renamed file was.
    from: Option<PathBuf>,
    /// Zero for a binary file, one that only moved, or one whose mode alone changed.
    counts: LineCounts,
}

/// `git diff --numstat -z` output, repo-relative; a rename keys by its new path, and
/// binary or zero/zero lines (a pure rename or mode change) are left out.
#[must_use]
pub fn parse_numstat(numstat: &[u8]) -> Vec<(PathBuf, LineCounts)> {
    with_lines(&parse_counts(numstat)).collect()
}

/// The `files` with lines to count.
fn with_lines(files: &[Counted]) -> impl Iterator<Item = (PathBuf, LineCounts)> {
    files
        .iter()
        .filter(|file| file.counts != LineCounts::default())
        .map(|file| (file.path.clone(), file.counts))
}

/// Every file of `git diff --numstat -z` output.
fn parse_counts(numstat: &[u8]) -> Vec<Counted> {
    let mut files = Vec::new();

    let mut fields = numstat.split(|&b| b == 0);
    while let Some(line) = fields.next() {
        let mut parts = line.splitn(3, |&b| b == b'\t');
        let (Some(added), Some(deleted), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let (from, path) = if path.is_empty() {
            (fields.next(), fields.next().unwrap_or_default())
        } else {
            (None, path)
        };
        let counts = parse_count(added)
            .zip(parse_count(deleted))
            .map_or_default(|(added, deleted)| LineCounts { added, deleted });
        files.push(Counted {
            path: path_from(path),
            from: from.map(path_from),
            counts,
        });
    }

    files
}

/// The entries under `prefix`, made relative to it, with every ancestor folder given its
/// strongest non-ignored entry's status.
#[must_use]
pub fn root_statuses(
    prefix: &Path,
    entries: Vec<(PathBuf, GitStatus)>,
) -> HashMap<PathBuf, GitStatus> {
    // ponytail: folders only roll up, so the files inside a wholly untracked or ignored
    // folder carry no letter; pass git's whole-folder entries to the tree to push them down.
    // A folder whose contents are all ignored, but which no pattern names, isn't marked whole.
    let mut statuses = HashMap::new();
    let mut keep_strongest = |path: &Path, status: GitStatus| {
        statuses
            .entry(path.to_path_buf())
            .and_modify(|held: &mut GitStatus| {
                if status_rank(Some(status)) < status_rank(Some(*held)) {
                    *held = status;
                }
            })
            .or_insert(status);
    };

    for (path, status) in entries {
        let Ok(path) = path.strip_prefix(prefix) else {
            continue;
        };
        keep_strongest(path, status);
        if status != GitStatus::Ignored {
            for folder in path.ancestors().skip(1) {
                if !folder.as_os_str().is_empty() {
                    keep_strongest(folder, status);
                }
            }
        }
    }

    statuses
}

/// Every read's first arguments. A rewritten index reaches the watcher as a git change and asks
/// for another read. The threads git looks at the index with take twice the CPU time of doing
/// without, to save tens of milliseconds nobody waits for.
const QUIETLY: [&str; 3] = ["--no-optional-locks", "-c", "core.preloadIndex=false"];

/// The most paths a command is asked about by name. git compares each with every file it knows,
/// so past it asking about everything costs less.
const MAX_NAMED: usize = 100;

/// `dir`'s path from its work tree's root; `None` when `dir` is in no work tree.
pub(crate) fn show_prefix(dir: &Path, git: GitRunner) -> Option<PathBuf> {
    let prefix = git(dir, &["rev-parse", "--show-prefix"]).ok()?;
    Some(path_from(prefix.strip_suffix(b"\n").unwrap_or(&prefix)))
}

/// The repo holding `root`, seen from it; `Ok(None)` when `root` is in no work tree. `start` keeps
/// what the next read need not ask git for again.
///
/// # Errors
///
/// When `git status`, `git diff-index` or `git ls-files` fails inside a work tree.
pub fn read(root: &Path, git: GitRunner, start: &mut BranchStart) -> anyhow::Result<Option<Repo>> {
    let Some(prefix) = show_prefix(root, git) else {
        return Ok(None);
    };

    let porcelain = git(
        root,
        &[
            &QUIETLY[..],
            &[
                "status",
                "--porcelain=v2",
                "-z",
                "--branch",
                // Explicit, to override the user's status.* config.
                "--untracked-files=normal",
                "--ignored=matching",
                "--renames",
            ],
        ]
        .concat(),
    )?;
    let Status {
        branch,
        commit,
        entries,
        renamed_from,
    } = parse_status(&porcelain);

    let (untracked, tracked): (Vec<_>, Vec<_>) = entries
        .iter()
        .filter(|(_, status)| *status != GitStatus::Ignored)
        .partition(|(_, status)| *status == GitStatus::Untracked);
    let tracked: Vec<&Path> = tracked
        .into_iter()
        .map(|(path, _)| path)
        .chain(&renamed_from)
        .map(PathBuf::as_path)
        .collect();
    let numstat = if commit.is_none() || tracked.is_empty() {
        Vec::new()
    } else {
        // Plumbing: porcelain diff refreshes the index even under --no-optional-locks.
        let command = ["diff-index", "--numstat", "-z", "-M", "HEAD", "--"];
        ask_about(root, &command, &tracked, git)?
    };
    let tracked_counts = parse_counts(&numstat);
    let mut line_counts: HashMap<PathBuf, LineCounts> = with_lines(&tracked_counts)
        .filter_map(|(path, counts)| Some((path.strip_prefix(&prefix).ok()?.to_path_buf(), counts)))
        .collect();

    let untracked: Vec<&Path> = untracked
        .into_iter()
        .filter_map(|(path, _)| path.strip_prefix(&prefix).ok())
        .collect();
    let untracked = untracked_counts(root, &prefix, &untracked, git)?;
    line_counts.extend(untracked.iter().cloned());

    let since = commit.and_then(|commit| {
        let tree = WorkTree {
            root,
            prefix: &prefix,
            head: &branch.head,
            commit: &commit,
            dirty: &tracked,
            dirty_counts: &tracked_counts,
            untracked: &untracked,
        };
        start.since(&tree, git).unwrap_or_else(|error| {
            tracing::warn!(error = format!("{error:#}"), root = %root.display(), "reading what the branch changed");
            None
        })
    });

    Ok(Some(Repo {
        since,
        branch,
        statuses: root_statuses(&prefix, entries),
        line_counts: with_folder_sums(&line_counts),
        tracked_ignored: HashSet::new(),
    }))
}

/// Runs `command`, which ends in `--`, on `paths`, repo-relative; on everything when they are too
/// many to name, or one is not UTF-8.
fn ask_about(
    root: &Path,
    command: &[&str],
    paths: &[impl AsRef<Path>],
    git: GitRunner,
) -> anyhow::Result<Vec<u8>> {
    let named: Option<Vec<String>> = paths
        .iter()
        .map(|path| Some(format!(":(top,literal){}", path.as_ref().to_str()?)))
        .collect();
    let named = named
        .filter(|named| named.len() <= MAX_NAMED)
        .unwrap_or_default();
    let named: Vec<&str> = named.iter().map(String::as_str).collect();

    git(root, &[&QUIETLY[..], command, &named].concat())
}

/// Each file at or below `untracked`, the paths `git status` names, with every line of it added; all
/// are relative to `root`, which is at `prefix` in its repo.
fn untracked_counts(
    root: &Path,
    prefix: &Path,
    untracked: &[&Path],
    git: GitRunner,
) -> anyhow::Result<Vec<(PathBuf, LineCounts)>> {
    // `git status` names a wholly untracked folder, not the files in it.
    let (folders, files): (Vec<&Path>, Vec<&Path>) = untracked.iter().partition(|path| {
        fs::symlink_metadata(root.join(path)).is_ok_and(|metadata| metadata.is_dir())
    });
    let listing = if folders.is_empty() {
        Vec::new()
    } else {
        let command = ["ls-files", "--others", "--exclude-standard", "-z", "--"];
        let folders: Vec<PathBuf> = folders.iter().map(|path| prefix.join(path)).collect();
        ask_about(root, &command, &folders, git)?
    };

    // A set, because a listing of everything names the single files again.
    let files: HashSet<PathBuf> = listing
        .split(|&b| b == 0)
        .filter(|path| !path.is_empty())
        .map(path_from)
        .chain(files.into_iter().map(Path::to_path_buf))
        .collect();
    if files.len() > MAX_COUNTED_FILES {
        return Ok(Vec::new());
    }

    Ok(files
        .into_iter()
        .filter_map(|path| {
            let added = lines_in(&root.join(&path))?;
            Some((path, LineCounts { added, deleted: 0 }))
        })
        .collect())
}

/// The lines git would count in the file at `path`, a last one with no newline included; `None`
/// when it is empty, binary, too large, unreadable or not a regular file.
fn lines_in(path: &Path) -> Option<u64> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_COUNTED_BYTES {
        return None;
    }

    let content = fs::read(path).ok()?;
    if content.is_empty() || looks_binary(&content) {
        return None;
    }

    u64::try_from(content.split_inclusive(|&b| b == b'\n').count()).ok()
}

/// `files`, with each folder above one given the sum of the files below it.
fn with_folder_sums(files: &HashMap<PathBuf, LineCounts>) -> HashMap<PathBuf, LineCounts> {
    let mut counts = files.clone();

    for (path, file) in files {
        let folders = path.ancestors().skip(1);
        for folder in folders.filter(|folder| !folder.as_os_str().is_empty()) {
            let sum = counts.entry(folder.to_path_buf()).or_default();
            sum.added += file.added;
            sum.deleted += file.deleted;
        }
    }

    counts
}

/// What one read found for `root`; `repo` is `None` outside a work tree.
#[derive(Debug)]
pub struct GitRead {
    pub root: PathBuf,
    pub repo: Option<Repo>,
}

/// What the reader is told.
#[derive(Debug)]
enum Told {
    /// Read this root.
    Read(PathBuf),
    /// Something may have changed that no event told of.
    ExpectChange,
    Attend(Attention),
}

/// One background thread that reads the newest submitted root, as soon as [`Pace`] allows, and
/// polls it. Dropping it joins the thread.
#[derive(Debug)]
pub struct GitReader {
    worker: Worker<Told>,
    attention: Attention,
}

impl GitReader {
    /// Starts the thread, which polls every `poll` until it hears that it may poll less; each read
    /// it sends arrives on the returned receiver.
    #[must_use]
    pub fn spawn(
        poll: Duration,
        git: GitRunner,
        clock: impl Fn() -> Instant + Send + 'static,
    ) -> (GitReader, Receiver<GitRead>) {
        let (results, reads) = mpsc::channel();
        let attention = Attention {
            is_focused: true,
            is_watched: false,
        };
        let pace = Pace::new(poll, attention, clock());

        // The token is ignored: the queue closes right after it is cancelled.
        let worker = Worker::spawn(move |queue, _shutdown| {
            read_when_due(&queue, &results, git, pace, clock);
        });

        (GitReader { worker, attention }, reads)
    }

    /// Asks for a read of `root`; a burst of requests coalesces into one read.
    pub fn submit(&self, root: PathBuf) {
        self.worker.submit(Told::Read(root));
    }

    /// Polls soon, because something may have changed without an event.
    pub fn expect_change(&self) {
        self.worker.submit(Told::ExpectChange);
    }

    /// Paces the reads for `attention`; cheap to call when it is unchanged.
    pub fn attend(&mut self, attention: Attention) {
        if self.attention != attention {
            self.attention = attention;
            self.worker.submit(Told::Attend(attention));
        }
    }
}

/// Reads the newest root in `queue` each time `pace` says so and sends what it finds, a poll's only
/// when it changed, until `queue` closes.
// ponytail: `--ignored` bypasses git's untracked cache, so read ignored entries less often if a
// large repo lags.
fn read_when_due(
    queue: &Receiver<Told>,
    results: &Sender<GitRead>,
    git: GitRunner,
    mut pace: Pace,
    clock: impl Fn() -> Instant,
) {
    let mut root: Option<PathBuf> = None;
    let mut is_asked = false;
    let mut last_sent: Option<Option<Repo>> = None;
    let mut tracked_ignored_cache = TrackedIgnored::default();
    let mut branch_start = BranchStart::default();
    loop {
        let told = if root.is_some() {
            let due = pace.next_read(is_asked);
            queue.recv_timeout(due.saturating_duration_since(clock()))
        } else {
            queue.recv().map_err(RecvTimeoutError::from)
        };
        match told {
            Ok(Told::Read(asked)) => {
                if root.as_ref() != Some(&asked) {
                    pace.start_over();
                    root = Some(asked);
                }
                is_asked = true;
                continue;
            }
            Ok(Told::ExpectChange) => {
                pace.expect_change(clock());
                continue;
            }
            Ok(Told::Attend(attention)) => {
                pace.attend(attention);
                continue;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let Some(root) = &root else {
            continue;
        };

        let started = clock();
        let found = read(root, git, &mut branch_start).map(|mut repo| {
            if let Some(repo) = &mut repo {
                repo.tracked_ignored = tracked_ignored_cache.list(root, git);
            }
            repo
        });
        let has_changed = matches!(&found, Ok(repo) if last_sent.as_ref() != Some(repo));
        let is_news = is_asked || has_changed;
        pace.note_read(started, clock(), is_news);
        is_asked = false;

        let repo = match found {
            Ok(repo) => repo,
            Err(error) => {
                tracing::warn!(%error, root = %root.display(), "reading git status");
                continue;
            }
        };
        if !is_news {
            continue;
        }
        last_sent = Some(repo.clone());
        let read = GitRead {
            root: root.clone(),
            repo,
        };
        if results.send(read).is_err() {
            return;
        }
    }
}

/// The files git tracks although its rules ignore them, listed again only once the index has
/// changed: git matches every tracked file against the rules, which takes as long as its status.
// shortcut: misses a new rule for a file already tracked until the index changes, as the rule's own
// commit does; stamp the ignore files too if that shows.
#[derive(Debug, Default)]
struct TrackedIgnored {
    root: PathBuf,
    /// When the root's index was written, as of the last listing that worked.
    index_written_at: Option<SystemTime>,
    files: HashSet<PathBuf>,
}

impl TrackedIgnored {
    /// Those below `root`, relative to it; the last ones listed for it when git fails.
    fn list(&mut self, root: &Path, git: GitRunner) -> HashSet<PathBuf> {
        if self.root != root {
            *self = Self {
                root: root.to_path_buf(),
                ..Self::default()
            };
        }

        let written_at = git_dir(root, &RealFs)
            .and_then(|git_dir| fs::metadata(git_dir.join("index")).ok()?.modified().ok());
        if written_at.is_none() || written_at != self.index_written_at {
            let command = [
                "ls-files",
                "--cached",
                "--ignored",
                "--exclude-standard",
                "-z",
            ];
            match git(root, &[&QUIETLY[..], &command].concat()) {
                Ok(listed) => {
                    let files = listed.split(|&b| b == 0).filter(|path| !path.is_empty());
                    self.files = files.map(path_from).collect();
                    self.index_written_at = written_at;
                }
                Err(error) => {
                    tracing::warn!(%error, root = %root.display(), "listing tracked files that rules ignore");
                }
            }
        }

        self.files.clone()
    }
}

/// Splits a record into `field_count` space-separated fields and returns its `XY` and its path,
/// the last field, which may itself hold spaces.
fn xy_and_path(record: &[u8], field_count: usize) -> Option<(&[u8], &[u8])> {
    let mut parts = record.splitn(field_count, |&b| b == b' ');
    let xy = parts.nth(1)?;
    let path = parts.nth(field_count - 3)?;

    Some((xy, path))
}

fn ordinary_status(xy: &[u8]) -> GitStatus {
    match xy {
        [b'A', _] => GitStatus::Added,
        [b'D', _] | [_, b'D'] => GitStatus::Deleted,
        _ => GitStatus::Modified,
    }
}

fn parse_count(count: &[u8]) -> Option<u64> {
    std::str::from_utf8(count).ok()?.parse().ok()
}

pub(crate) fn path_from(bytes: &[u8]) -> PathBuf {
    PathBuf::from(OsStr::from_bytes(bytes))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const SAMPLE: &[u8] = b"# branch.oid 1234567890abcdef1234567890abcdef12345678\0\
# branch.head main\0\
# branch.upstream origin/main\0\
# branch.ab +2 -1\0\
1 .M N... 100644 100644 100644 aaaa aaaa src/main.rs\0\
1 A. N... 000000 100644 100644 0000 bbbb new file.rs\0\
1 D. N... 100644 000000 000000 cccc 0000 gone.rs\0\
2 R. N... 100644 100644 100644 dddd dddd R100 new name.txt\0old name.txt\0\
u UU N... 100644 100644 100644 100644 eeee ffff 0000 conflict.txt\0\
? line\nbreak.txt\0\
? build/\0\
! target/\0";

    const NUMSTAT: &[u8] = b"3\t1\tsrc/main.rs\0\
-\t-\timage.png\0\
0\t2\t\0old name.txt\0new name.txt\0";

    fn entries(porcelain: &[u8]) -> HashMap<PathBuf, GitStatus> {
        parse_status(porcelain).entries.into_iter().collect()
    }

    fn replace(haystack: &[u8], from: &str, to: &str) -> Vec<u8> {
        String::from_utf8(haystack.to_vec())
            .unwrap()
            .replace(from, to)
            .into_bytes()
    }

    #[test]
    fn parses_each_record_kind() {
        let entries = entries(SAMPLE);

        for (path, status) in [
            ("src/main.rs", GitStatus::Modified),
            ("new file.rs", GitStatus::Added),
            ("gone.rs", GitStatus::Deleted),
            ("conflict.txt", GitStatus::Conflicted),
            ("build", GitStatus::Untracked),
            ("target", GitStatus::Ignored),
        ] {
            assert_eq!(entries.get(Path::new(path)), Some(&status), "{path}");
        }
    }

    #[test]
    fn parses_a_rename_and_paths_with_spaces_and_newlines() {
        let entries = entries(SAMPLE);

        assert_eq!(
            entries.get(Path::new("new name.txt")),
            Some(&GitStatus::Renamed)
        );
        assert_eq!(entries.get(Path::new("old name.txt")), None);
        assert_eq!(
            entries.get(Path::new("line\nbreak.txt")),
            Some(&GitStatus::Untracked)
        );
    }

    #[test]
    fn parses_the_branch_headers() {
        assert_eq!(
            parse_status(SAMPLE).branch,
            Branch {
                head: Head::Branch("main".into()),
                upstream: Some("origin/main".into()),
                ahead_behind: Some((2, 1)),
                dirty: 7,
            }
        );

        let detached = replace(SAMPLE, "# branch.head main", "# branch.head (detached)");
        assert_eq!(
            parse_status(&detached).branch.head,
            Head::Detached("1234567".into())
        );

        let upstream_gone = replace(SAMPLE, "# branch.ab +2 -1\0", "");
        let branch = parse_status(&upstream_gone).branch;
        assert_eq!(branch.upstream.as_deref(), Some("origin/main"));
        assert_eq!(branch.ahead_behind, None);

        let no_upstream = replace(&upstream_gone, "# branch.upstream origin/main\0", "");
        let branch = parse_status(&no_upstream).branch;
        assert_eq!(branch.upstream, None);
        assert_eq!(branch.ahead_behind, None);
    }

    #[test]
    fn parses_numstat_with_binaries_and_renames() {
        let counts: HashMap<_, _> = parse_numstat(NUMSTAT).into_iter().collect();

        assert_eq!(
            counts,
            HashMap::from([
                (
                    PathBuf::from("src/main.rs"),
                    LineCounts {
                        added: 3,
                        deleted: 1
                    }
                ),
                (
                    PathBuf::from("new name.txt"),
                    LineCounts {
                        added: 0,
                        deleted: 2
                    }
                ),
            ])
        );
    }

    fn path_bytes() -> impl Strategy<Value = Vec<u8>> {
        proptest::collection::vec(any::<u8>().prop_filter("no NUL", |&b| b != 0), 1..40)
    }

    proptest! {
        #[test]
        fn any_bytes_parse_without_panicking(bytes in any::<Vec<u8>>()) {
            let _ = parse_status(&bytes);
            let _ = parse_numstat(&bytes);
        }

        #[test]
        fn any_path_survives_an_ordinary_record(path in path_bytes()) {
            let record = [b"1 .M N... 100644 100644 100644 aaaa aaaa ".as_slice(), &path].concat();
            prop_assert_eq!(parse_status(&record).entries, vec![(path_from(&path), GitStatus::Modified)]);
        }

        #[test]
        fn any_path_survives_a_rename_record(path in path_bytes()) {
            let record = [
                b"2 R. N... 100644 100644 100644 dddd dddd R100 ".as_slice(),
                &path,
                b"\0old",
            ]
            .concat();
            prop_assert_eq!(parse_status(&record).entries, vec![(path_from(&path), GitStatus::Renamed)]);
        }

        #[test]
        fn any_path_survives_a_numstat_rename(path in path_bytes()) {
            let line = [b"1\t2\t\0old\0".as_slice(), &path, b"\0"].concat();
            prop_assert_eq!(
                parse_numstat(&line),
                vec![(path_from(&path), LineCounts { added: 1, deleted: 2 })]
            );
        }
    }

    #[test]
    fn numstat_leaves_out_a_change_with_no_lines() {
        assert_eq!(parse_numstat(b"0\t0\tscript.sh\0"), vec![]);
    }

    #[test]
    fn rolls_entries_up_from_under_the_root() {
        let entries = || {
            vec![
                (PathBuf::from("src/a/b.rs"), GitStatus::Modified),
                (PathBuf::from("src/a/new.rs"), GitStatus::Untracked),
                (PathBuf::from("src/c.rs"), GitStatus::Added),
                (PathBuf::from("src/target"), GitStatus::Ignored),
                (PathBuf::from("docs/x.md"), GitStatus::Modified),
            ]
        };

        assert_eq!(
            root_statuses(Path::new("src/"), entries()),
            HashMap::from([
                (PathBuf::from("a/b.rs"), GitStatus::Modified),
                (PathBuf::from("a/new.rs"), GitStatus::Untracked),
                (PathBuf::from("a"), GitStatus::Modified),
                (PathBuf::from("c.rs"), GitStatus::Added),
                (PathBuf::from("target"), GitStatus::Ignored),
            ])
        );
        assert_eq!(
            root_statuses(Path::new(""), entries()).get(Path::new("docs")),
            Some(&GitStatus::Modified)
        );
    }
}
