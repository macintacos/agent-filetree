//! Syntax highlighting for the preview, in the terminal's ANSI slots.

use std::borrow::Cow;

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use syntect::easy::HighlightLines;
use syntect::highlighting::{Color, FontStyle, ScopeSelectors, StyleModifier, Theme, ThemeItem};
use syntect::parsing::{SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;
use two_face::theme::EmbeddedThemeName;

use crate::theme;

/// Columns between tab stops.
const TAB_WIDTH: usize = 4;

/// Bytes of a line the preview highlights; far wider than any pane, which never scrolls
/// sideways.
// ponytail: past the cap a line shows unstyled, and a string cut at the cap may colour the
// lines after it oddly; raise the cap if long lines ever need full colour.
const MAX_LINE_BYTES: usize = 4096;

/// The syntaxes and theme the preview highlights with.
#[derive(Debug)]
pub struct Highlighter {
    syntaxes: SyntaxSet,
    theme: Theme,
}

/// What two-face's `ansi` theme colours otherwise: scopes, then their slot, `None` for the
/// terminal's text colour. Terminal themes name slot 8 for comments and tune the rest to the part
/// each has here, so code looks as it does in an editor with the same theme.
const SLOTS: &[(&str, Option<u8>)] = &[
    ("comment, punctuation.definition.comment", Some(8)),
    ("string, constant.other.symbol", Some(3)),
    ("constant, constant.numeric, variable.language", Some(4)),
    (
        "entity.name.function, support.function, support.function.any-method, variable.function, \
         keyword.other.special-method, meta.require, entity.other.attribute-name",
        Some(2),
    ),
    (
        "entity.name, entity.name.class, entity.name.type.class, entity.other.inherited-class, \
         support.class, support.type",
        Some(6),
    ),
    ("entity.name.tag", Some(5)),
    ("variable.parameter", None),
    (HEADING, Some(4)),
];
const HEADING: &str = "markup.heading, markup.heading punctuation.definition.heading.begin, \
                       markup.heading entity.name.section";

impl Highlighter {
    /// two-face's syntaxes and its `ansi` theme, with [`SLOTS`] and bold Markdown headings.
    ///
    /// # Panics
    ///
    /// Never in practice: it parses constant scope selectors.
    #[must_use]
    pub fn load() -> Highlighter {
        let mut theme = two_face::theme::extra()
            .get(EmbeddedThemeName::Ansi)
            .clone();
        let ours = SLOTS.iter().map(|&(scopes, slot)| ThemeItem {
            scope: scopes
                .parse::<ScopeSelectors>()
                .expect("a constant scope selector"),
            style: StyleModifier {
                // The ansi theme's encoding: alpha 0 means `r` is a palette index, and 1 the
                // terminal's text colour.
                foreground: Some(Color {
                    r: slot.unwrap_or(0),
                    g: 0,
                    b: 0,
                    a: u8::from(slot.is_none()),
                }),
                background: None,
                font_style: (scopes == HEADING).then_some(FontStyle::BOLD),
            },
        });
        // Of two as specific as each other, the first wins.
        theme.scopes.splice(0..0, ours);

        Highlighter {
            syntaxes: two_face::syntax::extra_newlines(),
            theme,
        }
    }

    /// `text` highlighted as the syntax `name` picks (whole name, then extension, then first
    /// line, else plain text), each line inert; `None` once `stop` returns true.
    #[must_use]
    pub fn highlight(
        &self,
        name: &str,
        text: &str,
        stop: &dyn Fn() -> bool,
    ) -> Option<Vec<Line<'static>>> {
        let first_line = text.lines().next().unwrap_or_default();
        let syntax = self.syntax_for(name, first_line);
        let mut highlighter = HighlightLines::new(syntax, &self.theme);
        let mut lines = Vec::new();

        for line in LinesWithEndings::from(text) {
            if stop() {
                return None;
            }

            let content = line.strip_suffix('\n').unwrap_or(line);
            let content = content.strip_suffix('\r').unwrap_or(content);
            let (head, tail) = content.split_at(content.floor_char_boundary(MAX_LINE_BYTES));
            // The capped head still ends with the line's own ending, so syntect closes the line.
            let capped_line = if tail.is_empty() {
                Cow::Borrowed(line)
            } else {
                Cow::Owned(format!("{head}{}", &line[content.len()..]))
            };

            let segments = highlighter
                .highlight_line(&capped_line, &self.syntaxes)
                .unwrap_or_else(|error| {
                    tracing::debug!(syntax = syntax.name, %error, "highlighting failed");
                    vec![(syntect::highlighting::Style::default(), &capped_line)]
                });
            let styled = segments
                .into_iter()
                .map(|(style, text)| (to_ratatui(style), text));
            lines.push(inert_line(styled, head.len(), tail));
        }

        Some(lines)
    }

    fn syntax_for(&self, name: &str, first_line: &str) -> &SyntaxReference {
        let extension = name.rsplit_once('.').map(|(_, extension)| extension);

        self.syntaxes
            .find_syntax_by_extension(name)
            .or_else(|| extension.and_then(|e| self.syntaxes.find_syntax_by_extension(e)))
            .or_else(|| self.syntaxes.find_syntax_by_first_line(first_line))
            .unwrap_or_else(|| self.syntaxes.find_syntax_plain_text())
    }
}

