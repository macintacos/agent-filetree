//! A git diff as the companion draws it itself: each line with what it is, its line number and
//! its text in the file's syntax colours, so a view can lay it out in any width.

use std::num::NonZeroUsize;
use std::ops::Range;
use std::path::Path;

use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::highlight::{Highlighter, inert};
use super::scope;
use crate::git_diff::{Body, Change, DiffLine, FileDiff};
use crate::theme;
use crate::tree::GitStatus;

/// How the code of a [`Patch`] is coloured.
#[derive(Debug, Clone, Copy)]
pub enum Colours<'a> {
    /// In the terminal's text colour: quick to make, and every line has the text that
    /// [`Colours::Syntax`] gives it.
    Plain,
    Syntax(&'a Highlighter),
}

impl Colours<'_> {
    /// The lines of `text`, a part of the file `name`; `None` once `stop` returns true.
    fn lines(self, name: &str, text: &str, stop: &dyn Fn() -> bool) -> Option<Vec<Line<'static>>> {
        match self {
            Colours::Syntax(highlighter) => highlighter.highlight(name, text, stop),
            Colours::Plain => {
                let lines = text
                    .lines()
                    .map(|line| Line::from(inert(line, Style::new())));
                Some(lines.collect())
            }
        }
    }
}

/// The diff of a file, or of every changed file in a folder.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Patch {
    pub lines: Vec<PatchLine>,
    /// The name of what it is against, such as `main`, when [`super::load_diff`] read it; `None` for
    /// the last commit.
    pub base: Option<String>,
}

/// One line of a [`Patch`], its text inert.
#[derive(Debug, Clone, PartialEq)]
pub struct PatchLine {
    pub kind: LineKind,
    /// The line's number in the file as it is now; for a removed line, that of the line after
    /// it, or in a deleted file the number it had. `None` on a file's header and a note.
    pub number: Option<NonZeroUsize>,
    /// Without its sign. A hunk's is the function, type or module git says it is in, if any.
    pub text: Line<'static>,
    /// The line as the file has it, when `text` shows it otherwise, as with a tab.
    pub source: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    /// Names the file whose lines follow.
    File,
    /// Starts a change.
    Hunk,
    Context,
    Added,
    Removed,
    /// What git says besides, such as a rename's source.
    Note,
}

impl LineKind {
    /// Whether the line differs from the commit the diff is against.
    #[must_use]
    pub fn is_change(self) -> bool {
        matches!(self, Self::Added | Self::Removed)
    }
}

impl Patch {
    /// The diff of `files`, in their order; `None` once `stop` returns true.
    pub(super) fn new(
        files: &[FileDiff],
        highlighter: &Highlighter,
        stop: &dyn Fn() -> bool,
    ) -> Option<Patch> {
        let mut lines = Vec::new();
        for file in files {
            lines.push(unnumbered(LineKind::File, header(file)));
            push_file(file, Colours::Syntax(highlighter), stop, &mut lines)?;
        }

        Some(Patch { lines, base: None })
    }

    /// The diff of `file` alone, with no line that names it; `None` once `stop` returns true.
    #[must_use]
    pub fn of_file(
        file: &FileDiff,
        colours: Colours<'_>,
        stop: &dyn Fn() -> bool,
    ) -> Option<Patch> {
        let mut lines = Vec::new();
        push_file(file, colours, stop, &mut lines)?;

        Some(Patch { lines, base: None })
    }

    /// Whether it says no more than that one file is new or gone, as for a file with no lines.
    #[must_use]
    pub fn is_of_empty_file(&self) -> bool {
        matches!(&self.lines[..], [line] if line.kind == LineKind::File)
    }

    /// Each hunk's lines, its header left out, as indexes into `lines`.
    pub fn hunks(&self) -> impl Iterator<Item = Range<usize>> {
        let is_edge = |line: &PatchLine| matches!(line.kind, LineKind::File | LineKind::Hunk);
        let starts = (0..self.lines.len()).filter(|&at| self.lines[at].kind == LineKind::Hunk);

        starts.map(move |header| {
            let start = header + 1;
            let len = self.lines[start..].iter().position(is_edge);
            start..len.map_or(self.lines.len(), |len| start + len)
        })
    }

