//! A path's diff as preview lines: drawn by the user's diff pager, or else built from a
//! [`RepoDiff`], each changed file's header, then its hunks, styled in the tree's git colours
//! and made inert.

use std::cell::Cell;
use std::collections::HashSet;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::ansi;
use super::highlight::inert;
use super::pager::{self, Pager, PagerError};
use super::{Content, DiffGroups};
use crate::git_diff::{self, Body, Change, DiffLine, DiffScope, FileDiff, RepoDiff, RepoPatch};
use crate::git_status::GitRunner;
use crate::theme;
use crate::tree::GitStatus;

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

/// A diff to read: `path`'s against HEAD, for a preview `width` columns wide.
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

/// Reads a path's diff for the preview or inspect, drawn by the pager `git diff` would run, or
/// by the companion when there is none or it fails.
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
    pub fn read(&mut self, request: DiffRequest<'_>, watch: &Watch<'_>) -> Option<Arc<Content>> {
        let DiffRequest {
            path,
            width,
            reading,
        } = request;
        let started = (self.config.now)();
        let dir = git_diff::folder(path);
        let Some(command) = pager::find(dir, self.config.git, self.config.git_pager.as_deref())
        else {
            return self.built_in(path, None, watch.stop);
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
            return self.built_in(path, Some(failure.to_string()), watch.stop);
        }

        let slow_reported = Cell::new(false);
        let stop = || {
            if !slow_reported.get() && (self.config.now)().duration_since(started) >= SLOW {
                slow_reported.set(true);
                (watch.slow)(pager.name());
            }
            (watch.stop)()
        };

        let scope = DiffScope {
            path,
            groups: self.config.groups,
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
            return Some(Arc::new(Content::from(RepoDiff::Files {
                files: Vec::new(),
                truncated: false,
            })));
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
                Arc::new(Content::Diff {
                    lines: ansi::lines(&drawn.output, width),
                    truncated: truncated || drawn.truncated,
                    pager_failed: None,
                })
            }
            Err(error) => {
                tracing::warn!(error = ?error, path = %path.display(), "drawing the diff");
                if matches!(error, PagerError::TimedOut { .. }) {
                    self.timed_out.insert(path_and_pager);
                }
                self.built_in(path, Some(error.to_string()), watch.stop)?
            }
        };

        self.last = Some(LastDraw {
            from,
            content: Arc::clone(&content),
        });
        Some(content)
    }

    /// The diff the companion draws itself, noting why the pager didn't.
    fn built_in(
        &self,
        path: &Path,
        pager_failed: Option<String>,
        stop: &dyn Fn() -> bool,
    ) -> Option<Arc<Content>> {
        let scope = DiffScope {
            path,
            groups: self.config.groups,
        };
        let mut content = match git_diff::read(scope, self.config.git, stop) {
            Ok(diff) => Content::from(diff?),
            Err(error) => diff_failed(path, &error),
        };
        if let Content::Diff {
            pager_failed: failed,
            ..
        } = &mut content
        {
            *failed = pager_failed;
        }
        Some(Arc::new(content))
    }
}

fn diff_failed(path: &Path, error: &anyhow::Error) -> Content {
    tracing::warn!(error = %format_args!("{error:#}"), path = %path.display(), "reading the diff");
    Content::DiffFailed
}

impl From<RepoDiff> for Content {
    fn from(diff: RepoDiff) -> Content {
        match diff {
            RepoDiff::NotARepo => Content::NotARepo,
            RepoDiff::NoCommits => Content::NoCommits,
            RepoDiff::Files { files, truncated } => Content::Diff {
                lines: files_lines(&files),
                truncated,
                pager_failed: None,
            },
        }
    }
}

/// Each file's lines, a blank line between files.
fn files_lines(files: &[FileDiff]) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for (index, file) in files.iter().enumerate() {
        if index > 0 {
            lines.push(Line::default());
        }
        push_file(file, &mut lines);
    }
    lines
}

