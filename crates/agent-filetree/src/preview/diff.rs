//! Reading a path's diff: the companion's own [`Patch`], and what the user's diff pager draws of
//! it for a view wide enough.

use std::cell::Cell;
use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ratatui::text::Line;

use super::ansi;
use super::highlight::Highlighter;
use super::pager::{self, Pager, PagerError};
use super::patch::Patch;
use super::{Content, DiffGroups, PAGER_MIN_WIDTH};
use crate::git_diff::{self, Body, Change, DiffScope, FileDiff, RepoDiff, RepoPatch};
use crate::git_status::GitRunner;

/// How long a diff reads before its caller hears which pager it waits on.
const SLOW: Duration = Duration::from_millis(300);

/// How a diff read's caller follows it.
#[derive(Clone, Copy)]
pub struct Watch<'a> {
    /// Returns true once the read should stop.
    pub stop: &'a dyn Fn() -> bool,
    /// Hears the pager's name, once, when the read is still running [`SLOW`] after it began;
    /// checked only when the read polls `stop`: per file while reading the patch, every 20 ms
    /// while drawing.
    pub slow: &'a dyn Fn(&str),
}

impl fmt::Debug for Watch<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Watch").finish_non_exhaustive()
    }
}

/// Why a preview job reads its path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Reading {
    /// The node opens anew, so a diff's pager always runs.
    Open,
    /// The diff on screen is read again, reusing its last draw while what it was drawn from
    /// stays the same.
    Refresh,
}

/// A diff to read: `path`'s against HEAD, for a view `width` columns wide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DiffRequest<'a> {
    pub path: &'a Path,
    pub width: u16,
    pub reading: Reading,
}

/// What a [`DiffReader`] reads diffs with.
#[derive(Debug, Clone)]
pub struct DiffConfig {
    /// `commits::run_git` outside tests.
    pub git: GitRunner,
    /// The `GIT_PAGER` the companion started with, which outranks git's config but for a
    /// false `pager.diff`.
    pub git_pager: Option<String>,
    /// How long the pager may run before the built-in diff shows instead;
    /// [`super::PAGER_TIMEOUT`] outside tests.
    pub timeout: Duration,
    /// The clock that times the [`SLOW`] notice and the pager's timeout; `Instant::now`
    /// outside tests.
    pub now: fn() -> Instant,
    /// The order of a folder's files.
    pub groups: DiffGroups,
}

/// Reads a path's diff, and has the pager `git diff` would run draw it too for a view at least
/// [`PAGER_MIN_WIDTH`] wide.
#[derive(Debug)]
pub struct DiffReader {
    config: DiffConfig,
    /// Each path and pager that timed out on it, which never runs on it again.
    timed_out: HashSet<(PathBuf, String)>,
    /// The last diff a pager drew, or the built-in diff a pager that failed left, which a
    /// refresh reuses while what it was drawn from stays the same.
    last: Option<LastDraw>,
}

/// What a pager's run drew from.
#[derive(Debug, PartialEq, Eq)]
struct DrawnFrom {
    path: PathBuf,
    command: String,
    width: u16,
    patch: Vec<u8>,
}

/// The diff a pager's run left, and what it was drawn from.
#[derive(Debug)]
struct LastDraw {
    from: DrawnFrom,
    content: Arc<Content>,
}

impl DiffReader {
    #[must_use]
    pub fn new(config: DiffConfig) -> DiffReader {
        DiffReader {
            config,
            timed_out: HashSet::new(),
            last: None,
        }
    }