    /// The first line of `hunk` that is a change; its first line when none is.
    #[must_use]
    pub fn first_change(&self, hunk: &Range<usize>) -> usize {
        self.lines[hunk.clone()]
            .iter()
            .position(|line| line.kind.is_change())
            .map_or(hunk.start, |at| hunk.start + at)
    }

    /// The index of the hunk that has line `number` of the file now, or that is nearest it.
    #[must_use]
    pub fn nearest_hunk(&self, number: NonZeroUsize) -> Option<usize> {
        let distance = |hunk: Range<usize>| {
            let header_and_lines = &self.lines[hunk.start - 1..hunk.end];
            let numbers = header_and_lines
                .iter()
                .filter(|line| line.kind != LineKind::Removed)
                .filter_map(|line| line.number);
            numbers.map(|it| it.get().abs_diff(number.get())).min()
        };

        self.hunks()
            .enumerate()
            .min_by_key(|(_, hunk)| distance(hunk.clone()).unwrap_or(usize::MAX))
            .map(|(index, _)| index)
    }

    /// The index of the first hunk that `older` does not have, comparing what their lines say.
    #[must_use]
    pub fn first_new_hunk(&self, older: &Patch) -> Option<usize> {
        fn changes<'a>(
            patch: &'a Patch,
            hunk: &Range<usize>,
        ) -> impl Iterator<Item = (LineKind, String)> + use<'a> {
            patch.lines[hunk.clone()]
                .iter()
                .filter(|line| line.kind.is_change())
                .map(|line| (line.kind, line.text.to_string()))
        }
        let known: Vec<Vec<_>> = older
            .hunks()
            .map(|hunk| changes(older, &hunk).collect())
            .collect();

        self.hunks()
            .position(|hunk| !known.contains(&changes(self, &hunk).collect()))
    }
}

/// A line that has no number in the file.
fn unnumbered(kind: LineKind, text: Line<'static>) -> PatchLine {
    PatchLine {
        kind,
        number: None,
        text,
        source: None,
    }
}

/// Pushes `file`'s rename source, then its body.
fn push_file(
    file: &FileDiff,
    colours: Colours<'_>,
    stop: &dyn Fn() -> bool,
    lines: &mut Vec<PatchLine>,
) -> Option<()> {
    let note = |text: &str| unnumbered(LineKind::Note, Line::from(inert(text, theme::MUTED)));

    if let Change::Renamed { from } = &file.change {
        lines.push(note(&format!("renamed from {}", from.to_string_lossy())));
    }

    match &file.body {
        Body::Binary => lines.push(note("binary file")),
        Body::Unreadable(kind) => lines.push(note(&format!("can't read: {kind}"))),
        Body::NotAFile => lines.push(note("not a regular file")),
        Body::NotUtf8 => lines.push(note("can't diff a path that is not UTF-8")),
        Body::Lines(body) => {
            let name = file_name(&file.path);
            for (index, chunk) in body
                .chunk_by(|_, next| !matches!(next, DiffLine::Hunk(_)))
                .enumerate()
            {
                if let [DiffLine::Hunk(header), body @ ..] = chunk {
                    push_hunk(header, body, &name, colours, stop, lines)?;
                } else {
                    // What git says before the first hunk.
                    debug_assert_eq!(index, 0, "every later chunk starts with a hunk");
                    lines.extend(chunk.iter().map(|line| note(said(line))));
                }
            }
        }
    }

    Some(())
}