/// A syntect style in the terminal's palette: alpha 0 is a palette index, anything else the
/// terminal default. The background is never set.
fn to_ratatui(style: syntect::highlighting::Style) -> Style {
    let mut out = Style::new();
    if style.foreground.a == 0 {
        out = out.fg(theme::palette(style.foreground.r));
    }

    for (font, modifier) in [
        (FontStyle::BOLD, Modifier::BOLD),
        (FontStyle::ITALIC, Modifier::ITALIC),
        (FontStyle::UNDERLINE, Modifier::UNDERLINED),
    ] {
        if style.font_style.contains(font) {
            out = out.add_modifier(modifier);
        }
    }

    out
}

/// One line's styled segments cut to their first `head_len` bytes, which drops the line
/// ending, then the unstyled `tail`, with control characters in caret notation and tabs
/// expanded.
fn inert_line<'a>(
    segments: impl Iterator<Item = (Style, &'a str)>,
    head_len: usize,
    tail: &str,
) -> Line<'static> {
    let mut remaining = head_len;
    let mut column = 0;
    let mut spans = Vec::new();

    for (style, text) in segments {
        let text = &text[..text.len().min(remaining)];
        remaining -= text.len();
        push_inert(text, style, &mut column, &mut spans);
    }
    push_inert(tail, Style::new(), &mut column, &mut spans);

    Line::from(spans)
}

/// `text` as one line's spans, made inert as [`push_inert`] does from column 0.
pub(super) fn inert(text: &str, style: Style) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    push_inert(text, style, &mut 0, &mut spans);
    spans
}

/// Pushes `text` as spans: printable runs in `style`, control characters as `^X` or `<xx>` in
/// [`theme::MUTED`], tabs as spaces to the next stop. `column` carries across segments.
// ponytail: a char counts as one column, so wide characters shift later tab stops; measure with
// unicode-width if that ever shows.
pub(super) fn push_inert(
    text: &str,
    style: Style,
    column: &mut usize,
    spans: &mut Vec<Span<'static>>,
) {
    let mut run = String::new();

    for c in text.chars() {
        if c == '\t' {
            let width = TAB_WIDTH - *column % TAB_WIDTH;
            run.extend(std::iter::repeat_n(' ', width));
            *column += width;
            continue;
        }
        let Some(shown) = caret_notation(c) else {
            run.push(c);
            *column += 1;
            continue;
        };
        if !run.is_empty() {
            spans.push(Span::styled(std::mem::take(&mut run), style));
        }
        *column += shown.chars().count();
        spans.push(Span::styled(shown, theme::MUTED));
    }

    if !run.is_empty() {
        spans.push(Span::styled(run, style));
    }
}

