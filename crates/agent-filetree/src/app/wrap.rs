//! Breaks a line of code into rows where code breaks: at a space, or else beside punctuation.

use std::ops::Range;

use ratatui::buffer::CellWidth;
use ratatui::style::Style;
use ratatui::text::Span;

/// What carries on from the name or bracket before it, and so can start a row.
const CARRIES_ON: [&str; 14] = [
    ".", "..", "::", "->", "=>", "?.", "||", "!=", ">=", "=", "+", "*", "%", "&",
];

/// One grapheme of a line.
struct Cell {
    at: Range<usize>,
    columns: usize,
    is_space: bool,
}

/// The byte ranges of `text`'s rows: the first at most `first` columns wide, and the others `rest`.
/// A row ends at the last space that fits, else at the last punctuation, and inside a word only
/// when the word is wider than the row. The spaces at a break belong to neither row. Measured with
/// `cell_width`, as ratatui places text.
pub(crate) fn wrap(text: &str, first: usize, rest: usize) -> Vec<Range<usize>> {
    // No text takes more columns than bytes.
    if text.len() <= first || rest == 0 {
        return std::iter::once(0..text.len()).collect();
    }

    let line = Span::raw(text);
    let cells: Vec<Cell> = line
        .styled_graphemes(Style::new())
        .scan(0, |end, grapheme| {
            let start = *end;
            *end += grapheme.symbol.len();
            Some(Cell {
                at: start..*end,
                columns: usize::from(grapheme.symbol.cell_width()),
                is_space: grapheme.symbol == " ",
            })
        })
        .collect();

    let mut rows = Vec::new();
    let mut left = &cells[..];
    while let Some(start) = left.first() {
        let room = if rows.is_empty() { first } else { rest };
        let (row, after) = left.split_at(row_len(text, left, room));
        let end = row.iter().rfind(|cell| !cell.is_space);
        rows.push(start.at.start..end.map_or(start.at.start, |cell| cell.at.end));

        let spaces = after.iter().take_while(|cell| cell.is_space).count();
        left = &after[spaces..];
    }

    rows
}

/// How many of `cells`, the rest of `text`, the next row takes in `room` columns.
fn row_len(text: &str, cells: &[Cell], room: usize) -> usize {
    let mut used = 0;
    let fit = cells
        .iter()
        .take_while(|cell| {
            used += cell.columns;
            used <= room
        })
        .count();
    if fit == cells.len() {
        return fit;
    }

    let last_end = |can_end: &dyn Fn(usize) -> bool| (1..=fit).rev().find(|&end| can_end(end));
    let space = last_end(&|end| cells[end - 1].is_space || cells[end].is_space);
    if let Some(end) = space
        && !is_lone_word(text, &cells[..end])
    {
        return end;
    }

    // A lone word, such as a keyword, reads with the start of what follows it.
    let past_word = space.unwrap_or(0);
    let last_break = |kind| {
        last_end(&|end| end > past_word && break_at(text, cells[end].at.start) == Some(kind))
    };
    last_break(Break::Between)
        .or_else(|| last_break(Break::InPath))
        .or(space)
        .unwrap_or_else(|| cut(text, cells, fit, room))
}

/// Whether `row` holds one name and nothing else.
fn is_lone_word(text: &str, row: &[Cell]) -> bool {
    let mut cells = row.iter().rev().skip_while(|cell| cell.is_space);
    cells.all(|cell| is_name(text, cell))
}

/// Where to cut `cells` when no row can end in the first `fit` of them: there, or before the name
/// that is there if a row of `room` columns could hold all of it.
fn cut(text: &str, cells: &[Cell], fit: usize, room: usize) -> usize {
    let is_name = |cell: &Cell| is_name(text, cell);
    let start = cells[..fit].iter().rposition(|cell| !is_name(cell));
    let start = start.map_or(0, |before| before + 1);

    // One cell more than fits tells enough of a name that runs on.
    let name = cells[start..].iter().take(room + 1);
    let name = name.take_while(|cell| is_name(cell));
    let columns: usize = name.map(|cell| cell.columns).sum();
    if start > 0 && is_name(&cells[fit]) && columns <= room {
        start
    } else {
        fit.max(1)
    }
}