/// `file`'s status letter and path.
fn header(file: &FileDiff) -> Line<'static> {
    let status = match file.change {
        Change::Modified => GitStatus::Modified,
        Change::Added => GitStatus::Added,
        Change::Deleted => GitStatus::Deleted,
        Change::Renamed { .. } => GitStatus::Renamed,
        Change::Untracked => GitStatus::Untracked,
    };
    let (letter, letter_style) = theme::git_status_glyph(status);
    let mut spans = vec![Span::styled(letter, letter_style), Span::raw(" ")];
    spans.extend(inert(&file.path.to_string_lossy(), theme::DIFF_FILE));

    Line::from(spans)
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn said(line: &DiffLine) -> &str {
    match line {
        DiffLine::Hunk(text)
        | DiffLine::Added(text)
        | DiffLine::Deleted(text)
        | DiffLine::Context(text)
        | DiffLine::Note(text) => text,
    }
}

/// The [`PatchLine::source`] of `line`.
fn source_of(line: &DiffLine) -> Option<String> {
    let (DiffLine::Added(text) | DiffLine::Deleted(text) | DiffLine::Context(text)) = line else {
        return None;
    };
    let text = text.strip_suffix('\r').unwrap_or(text);

    text.contains(char::is_control).then(|| text.to_owned())
}

/// Pushes a hunk, `body` coloured as the file `name`: the lines the file has now as one text, and
/// those it lost as another, because each side parses on its own.
fn push_hunk(
    header: &str,
    body: &[DiffLine],
    name: &str,
    colours: Colours<'_>,
    stop: &dyn Fn() -> bool,
    lines: &mut Vec<PatchLine>,
) -> Option<()> {
    let highlight = |is_shown: fn(&DiffLine) -> bool| {
        let text: String = body
            .iter()
            .filter(|line| is_shown(line))
            .flat_map(|line| [said(line), "\n"])
            .collect();
        colours.lines(name, &text, stop)
    };
    let mut now =
        highlight(|line| matches!(line, DiffLine::Context(_) | DiffLine::Added(_)))?.into_iter();
    let mut lost = highlight(|line| matches!(line, DiffLine::Deleted(_)))?.into_iter();

    let HunkHeader { old, new, scope } = HunkHeader::parse(header);
    // A deleted file has no lines now, so its hunk starts at 0 there.
    let is_gone = new == 0;
    let mut number = if is_gone { old } else { new };
    lines.push(PatchLine {
        kind: LineKind::Hunk,
        number: NonZeroUsize::new(number),
        text: Line::from(inert(scope, theme::MUTED)),
        source: None,
    });

    for line in body {
        let (kind, text) = match line {
            DiffLine::Added(_) => (LineKind::Added, now.next()),
            DiffLine::Context(_) => (LineKind::Context, now.next()),
            DiffLine::Deleted(_) => (LineKind::Removed, lost.next()),
            DiffLine::Note(text) | DiffLine::Hunk(text) => {
                let text = Line::from(inert(text, theme::MUTED));
                (LineKind::Note, Some(text))
            }
        };
        lines.push(PatchLine {
            kind,
            number: NonZeroUsize::new(number).filter(|_| kind != LineKind::Note),
            text: text.unwrap_or_default(),
            source: source_of(line),
        });

        let is_counted = match kind {
            LineKind::Removed => is_gone,
            LineKind::Added | LineKind::Context => true,
            LineKind::File | LineKind::Hunk | LineKind::Note => false,
        };
        number += usize::from(is_counted);
    }

    Some(())
}

/// `@@ -old,… +new,… @@ scope`, or a merge's `@@@ -old,… -old,… +new,… @@@ scope`.
#[derive(Debug, PartialEq, Eq)]
struct HunkHeader<'a> {
    old: usize,
    new: usize,
    scope: &'a str,
}