/// How neovim shows a control character: C0 and DEL in caret notation, C1 as `<xx>`.
fn caret_notation(c: char) -> Option<String> {
    match u32::from(c) {
        code @ 0..0x20 => Some(format!("^{}", char::from_u32(code + 0x40)?)),
        0x7f => Some("^?".to_owned()),
        code @ 0x80..0xa0 => Some(format!("<{code:02x}>")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::LazyLock;

    use ratatui::style::Color;

    use super::*;

    fn never() -> bool {
        false
    }

    static HIGHLIGHTER: LazyLock<Highlighter> = LazyLock::new(Highlighter::load);

    fn lines(name: &str, text: &str) -> Vec<Line<'static>> {
        HIGHLIGHTER.highlight(name, text, &never).unwrap()
    }

    fn plain(line: &Line) -> String {
        line.spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect()
    }

    #[test]
    fn picks_a_syntax_by_name_extension_and_first_line() {
        let highlighter = &*HIGHLIGHTER;
        let cases = [
            ("main.rs", "", "Rust"),
            ("app.ts", "", "TypeScript"),
            ("view.tsx", "", "TypeScriptReact"),
            ("README.md", "", "Markdown"),
            ("package.json", "", "JSON"),
            ("Cargo.toml", "", "TOML"),
            ("Cargo.lock", "", "TOML"),
            ("run", "#!/usr/bin/env bash", "Bourne Again Shell (bash)"),
            ("notes.unknownext", "", "Plain Text"),
        ];

        for (name, first_line, syntax) in cases {
            assert_eq!(
                highlighter.syntax_for(name, first_line).name,
                syntax,
                "{name}"
            );
        }
    }

    #[test]
    fn highlights_with_the_terminal_palette() {
        let lines = lines("main.rs", "fn main() {}\n");

        let fn_span = lines[0]
            .spans
            .iter()
            .find(|span| span.content == "fn")
            .unwrap();
        assert_eq!(fn_span.style.fg, Some(Color::Magenta));
        assert!(lines[0].spans.iter().all(|span| span.style.bg.is_none()));
    }

    #[test]
    fn code_takes_the_slots_terminal_themes_give_each_part() {
        let text = "// why\nconst MAX: u16 = 12;\nfn load(name: &str) -> Store { open(\"a\") }\n";
        let lines = lines("main.rs", text);
        let colour = |word: &str| {
            let mut spans = lines.iter().flat_map(|line| &line.spans);
            let span = spans.find(|span| span.content.contains(word));
            span.unwrap_or_else(|| panic!("no {word} in {lines:?}"))
                .style
                .fg
        };

        for (word, slot) in [
            ("why", Some(Color::Indexed(8))),
            ("const", Some(Color::Magenta)),
            ("MAX", Some(Color::Blue)),
            ("12", Some(Color::Blue)),
            ("load", Some(Color::Green)),
            ("name", None),
            ("open", Some(Color::Green)),
            ("\"", Some(Color::Yellow)),
        ] {
            assert_eq!(colour(word), slot, "{word}");
        }
    }

    #[test]
    fn markdown_headings_are_bold() {
        let lines = lines("README.md", "# Title\n");

        assert!(
            lines[0]
                .spans
                .iter()
                .all(|span| span.style.add_modifier.contains(Modifier::BOLD)),
            "{lines:?}"
        );
        let title = lines[0]
            .spans
            .iter()
            .find(|span| span.content.contains("Title"))
            .unwrap();
        assert_eq!(title.style.fg, Some(Color::Blue));
    }

    #[test]
    fn control_characters_render_in_caret_notation() {
        let cases = [
            ("\x1b[2J", "^[[2J"),
            ("\x07", "^G"),
            ("\x00", "^@"),
            ("a\rb", "a^Mb"),
            ("\x7f", "^?"),
            ("\u{9b}", "<9b>"),
            ("a\tb", "a   b"),
            ("abcd\te", "abcd    e"),
        ];

        for (text, shown) in cases {
            let line = &lines("notes.unknownext", text)[0];
            assert_eq!(plain(line), shown, "{text:?}");
            assert!(!plain(line).chars().any(char::is_control), "{text:?}");
            for span in &line.spans {
                if span.content.starts_with(['^', '<']) {
                    assert_eq!(span.style, theme::MUTED, "{text:?}");
                }
            }
        }
    }

    #[test]
    fn line_endings_are_stripped() {
        let lines = lines("notes.unknownext", "a\r\nb\n");

        let shown: Vec<String> = lines.iter().map(plain).collect();
        assert_eq!(shown, ["a", "b"]);
    }

    #[test]
    fn stops_when_asked() {
        assert!(
            HIGHLIGHTER
                .highlight("main.rs", "fn main() {}\n", &|| true)
                .is_none()
        );
    }

    #[test]
    fn a_line_past_the_cap_keeps_its_text_and_its_tail_is_unstyled() {
        let source = format!("let s = 1;{}\n", " fn".repeat(MAX_LINE_BYTES));

        let lines = lines("main.rs", &source);

        assert_eq!(plain(&lines[0]), source.trim_end());
        let mut at = 0;
        for span in &lines[0].spans {
            if at >= MAX_LINE_BYTES {
                assert_eq!(span.style.fg, None, "{:?}", span.content);
            }
            at += span.content.len();
        }
    }

    #[test]
    fn highlights_rust() {
        insta::assert_debug_snapshot!(lines(
            "main.rs",
            "// Greets the world.\nfn main() {\n    let name = \"world\";\n    println!(\"hello {name}\");\n}\n",
        ));
    }

    #[test]
    fn highlights_typescript() {
        insta::assert_debug_snapshot!(lines(
            "index.ts",
            "// Greets someone.\nexport function greet(name: string): string {\n  return `hello ${name}`;\n}\n",
        ));
    }

    #[test]
    fn highlights_markdown() {
        insta::assert_debug_snapshot!(lines(
            "README.md",
            "# Title\n\nSome **bold**, *italic* and `code`.\n\n```rust\nfn main() {}\n```\n",
        ));
    }

    #[test]
    fn highlights_json() {
        insta::assert_debug_snapshot!(lines(
            "package.json",
            "{\n  \"name\": \"demo\",\n  \"version\": 2,\n  \"private\": true\n}\n",
        ));
    }

    #[test]
    fn highlights_toml() {
        insta::assert_debug_snapshot!(lines(
            "Cargo.toml",
            "# The package.\n[package]\nname = \"demo\"\nserde = { version = \"1\" }\n",
        ));
    }
}
