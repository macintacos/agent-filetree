//! The preview: the start of the file under the tree cursor, read and highlighted (or
//! decoded, when it is a picture), or the path's git diff, off the UI thread, and the
//! `[preview]` config section.

mod ansi;
mod diff;
mod highlight;
mod pager;
mod picture;
mod worker;

use std::io::{self, Read};

use ratatui::text::Line;
use serde::Deserialize;

pub use diff::{DiffConfig, DiffReader, DiffRequest, Reading, Watch};
pub use highlight::Highlighter;
pub use pager::PAGER_TIMEOUT;
pub use picture::{MAX_PICTURE_BYTES, MAX_PICTURE_PIXELS, Oversize, Picture};
pub use worker::{Outcome, PreviewDone, PreviewJob, Previewer, load};

use crate::config::Section;
use crate::tree::{GitStatus, looks_binary};

/// The most of a file the preview reads: 1 MiB.
pub const MAX_BYTES: usize = 1024 * 1024;

/// `[preview]`: where the preview opens, and the order of a folder's diff.
#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Preview {
    pub position: PreviewPosition,
    pub diff_groups: DiffGroups,
}

impl Section for Preview {
    const NAME: &'static str = "preview";
}

/// Where the preview opens; `Auto` picks by pane width.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PreviewPosition {
    #[default]
    Auto,
    Below,
    Beside,
}

/// How a folder's diff orders its files.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DiffGroups {
    /// In path order.
    #[default]
    Off,
    /// Tests, builds and generated files after the rest, each group in path order.
    Kind,
}

/// What the preview shows for one file, or for one path's git diff.
#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    /// The file's lines, highlighted and inert; `truncated` holds the file's length when only
    /// the first [`MAX_BYTES`] show.
    Text {
        lines: Vec<Line<'static>>,
        truncated: Option<u64>,
    },
    /// The first 8 KiB hold a NUL byte; `len` is the file's length.
    Binary { len: u64 },
    /// Not a regular file, such as a FIFO, socket or device, so never opened.
    Special,
    /// Reading failed, such as with [`io::ErrorKind::PermissionDenied`].
    Unreadable(io::ErrorKind),
    /// A PNG or JPEG, decoded and scaled down to fit.
    Picture(Picture),
    /// A PNG or JPEG over the decoder's limits, never decoded.
    TooLarge(Oversize),
    /// A path's git diff against HEAD, as the user's diff pager drew it, else each changed
    /// file's header, then its hunks; styled and inert, and empty when nothing changed.
    /// `truncated` when only the first [`MAX_BYTES`] show.
    Diff {
        lines: Vec<Line<'static>>,
        truncated: bool,
        /// Why the user's pager drew nothing, naming it, such as `delta timed out`; the
        /// built-in diff shows instead.
        pager_failed: Option<String>,
    },
    /// A diff asked of a path in no git work tree.
    NotARepo,
    /// A diff asked in a repo with no commit yet.
    NoCommits,
    /// Git failed to read the diff, such as inside `.git`, which is no work tree.
    DiffFailed,
}

/// What the preview shows of the node under the cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PreviewKind {
    /// The file's start.
    #[default]
    File,
    /// The git diff against HEAD.
    Diff,
}

impl PreviewKind {
    /// The view a node opens in: its diff when git reports it changed, else the file.
    #[must_use]
    pub fn opening(status: Option<GitStatus>) -> PreviewKind {
        match status {
            None | Some(GitStatus::Ignored) => PreviewKind::File,
            Some(_) => PreviewKind::Diff,
        }
    }
}

impl Content {
    /// The number of text or diff lines; 0 for anything else.
    #[must_use]
    pub fn line_count(&self) -> usize {
        match self {
            Content::Text { lines, .. } | Content::Diff { lines, .. } => lines.len(),
            Content::Binary { .. }
            | Content::NotARepo
            | Content::NoCommits
            | Content::DiffFailed
            | Content::Special
            | Content::Unreadable(_)
            | Content::Picture(_)
            | Content::TooLarge(_) => 0,
        }
    }
}

/// The start of a file, as [`read_start`] read it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Start {
    /// At most [`MAX_BYTES`], cut after the last line break when `truncated`.
    Text { text: String, truncated: bool },
    /// A NUL in the first 8 KiB.
    Binary,
}

/// Reads at most [`MAX_BYTES`] of `file`, cutting a longer file after the last line break
/// within the first [`MAX_BYTES`] (at [`MAX_BYTES`] when there is none) and replacing invalid
/// UTF-8.
pub(crate) fn read_start(file: &mut impl Read) -> io::Result<Start> {
    let mut bytes = read_past_max(file)?;

    if looks_binary(&bytes) {
        return Ok(Start::Binary);
    }

    let truncated = cut_at_max(&mut bytes);

    Ok(Start::Text {
        text: String::from_utf8_lossy(&bytes).into_owned(),
        truncated,
    })
}