    /// The diff `request` asks for; `None` once the watch stops it. A refresh reuses the diff
    /// the pager's last run on the path left, drawn or failed, while its patch and the width
    /// stay the same, and a pager that timed out on the path never runs on it again.
    pub fn read(
        &mut self,
        request: DiffRequest<'_>,
        highlighter: &Highlighter,
        watch: &Watch<'_>,
    ) -> Option<Arc<Content>> {
        let DiffRequest {
            path,
            width,
            reading,
        } = request;
        let scope = DiffScope {
            path,
            groups: self.config.groups,
        };
        let own_diff = |pager_failed| {
            own_diff(
                scope,
                self.config.git,
                highlighter,
                pager_failed,
                watch.stop,
            )
        };
        if width < PAGER_MIN_WIDTH {
            return own_diff(None).map(Arc::new);
        }

        let started = (self.config.now)();
        let dir = git_diff::folder(path);
        let Some(command) = pager::find(dir, self.config.git, self.config.git_pager.as_deref())
        else {
            return own_diff(None).map(Arc::new);
        };
        let pager = Pager {
            command,
            dir: dir.to_path_buf(),
            timeout: self.config.timeout,
            now: self.config.now,
        };
        let path_and_pager = (path.to_path_buf(), pager.command.clone());
        if self.timed_out.contains(&path_and_pager) {
            let failure = PagerError::TimedOut {
                name: pager.name().to_owned(),
            };
            return own_diff(Some(failure.to_string())).map(Arc::new);
        }

        let slow_reported = Cell::new(false);
        let stop = || {
            if !slow_reported.get() && (self.config.now)().duration_since(started) >= SLOW {
                slow_reported.set(true);
                (watch.slow)(pager.name());
            }
            (watch.stop)()
        };

        let (text, truncated) = match git_diff::read_patch(scope, self.config.git, &stop) {
            Ok(read) => match read? {
                RepoPatch::NotARepo => return Some(Arc::new(Content::NotARepo)),
                RepoPatch::NoCommits => return Some(Arc::new(Content::NoCommits)),
                RepoPatch::Patch { text, truncated } => (text, truncated),
            },
            Err(error) => return Some(Arc::new(diff_failed(path, &error))),
        };
        if text.is_empty() {
            return Some(Arc::new(Content::Diff {
                patch: Patch::default(),
                paged: None,
                truncated: false,
                pager_failed: None,
            }));
        }

        let from = DrawnFrom {
            path: path.to_path_buf(),
            command: pager.command.clone(),
            width,
            patch: text,
        };
        if reading == Reading::Refresh
            && let Some(last) = self.last.as_ref().filter(|last| last.from == from)
        {
            return Some(Arc::clone(&last.content));
        }

        let content = match pager.draw(&from.patch, width, &stop) {
            Ok(drawn) => {
                let drawn = drawn?;
                let lines = ansi::lines(&drawn.output, width);
                Arc::new(with_paged(
                    own_diff(None)?,
                    lines,
                    truncated || drawn.truncated,
                ))
            }
            Err(error) => {
                tracing::warn!(error = ?error, path = %path.display(), "drawing the diff");
                if matches!(error, PagerError::TimedOut { .. }) {
                    self.timed_out.insert(path_and_pager);
                }
                Arc::new(own_diff(Some(error.to_string()))?)
            }
        };

        self.last = Some(LastDraw {
            from,
            content: Arc::clone(&content),
        });
        Some(content)
    }
}

/// The diff `content` with the `lines` a pager drew of it, which `is_cut` says are not all.
fn with_paged(mut content: Content, lines: Vec<Line<'static>>, is_cut: bool) -> Content {
    if let Content::Diff {
        paged, truncated, ..
    } = &mut content
    {
        *paged = Some(lines);
        *truncated |= is_cut;
    }

    content
}

/// The companion's own diff of `scope`, noting why the pager drew none; `None` once `stop` returns
/// true.
fn own_diff(
    scope: DiffScope<'_>,
    git: GitRunner,
    highlighter: &Highlighter,
    pager_failed: Option<String>,
    stop: &dyn Fn() -> bool,
) -> Option<Content> {
    let diff = match git_diff::read(scope, git, stop) {
        Ok(diff) => diff?,
        Err(error) => return Some(diff_failed(scope.path, &error)),
    };

    Some(match diff {
        RepoDiff::NotARepo => Content::NotARepo,
        RepoDiff::NoCommits => Content::NoCommits,
        RepoDiff::Files { files, truncated } => match binary_len(scope.path, &files) {
            Some(len) => Content::Binary { len },
            None => Content::Diff {
                patch: Patch::new(&files, highlighter, stop)?,
                paged: None,
                truncated,
                pager_failed,
            },
        },
    })
}

/// The length of the file at `path` when its diff is only that it is binary.
fn binary_len(path: &Path, files: &[FileDiff]) -> Option<u64> {
    let [file] = files else { return None };
    if file.body != Body::Binary || matches!(file.change, Change::Renamed { .. }) {
        return None;
    }

    let meta = fs::metadata(path).ok()?;
    meta.is_file().then_some(meta.len())
}

fn diff_failed(path: &Path, error: &anyhow::Error) -> Content {
    tracing::warn!(error = %format_args!("{error:#}"), path = %path.display(), "reading the diff");
    Content::DiffFailed
}
