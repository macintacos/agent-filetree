//! The text a review's comments are handed to the agent as.

use std::path::Path;

use super::comment::{Anchor, Comment, Remark, Suggestion};
use crate::relative_if_below;

/// The fewest backticks that open or close a block of code.
const SHORTEST_FENCE: usize = 3;

/// What the text opens and closes with; a blank one adds nothing.
#[derive(Debug, Clone, Copy, Default)]
pub struct Framing<'a> {
    pub header: &'a str,
    pub footer: &'a str,
}

/// What the files of a review's comments are named from.
#[derive(Debug, Clone, Copy)]
pub struct Folders<'a> {
    /// The top of the repo under review.
    pub root: &'a Path,
    /// The folder the agent works in, if known. A file outside it is named by its absolute path.
    pub agent: Option<&'a Path>,
}

/// `comments` as one text for the agent: a block for each, by file and line, that names the place,
/// then says what it asks and the type of that. A blank line parts the blocks.
#[must_use]
pub fn submission<'a>(
    folders: Folders<'_>,
    comments: impl IntoIterator<Item = &'a Comment>,
    framing: Framing<'_>,
) -> String {
    let mut comments: Vec<_> = comments.into_iter().collect();
    comments.sort_by_key(|comment| {
        let numbers = comment.anchor.as_ref().map(Anchor::numbers);
        (&comment.path, numbers, comment.id)
    });
    let blocks: Vec<_> = comments
        .into_iter()
        .map(|comment| block(folders, comment))
        .collect();

    let parts = [
        framing.header.trim(),
        &blocks.join("\n\n"),
        framing.footer.trim(),
    ];
    let mut text = parts
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    // What the user types next would join the fence, which then closes nothing.
    if text.lines().next_back().is_some_and(is_fence) {
        text.push('\n');
    }

    // An ESC could end the paste early and turn the rest into key presses.
    text.replace(|c: char| c.is_control() && !matches!(c, '\n' | '\t'), "")
}

/// The place `anchor` is about in the file at `path`, or the file itself without one:
/// `src/app.rs:L4-L9`.
#[must_use]
pub fn reference(path: &str, anchor: Option<&Anchor>) -> String {
    match anchor.map(Anchor::numbers) {
        None => path.to_owned(),
        Some((first, last)) if first == last => format!("{path}:L{first}"),
        Some((first, last)) => format!("{path}:L{first}-L{last}"),
    }
}

/// One comment: its place, the lines it is about when the file no longer reads so, then what it
/// says.
fn block(folders: Folders<'_>, comment: &Comment) -> String {
    let path = folders.root.join(&comment.path);
    let path = folders
        .agent
        .map_or(&*path, |folder| relative_if_below(&path, folder));
    let place = reference(&path.to_string_lossy(), comment.anchor.as_ref());
    let says = says(comment);
    let Some(anchor) = &comment.anchor else {
        return format!("`{place}`\n{says}");
    };

    let why_quoted = if anchor.is_outdated {
        ", on lines that have changed since:"
    } else if anchor.is_removed() {
        ", on lines removed before it:"
    } else {
        return format!("`{place}`\n{says}");
    };
    let quote: String = anchor
        .lines
        .iter()
        .map(|line| format!("> {}", line.text).trim_end().to_owned() + "\n")
        .collect();

    format!("`{place}`{why_quoted}\n{quote}{says}")
}

/// The comment's type and its words, then the code it suggests.
fn says(comment: &Comment) -> String {
    let Remark {
        kind,
        body,
        suggestion,
    } = &comment.remark;
    let words = body.trim_end();
    let says = format!("{}: {words}", kind.name());

    match suggestion {
        None => says,
        Some(Suggestion::Delete) if words.is_empty() => says + "Delete these lines.",
        Some(Suggestion::Delete) => says + "\nDelete these lines.",
        // A fence opens a block only at the start of a line.
        Some(Suggestion::Replace(code)) => format!("{}\n{}", says.trim_end(), fenced(code)),
    }
}