/// Reads at most one byte past [`MAX_BYTES`], so [`cut_at_max`] can tell a longer input.
fn read_past_max(reader: impl Read) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let limit = u64::try_from(MAX_BYTES).expect("MAX_BYTES fits in u64") + 1;
    reader.take(limit).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Cuts `bytes` past [`MAX_BYTES`] after the last line break within the first [`MAX_BYTES`]
/// (at [`MAX_BYTES`] when there is none); says whether it cut.
pub(crate) fn cut_at_max(bytes: &mut Vec<u8>) -> bool {
    let truncated = bytes.len() > MAX_BYTES;
    if truncated {
        bytes.truncate(MAX_BYTES);
        if let Some(last_break) = bytes.iter().rposition(|&b| b == b'\n') {
            bytes.truncate(last_break + 1);
        }
    }
    truncated
}

#[cfg(test)]
mod tests {
    use std::assert_matches;

    use super::*;
    use crate::config::Config;

    fn read(bytes: &[u8]) -> Start {
        read_start(&mut &bytes[..]).unwrap()
    }

    fn text(text: &str, truncated: bool) -> Start {
        Start::Text {
            text: text.to_owned(),
            truncated,
        }
    }

    #[test]
    fn read_start_keeps_a_short_file_whole() {
        assert_eq!(read(b"a\nb\n"), text("a\nb\n", false));
    }

    #[test]
    fn read_start_keeps_a_file_of_exactly_max_bytes_whole() {
        let file = "x".repeat(MAX_BYTES);
        assert_eq!(read(file.as_bytes()), text(&file, false));
    }

    #[test]
    fn read_start_cuts_a_long_file_after_its_last_line_break() {
        let file = format!("{}\n{}", "x".repeat(MAX_BYTES - 10), "y".repeat(100));
        assert_eq!(read(file.as_bytes()), text(&file[..MAX_BYTES - 9], true));
    }

    #[test]
    fn read_start_cuts_a_long_line_at_max_bytes() {
        let file = "x".repeat(MAX_BYTES + 5);
        assert_eq!(read(file.as_bytes()), text(&file[..MAX_BYTES], true));
    }

    #[test]
    fn read_start_reads_an_empty_file_as_empty_text() {
        assert_eq!(read(b""), text("", false));
    }

    #[test]
    fn read_start_spots_a_nul_in_the_first_8_kib() {
        assert_eq!(read(b"a\0b"), Start::Binary);

        let mut late = vec![b'a'; 9001];
        late[9000] = 0;
        assert_matches!(read(&late), Start::Text { .. });
    }

    #[test]
    fn read_start_replaces_invalid_utf8() {
        assert_eq!(read(b"a\xffb"), text("a\u{fffd}b", false));
    }

    #[test]
    fn a_node_git_reports_changed_opens_in_the_diff_view() {
        let changed = [
            GitStatus::Conflicted,
            GitStatus::Modified,
            GitStatus::Added,
            GitStatus::Renamed,
            GitStatus::Deleted,
            GitStatus::Untracked,
        ];
        for status in changed {
            assert_eq!(PreviewKind::opening(Some(status)), PreviewKind::Diff);
        }
        assert_eq!(PreviewKind::opening(None), PreviewKind::File);
        assert_eq!(
            PreviewKind::opening(Some(GitStatus::Ignored)),
            PreviewKind::File
        );
    }

    #[test]
    fn reads_the_position() {
        let mut config = Config::new("[preview]\nposition = \"beside\"\n");
        assert_eq!(
            config.section::<Preview>().unwrap(),
            Preview {
                position: PreviewPosition::Beside,
                ..Preview::default()
            }
        );
        config.finish().unwrap();
    }

    #[test]
    fn reads_the_diff_groups() {
        let mut config = Config::new("[preview]\ndiff_groups = \"kind\"\n");
        assert_eq!(
            config.section::<Preview>().unwrap(),
            Preview {
                diff_groups: DiffGroups::Kind,
                ..Preview::default()
            }
        );
        config.finish().unwrap();
    }

    #[test]
    fn rejects_unknown_diff_groups() {
        let error = Config::new("[preview]\ndiff_groups = \"folder\"\n")
            .section::<Preview>()
            .unwrap_err()
            .to_string();
        assert!(error.contains("line 2"), "{error}");
    }

    #[test]
    fn rejects_an_unknown_position() {
        let error = Config::new("[preview]\nposition = \"left\"\n")
            .section::<Preview>()
            .unwrap_err()
            .to_string();
        assert!(error.contains("line 2"), "{error}");
    }
}