fn is_name(text: &str, cell: &Cell) -> bool {
    text[cell.at.clone()].starts_with(is_name_char)
}

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Where a row can end in a run without spaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Break {
    /// After an opening bracket or a separator, or before what carries on from a closing bracket.
    Between,
    /// Between the names of a path such as `self.store`.
    InPath,
}

/// How a row can end before the byte `at` of `text`, which has no space beside it; `None` when it
/// cannot.
fn break_at(text: &str, at: usize) -> Option<Break> {
    let (before, after) = text.split_at(at);
    let last = before.chars().next_back()?;

    // Rust's `?` ends the call before it, and TypeScript's `?.` starts the member after it.
    let ends_call = |text: &str| text.ends_with(')') || text.ends_with("await");

    let is_break = match last {
        '?' => ends_call(&before[..at - 1]) && after.starts_with('.'),
        _ if after.starts_with("?.") => is_name_char(last) && !ends_call(before),
        '(' | '[' | '{' | ',' | ';' => !after.starts_with([')', ']', '}', ',', ';']),
        // Not inside `//`, `/*`, `</` or `/>`.
        '/' => !after.starts_with(['/', '*', '>']) && !before.ends_with("</"),
        '>' => after.starts_with(['.', ':', '<']),
        '"' => !opens_string(&before[..at - 1]) && carries_on(last, after),
        ')' | ']' | '}' => carries_on(last, after),
        // Inside a name nothing carries on, and testing every operator there is slow.
        _ => is_name_char(last) && !after.starts_with(is_name_char) && carries_on(last, after),
    };
    let kind = if last == '>' || is_name_char(last) {
        Break::InPath
    } else {
        Break::Between
    };

    is_break.then_some(kind)
}

/// Whether a quote after `before` starts a string rather than ends one.
fn opens_string(before: &str) -> bool {
    before.is_empty() || before.ends_with([' ', '(', '[', '{', ',', '=', ':'])
}