/// `code` as a block that agents know how to put in place of a comment's lines, fenced as GitHub
/// fences one.
fn fenced(code: &str) -> String {
    let backticks = |line: &str| {
        let line = line.trim_start().bytes();
        line.take_while(|it| *it == b'`').count()
    };
    let longest = code.lines().map(backticks).max().unwrap_or_default();
    let fence = "`".repeat(SHORTEST_FENCE.max(longest + 1));

    format!("{fence}suggestion\n{code}\n{fence}")
}

fn is_fence(line: &str) -> bool {
    line.len() >= SHORTEST_FENCE && line.bytes().all(|it| it == b'`')
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::super::comment::{AnchorLine, CommentKind, Side, Stage};
    use super::*;

    const ROOT: &str = "/work/app";

    /// Folders that name each file by its absolute path.
    fn absolute() -> Folders<'static> {
        Folders {
            root: Path::new(ROOT),
            agent: None,
        }
    }

    fn line(side: Side, number: usize, text: &str) -> AnchorLine {
        AnchorLine {
            side,
            number,
            text: text.into(),
        }
    }

    fn comment(path: &str, lines: Vec<AnchorLine>, body: &str) -> Comment {
        let anchor = (!lines.is_empty()).then_some(Anchor {
            lines,
            is_outdated: false,
        });

        Comment {
            id: 0,
            path: path.into(),
            anchor,
            remark: Remark {
                body: body.into(),
                ..Remark::default()
            },
            stage: Stage::Saved,
        }
    }

    /// A comment on two lines of `path` that says `body` and makes this `suggestion`.
    fn suggesting(path: &str, body: &str, suggestion: Suggestion) -> Comment {
        let lines = vec![line(Side::Now, 4, "\tx(1)"), line(Side::Now, 5, "")];
        let mut comment = comment(path, lines, body);
        comment.remark.suggestion = Some(suggestion);

        comment
    }

    fn replace(code: &str) -> Suggestion {
        Suggestion::Replace(code.into())
    }

    fn text(comments: &[Comment]) -> String {
        submission(absolute(), comments, Framing::default())
    }

    #[test]
    fn names_each_place_then_the_feedback() {
        let lines = |numbers: &[usize]| {
            let lines = numbers.iter().map(|&number| line(Side::Now, number, "x"));
            lines.collect::<Vec<_>>()
        };
        let comments = [
            comment("src/b.rs", lines(&[12, 13]), "Say why.\n"),
            comment("src/a.rs", lines(&[40]), "Rename it.\n\nTwice."),
            comment("src/b.rs", lines(&[2]), "Drop this."),
            comment("src/b.rs", vec![], "Split the file."),
        ];

        insta::assert_snapshot!(text(&comments), @r"
        `/work/app/src/a.rs:L40`
        Feedback: Rename it.

        Twice.

        `/work/app/src/b.rs`
        Feedback: Split the file.

        `/work/app/src/b.rs:L2`
        Feedback: Drop this.

        `/work/app/src/b.rs:L12-L13`
        Feedback: Say why.
        ");
    }

    #[test]
    fn a_file_in_the_agents_folder_is_named_from_there() {
        let comments = [
            comment("src/a.rs", vec![], "Split it."),
            comment("docs/b.md", vec![], "Cut it."),
        ];
        for (agent, named) in [
            ("/work/app", ["`docs/b.md`", "`src/a.rs`"]),
            ("/work/app/src", ["`/work/app/docs/b.md`", "`a.rs`"]),
        ] {
            let folders = Folders {
                agent: Some(Path::new(agent)),
                ..absolute()
            };

            let text = submission(folders, &comments, Framing::default());

            let places: Vec<_> = text.lines().filter(|it| it.starts_with('`')).collect();
            assert_eq!(places, named, "{agent}");
        }
    }

    #[test]
    fn quotes_lines_the_agent_can_no_longer_read() {
        let removed = vec![
            line(Side::Removed, 48, "let row = get(id);"),
            line(Side::Removed, 48, ""),
        ];
        let mut rewritten = comment("a.rs", vec![line(Side::Now, 60, "drop(guard);")], "Why?");
        rewritten.anchor.as_mut().unwrap().is_outdated = true;

        insta::assert_snapshot!(text(&[comment("a.rs", removed, "Keep it."), rewritten]), @r"
        `/work/app/a.rs:L48`, on lines removed before it:
        > let row = get(id);
        >
        Feedback: Keep it.

        `/work/app/a.rs:L60`, on lines that have changed since:
        > drop(guard);
        Feedback: Why?
        ");
    }

    #[test]
    fn a_suggestion_follows_what_the_comment_says() {
        let mut nit = suggesting("b.go", "Tidier:", replace("\tx(2)\n      y()"));
        nit.remark.kind = CommentKind::Nit;
        let text = text(&[
            suggesting("a.rs", "", replace("    x(2)\ty()")),
            nit,
            suggesting("c.rs", "", Suggestion::Delete),
            suggesting("d.rs", "Unused.\n", Suggestion::Delete),
            suggesting("e.rs", "One blank:", replace("")),
        ]);

        insta::assert_snapshot!(text.replace('\t', "<tab>"), @r"
        `/work/app/a.rs:L4-L5`
        Feedback:
        ```suggestion
            x(2)<tab>y()
        ```

        `/work/app/b.go:L4-L5`
        Nit: Tidier:
        ```suggestion
        <tab>x(2)
              y()
        ```

        `/work/app/c.rs:L4-L5`
        Feedback: Delete these lines.

        `/work/app/d.rs:L4-L5`
        Feedback: Unused.
        Delete these lines.

        `/work/app/e.rs:L4-L5`
        Feedback: One blank:
        ```suggestion

        ```
        ");
    }

    #[test]
    fn what_is_typed_after_a_closing_fence_starts_a_line() {
        let suggested = text(&[suggesting("a.rs", "", replace("x(2)"))]);
        assert!(suggested.ends_with("\n```\n"), "{suggested:?}");

        let words = text(&[comment("a.rs", vec![], "Split it.")]);
        assert!(words.ends_with("Split it."), "{words:?}");
    }

    proptest! {
        /// Whatever the code, the first line that could close its block is the block's last.
        #[test]
        fn nothing_in_the_code_closes_its_block(code in "([`a \n]|```){0,24}") {
            let block = fenced(&code);
            let mut lines = block.lines();
            let fence = lines.next().unwrap().strip_suffix("suggestion").unwrap();
            let closes = |line: &str| {
                let line = line.trim();
                line.len() >= fence.len() && line.bytes().all(|it| it == b'`')
            };

            let inside: Vec<_> = lines.by_ref().take_while(|line| !closes(line)).collect();

            prop_assert_eq!(inside.join("\n"), code);
            prop_assert_eq!(lines.next(), None);
        }
    }

    #[test]
    fn a_header_and_a_footer_stand_apart_from_the_blocks() {
        let framing = Framing {
            header: " Fix these.\n",
            footer: "\n",
        };
        let comments = [comment("a.rs", vec![], "Split it.")];

        assert_eq!(
            submission(absolute(), &comments, framing),
            "Fix these.\n\n`/work/app/a.rs`\nFeedback: Split it."
        );
    }

    #[test]
    fn holds_no_character_that_could_end_the_paste() {
        let comments = [comment(
            "a\x1b.rs",
            vec![line(Side::Removed, 1, "\x1b[201~rm")],
            "a\x1b[201~\tb\r\nc",
        )];

        let text = text(&comments);

        assert!(
            !text.contains(|c: char| c.is_control() && !matches!(c, '\n' | '\t')),
            "{text:?}"
        );
        assert!(text.ends_with("Feedback: a[201~\tb\nc"), "{text:?}");
    }
}