/// Pushes `file`'s header, its rename source, then its body.
fn push_file(file: &FileDiff, lines: &mut Vec<Line<'static>>) {
    let status = match file.change {
        Change::Modified => GitStatus::Modified,
        Change::Added => GitStatus::Added,
        Change::Deleted => GitStatus::Deleted,
        Change::Renamed { .. } => GitStatus::Renamed,
        Change::Untracked => GitStatus::Untracked,
    };
    let (letter, letter_style) = theme::git_status_glyph(status);
    let mut header = vec![Span::styled(letter, letter_style), Span::raw(" ")];
    header.extend(inert(&file.path.to_string_lossy(), theme::DIFF_FILE));
    lines.push(Line::from(header));

    if let Change::Renamed { from } = &file.change {
        let from = format!("renamed from {}", from.to_string_lossy());
        lines.push(Line::from(inert(&from, theme::MUTED)));
    }

    match &file.body {
        Body::Binary => lines.push(Line::styled("binary file", theme::MUTED)),
        Body::Unreadable(kind) => {
            lines.push(Line::styled(format!("can't read: {kind}"), theme::MUTED));
        }
        Body::NotAFile => lines.push(Line::styled("not a regular file", theme::MUTED)),
        Body::NotUtf8 => lines.push(Line::styled(
            "can't diff a path that is not UTF-8",
            theme::MUTED,
        )),
        Body::Lines(body) => lines.extend(body.iter().map(patch_line)),
    }
}

/// One patch line with its marker back on, in its kind's style.
fn patch_line(line: &DiffLine) -> Line<'static> {
    let (marker, text, style) = match line {
        DiffLine::Hunk(text) => ("", text, theme::DIFF_HUNK),
        DiffLine::Added(text) => ("+", text, theme::DIFF_ADDED),
        DiffLine::Deleted(text) => ("-", text, theme::DIFF_DELETED),
        DiffLine::Context(text) => (" ", text, Style::new()),
        DiffLine::Note(text) => ("", text, theme::MUTED),
    };
    Line::from(inert(&format!("{marker}{text}"), style))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn modified(lines: Vec<DiffLine>) -> Content {
        Content::from(RepoDiff::Files {
            files: vec![FileDiff {
                path: PathBuf::from("src/main.rs"),
                change: Change::Modified,
                body: Body::Lines(lines),
            }],
            truncated: false,
        })
    }

    fn lines(content: Content) -> Vec<Line<'static>> {
        let Content::Diff { lines, .. } = content else {
            panic!("not a diff: {content:?}");
        };
        lines
    }

    fn text(line: &Line) -> String {
        line.spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect()
    }

    #[test]
    fn styles_each_line_kind() {
        let lines = lines(modified(vec![
            DiffLine::Hunk("@@ -1 +1 @@".into()),
            DiffLine::Context("keep".into()),
            DiffLine::Added("new".into()),
            DiffLine::Deleted("old".into()),
            DiffLine::Note("\\ No newline at end of file".into()),
        ]));

        let shown: Vec<(String, Style)> = lines
            .iter()
            .map(|line| (text(line), line.spans[0].style))
            .collect();
        assert_eq!(
            shown,
            [
                (
                    "M src/main.rs".to_owned(),
                    theme::git_status_glyph(GitStatus::Modified).1
                ),
                ("@@ -1 +1 @@".to_owned(), theme::DIFF_HUNK),
                (" keep".to_owned(), Style::new()),
                ("+new".to_owned(), theme::DIFF_ADDED),
                ("-old".to_owned(), theme::DIFF_DELETED),
                ("\\ No newline at end of file".to_owned(), theme::MUTED),
            ]
        );
        assert_eq!(lines[0].spans.last().unwrap().style, theme::DIFF_FILE);
    }

    #[test]
    fn a_control_character_in_a_diff_line_renders_inert() {
        let lines = lines(modified(vec![DiffLine::Added("\x1b[2Jx".into())]));

        assert_eq!(text(&lines[1]), "+^[[2Jx");
    }

    #[test]
    fn files_are_split_by_a_blank_line_and_label_renames_and_binaries() {
        let lines = lines(Content::from(RepoDiff::Files {
            files: vec![
                FileDiff {
                    path: PathBuf::from("new.txt"),
                    change: Change::Renamed {
                        from: PathBuf::from("old.txt"),
                    },
                    body: Body::Lines(vec![]),
                },
                FileDiff {
                    path: PathBuf::from("logo.png"),
                    change: Change::Untracked,
                    body: Body::Binary,
                },
            ],
            truncated: false,
        }));

        let shown: Vec<String> = lines.iter().map(text).collect();
        assert_eq!(
            shown,
            [
                "R new.txt",
                "renamed from old.txt",
                "",
                "? logo.png",
                "binary file"
            ]
        );
    }
}
