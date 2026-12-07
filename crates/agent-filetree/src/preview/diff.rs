//! A [`RepoDiff`] as preview lines: each changed file's header, then its hunks, styled in the
//! tree's git colours and made inert.

use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::Content;
use super::highlight::inert;
use crate::git_diff::{Body, Change, DiffLine, FileDiff, RepoDiff};
use crate::theme;
use crate::tree::GitStatus;

impl From<RepoDiff> for Content {
    fn from(diff: RepoDiff) -> Content {
        match diff {
            RepoDiff::NotARepo => Content::NotARepo,
            RepoDiff::NoCommits => Content::NoCommits,
            RepoDiff::Files { files, truncated } => Content::Diff {
                lines: files_lines(&files),
                truncated,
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