impl<'a> HunkHeader<'a> {
    fn parse(header: &'a str) -> Self {
        let inner = header.trim_start_matches('@');
        let (ranges, scope) = inner.split_once('@').unwrap_or((inner, ""));
        let start = |sign| {
            ranges
                .split_whitespace()
                .find_map(|range| range.strip_prefix(sign))
                .and_then(|range: &str| range.split(',').next()?.parse().ok())
                .unwrap_or(0)
        };

        Self {
            old: start('-'),
            new: start('+'),
            scope: scope::opened_by(scope.trim_start_matches('@')).unwrap_or_default(),
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::path::PathBuf;
    use std::sync::LazyLock;

    use super::*;

    pub(in crate::preview) static HIGHLIGHTER: LazyLock<Highlighter> =
        LazyLock::new(Highlighter::load);

    fn file(path: &str, change: Change, body: Body) -> FileDiff {
        FileDiff {
            path: PathBuf::from(path),
            change,
            body,
        }
    }

    fn patch(files: &[FileDiff]) -> Patch {
        Patch::new(files, &HIGHLIGHTER, &|| false).expect("never stopped")
    }

    fn modified(lines: Vec<DiffLine>) -> Patch {
        patch(&[file("src/main.rs", Change::Modified, Body::Lines(lines))])
    }

    /// Each line's kind, number and text.
    fn shown(patch: &Patch) -> Vec<(LineKind, usize, String)> {
        patch
            .lines
            .iter()
            .map(|line| {
                let number = line.number.map_or(0, NonZeroUsize::get);
                (line.kind, number, line.text.to_string())
            })
            .collect()
    }

    fn edit() -> Vec<DiffLine> {
        vec![
            DiffLine::Hunk("@@ -40,3 +41,4 @@ fn load(id: Id)".into()),
            DiffLine::Context("let id = 1;".into()),
            DiffLine::Deleted("let old = 2;".into()),
            DiffLine::Added("let new = 2;".into()),
            DiffLine::Added("let more = 3;".into()),
            DiffLine::Context("id".into()),
        ]
    }

    #[test]
    fn a_plain_patch_differs_from_a_coloured_one_only_in_colour() {
        let mut lines = edit();
        lines.push(DiffLine::Added("\tlet \x1b = \"\";\r".into()));
        lines.push(DiffLine::Added(String::new()));
        let file = file("src/main.rs", Change::Modified, Body::Lines(lines));
        let patch = |colours| Patch::of_file(&file, colours, &|| false).unwrap();

        let plain = patch(Colours::Plain);
        let coloured = patch(Colours::Syntax(&HIGHLIGHTER));

        assert_eq!(shown(&plain), shown(&coloured));
        assert_ne!(plain, coloured);
        assert_eq!(plain.lines[0].kind, LineKind::Hunk);
    }

    #[test]
    fn each_line_has_its_number_in_the_file_as_it_is_now() {
        let expected = [
            (LineKind::File, 0, "M src/main.rs"),
            (LineKind::Hunk, 41, "fn load(id: Id)"),
            (LineKind::Context, 41, "let id = 1;"),
            (LineKind::Removed, 42, "let old = 2;"),
            (LineKind::Added, 42, "let new = 2;"),
            (LineKind::Added, 43, "let more = 3;"),
            (LineKind::Context, 44, "id"),
        ];

        assert_eq!(
            shown(&modified(edit())),
            expected.map(|(kind, number, text)| (kind, number, text.to_owned()))
        );
    }

    #[test]
    fn a_deleted_files_lines_keep_the_numbers_they_had() {
        let lines = vec![
            DiffLine::Hunk("@@ -1,2 +0,0 @@".into()),
            DiffLine::Deleted("a".into()),
            DiffLine::Deleted("b".into()),
        ];

        let numbers: Vec<_> = shown(&patch(&[file(
            "gone.txt",
            Change::Deleted,
            Body::Lines(lines),
        )]))
        .into_iter()
        .map(|(_, number, _)| number)
        .collect();

        assert_eq!(numbers, [0, 1, 1, 2]);
    }

    #[test]
    fn both_sides_of_a_hunk_have_the_files_syntax_colours() {
        let patch = modified(edit());

        for line in &patch.lines[3..5] {
            let keyword = &line.text.spans[0];
            assert_eq!(keyword.content, "let", "{line:?}");
            assert!(keyword.style.fg.is_some(), "{line:?}");
        }
    }

    #[test]
    fn hunk_headers_give_both_starts_and_what_follows_the_marks() {
        for (header, old, new, scope) in [
            ("@@ -40,3 +41,4 @@ fn load()", 40, 41, "fn load()"),
            ("@@ -1 +1 @@", 1, 1, ""),
            ("@@@ -1,3 -2,3 +5,9 @@@ mod x {", 1, 5, "mod x"),
            ("@@ -8 +9 @@ use std::io;", 8, 9, ""),
            ("@@", 0, 0, ""),
        ] {
            let expected = HunkHeader { old, new, scope };
            assert_eq!(HunkHeader::parse(header), expected, "{header}");
        }
    }

    #[test]
    fn a_control_character_renders_inert() {
        let patch = modified(vec![
            DiffLine::Hunk("@@ -0,0 +1 @@".into()),
            DiffLine::Added("\x1b[2Jx".into()),
        ]);

        assert_eq!(patch.lines[2].text.to_string(), "^[[2Jx");
    }

    #[test]
    fn a_line_shown_otherwise_keeps_what_the_file_has() {
        for (text, source) in [
            ("    spaces(1)", None),
            ("    spaces(1)\r", None),
            ("\tx\ty\r", Some("\tx\ty")),
            ("a\x1bb", Some("a\x1bb")),
        ] {
            let hunk = || DiffLine::Hunk("@@ -1 +1 @@".into());
            for line in [DiffLine::Added, DiffLine::Context, DiffLine::Deleted] {
                let patch = modified(vec![hunk(), line(text.into())]);
                assert_eq!(patch.lines[2].source.as_deref(), source, "{text:?}");
            }
        }
    }

    #[test]
    fn a_rename_and_a_binary_say_so_under_their_names() {
        let renamed = Change::Renamed {
            from: PathBuf::from("old.txt"),
        };
        let patch = patch(&[
            file("new.txt", renamed, Body::Lines(vec![])),
            file("logo.png", Change::Untracked, Body::Binary),
        ]);

        let text: Vec<_> = shown(&patch).into_iter().map(|(.., text)| text).collect();
        assert_eq!(
            text,
            [
                "R new.txt",
                "renamed from old.txt",
                "? logo.png",
                "binary file"
            ]
        );
        assert_eq!(patch.hunks().count(), 0);
    }

    /// `edit()`, then a second hunk of one added line, `text`.
    fn two_hunks(text: &str) -> Patch {
        let mut lines = edit();
        lines.push(DiffLine::Hunk("@@ -90,0 +92 @@".into()));
        lines.push(DiffLine::Added(text.into()));
        modified(lines)
    }

    #[test]
    fn a_hunk_runs_to_the_next_and_starts_changing_after_its_context() {
        let patch = two_hunks("x");

        let hunks: Vec<_> = patch.hunks().collect();
        assert_eq!(hunks, [2..7, 8..9]);
        assert_eq!(patch.first_change(&hunks[0]), 3);
    }

    #[test]
    fn the_nearest_hunk_has_the_line_or_is_the_fewest_lines_away() {
        let patch = two_hunks("x");
        let numbers = |hunk: Range<usize>| {
            let lines = patch.lines[hunk].iter();
            lines.map(|line| (line.kind, line.number.map(NonZeroUsize::get)))
        };
        let last_of_first = numbers(2..7)
            .filter(|(kind, _)| *kind != LineKind::Removed)
            .filter_map(|(_, number)| number)
            .max()
            .unwrap();
        let nearest = |line| patch.nearest_hunk(NonZeroUsize::new(line).unwrap());

        assert_eq!(nearest(1), Some(0));
        assert_eq!(nearest(last_of_first), Some(0));
        assert_eq!(nearest(90), Some(1));
        assert_eq!(nearest(999), Some(1));
        assert_eq!(Patch::default().nearest_hunk(NonZeroUsize::MIN), None);
    }

    #[test]
    fn the_first_new_hunk_is_the_one_the_older_diff_lacks() {
        let older = two_hunks("x");

        assert_eq!(two_hunks("y").first_new_hunk(&older), Some(1));
        assert_eq!(two_hunks("x").first_new_hunk(&older), None);
        assert_eq!(older.first_new_hunk(&Patch::default()), Some(0));
    }
}