/// Whether `after` starts with an operator that has something after it, and that is not the point of
/// a number such as `1.5`.
fn carries_on(last: char, after: &str) -> bool {
    let is_digit = |c: char| c.is_ascii_digit();
    if is_digit(last)
        && after
            .strip_prefix('.')
            .is_some_and(|it| it.starts_with(is_digit))
    {
        return false;
    }

    after.starts_with('<')
        || CARRIES_ON
            .iter()
            .filter_map(|operator| after.strip_prefix(operator))
            .any(|operand| {
                !operand.is_empty()
                    && !operand.starts_with([' ', ')', ']', '}', ',', ';', '.', '"'])
            })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rows `text` takes, each at most `width` columns wide.
    fn wrapped(text: &str, width: usize) -> Vec<&str> {
        wrap(text, width, width)
            .into_iter()
            .map(|row| &text[row])
            .collect()
    }

    #[test]
    fn a_row_ends_at_the_last_space_that_fits() {
        for (text, width, rows) in [
            (
                "let id: Id = load(a, b);",
                17,
                &["let id: Id =", "load(a, b);"][..],
            ),
            ("one two", 3, &["one", "two"]),
            ("one   two  ", 5, &["one", "two"]),
            ("a b", 3, &["a b"]),
            ("", 0, &[""]),
        ] {
            assert_eq!(wrapped(text, width), rows, "{text}");
        }
    }

    #[test]
    fn a_run_without_spaces_breaks_beside_its_punctuation() {
        for (text, width, rows) in [
            (
                "self.store.touch(id)",
                12,
                &["self.store", ".touch(id)"][..],
            ),
            ("Session::from(row)", 9, &["Session", "::from(", "row)"]),
            ("crates/api/src/lib.rs", 12, &["crates/api/", "src/lib.rs"]),
            ("https://example.com", 12, &["https://", "example.com"]),
            ("session?.user", 9, &["session", "?.user"]),
            ("get(id).await?.ok()", 15, &["get(id).await?", ".ok()"]),
            ("load(id)?.user", 11, &["load(id)?", ".user"]),
            ("\"session\".into()", 11, &["\"session\"", ".into()"]),
            ("collect::<Vec<_>>()", 13, &["collect::<Vec", "<_>>()"]),
        ] {
            assert_eq!(wrapped(text, width), rows, "{text}");
        }
    }

    #[test]
    fn a_path_breaks_only_when_nothing_around_it_can() {
        for (text, width, rows) in [
            (
                "Err(AuthError::Expired)",
                20,
                &["Err(", "AuthError::Expired)"][..],
            ),
            ("renew(self.closes_at)", 16, &["renew(", "self.closes_at)"]),
            (
                "headers().get(name::X)",
                20,
                &["headers().get(", "name::X)"],
            ),
        ] {
            assert_eq!(wrapped(text, width), rows, "{text}");
        }
    }

    #[test]
    fn a_lone_word_shares_its_row_when_what_follows_can_break() {
        for (text, width, rows) in [
            (
                "return Err(Error::Expired);",
                26,
                &["return Err(", "Error::Expired);"][..],
            ),
            (
                "use super::refresh::Window;",
                24,
                &["use super::refresh", "::Window;"],
            ),
            (
                "return expired_session;",
                20,
                &["return", "expired_session;"],
            ),
            ("lives under web/src", 16, &["lives under", "web/src"]),
        ] {
            assert_eq!(wrapped(text, width), rows, "{text}");
        }
    }

    #[test]
    fn punctuation_that_belongs_together_stays_together() {
        for (text, at) in [
            ("load()", 5),
            ("a//b", 2),
            ("</div>", 2),
            ("1.5", 1),
            ("a?;", 1),
            ("end.", 3),
            ("a::b", 2),
            ("a>=b", 2),
            ("\".env\"", 1),
            ("(\".env\")", 2),
        ] {
            assert_eq!(break_at(text, at), None, "{text} at {at}");
        }
    }

    #[test]
    fn only_a_word_wider_than_the_row_breaks_inside() {
        assert_eq!(wrapped("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(wrapped("f(abcdefgh)", 9), ["f(", "abcdefgh)"]);
    }

    #[test]
    fn a_lines_rows_fit_their_room_and_join_back_to_the_line() {
        let wide = "let 名前 = 読み込む(セッション, \"有効期限\")?.更新する(今); // 期限が切れたら";
        let hang = 2;
        for line in include_str!("mouse.rs").lines().chain([wide]) {
            for width in 8..=80 {
                let rows = wrap(line, width, width - hang);

                let mut end = 0;
                for (index, row) in rows.iter().enumerate() {
                    let room = if index == 0 { width } else { width - hang };
                    let text = &line[row.clone()];
                    assert!(Span::raw(text).width() <= room, "{width}: {text:?}");
                    let left_out = &line[end..row.start];
                    assert_eq!(left_out.trim_matches(' '), "", "{width}: {line}");
                    end = row.end;
                }
                assert_eq!(line[end..].trim_matches(' '), "", "{width}: {line}");
            }
        }
    }

    #[test]
    fn no_name_in_real_code_breaks_where_a_row_could_hold_it() {
        for line in include_str!("mouse.rs").lines().map(str::trim) {
            for width in 8..70 {
                for row in wrap(line, width, width) {
                    let (before, after) = line.split_at(row.end);
                    let head = before
                        .rsplit(|c| !is_name_char(c))
                        .next()
                        .unwrap_or_default();
                    let tail = after.split(|c| !is_name_char(c)).next().unwrap_or_default();
                    assert!(
                        head.is_empty() || tail.is_empty() || head.len() + tail.len() > width,
                        "{width}: {head}|{tail} in {line}"
                    );
                }
            }
        }
    }
}
