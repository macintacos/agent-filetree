//! The text a review's comments are handed to the agent as.

use std::path::Path;

use super::comment::{Anchor, Comment, Remark};

/// What the text opens and closes with; a blank one adds nothing.
#[derive(Debug, Clone, Copy, Default)]
pub struct Framing<'a> {
    pub header: &'a str,
    pub footer: &'a str,
}

/// `comments` as one text for the agent: a block for each, by file and line, that names the place,
/// then says what it asks and the type of that. A blank line parts the blocks.
#[must_use]
pub fn submission<'a>(
    root: &Path,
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
        .map(|comment| block(root, comment))
        .collect();

    let parts = [
        framing.header.trim(),
        &blocks.join("\n\n"),
        framing.footer.trim(),
    ];
    let text = parts
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");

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
fn block(root: &Path, comment: &Comment) -> String {
    let path = root.join(&comment.path);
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
    let Remark { kind, body } = &comment.remark;
    format!("{}: {}", kind.name(), body.trim_end())
}

#[cfg(test)]
mod tests {
    use super::super::comment::{AnchorLine, Side, Stage};
    use super::*;

    const ROOT: &str = "/work/app";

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

    fn text(comments: &[Comment]) -> String {
        submission(Path::new(ROOT), comments, Framing::default())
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
    fn a_header_and_a_footer_stand_apart_from_the_blocks() {
        let framing = Framing {
            header: " Fix these.\n",
            footer: "\n",
        };
        let comments = [comment("a.rs", vec![], "Split it.")];

        assert_eq!(
            submission(Path::new(ROOT), &comments, framing),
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
