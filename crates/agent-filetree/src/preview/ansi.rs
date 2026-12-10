//! A pager's output as preview lines: SGR colours and styles kept as ratatui styles, every
//! other escape dropped, and control characters made inert.

use anstyle_parse::{Params, ParamsIter, Parser, Perform};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use super::highlight::push_inert;
use crate::theme;

/// `output`'s lines, from a pager told the preview is `width` columns wide; a style carries
/// across line breaks, as on a terminal.
pub(super) fn lines(output: &[u8], width: u16) -> Vec<Line<'static>> {
    let mut painter = Painter {
        width: usize::from(width),
        ..Painter::default()
    };
    let mut parser = <Parser>::new();
    for &byte in output {
        parser.advance(&mut painter, byte);
    }
    painter.finish()
}

/// Builds lines from the parser's calls; anything it has no method for is dropped.
#[derive(Debug, Default)]
struct Painter {
    lines: Vec<Line<'static>>,
    /// The current line's text, in runs of one style.
    runs: Vec<(Style, String)>,
    style: Style,
    /// The background erasing to the line's end left, which pads the line to `width`.
    fill: Option<Color>,
    width: usize,
}

impl Painter {
    fn push(&mut self, c: char) {
        match self.runs.last_mut() {
            Some((style, run)) if *style == self.style => run.push(c),
            _ => self.runs.push((self.style, c.to_string())),
        }
    }

    fn end_line(&mut self) {
        let mut spans = Vec::new();
        let mut column = 0;
        for (style, run) in self.runs.drain(..) {
            push_inert(&run, style, &mut column, &mut spans);
        }

        let mut line = Line::from(spans);
        if let Some(fill) = self.fill.take() {
            let pad = self.width.saturating_sub(line.width());
            line.push_span(Span::styled(" ".repeat(pad), Style::new().bg(fill)));
        }
        self.lines.push(line);
    }

    fn finish(mut self) -> Vec<Line<'static>> {
        if !self.runs.is_empty() {
            self.end_line();
        }
        self.lines
    }
}

impl Perform for Painter {
    fn print(&mut self, c: char) {
        self.push(c);
    }

    fn execute(&mut self, byte: u8) {
        if byte == b'\n' {
            self.end_line();
        } else {
            self.push(char::from(byte));
        }
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], ignore: bool, action: u8) {
        if ignore || !intermediates.is_empty() {
            return;
        }
        match action {
            b'm' => self.style = sgr(self.style, params),
            // Erase to the line's end: how delta carries a line's background to the edge.
            b'K' if params.iter().all(|param| param == [0]) => self.fill = self.style.bg,
            _ => {}
        }
    }
}

/// `style` after the SGR `params`; codes it doesn't know are skipped.
fn sgr(mut style: Style, params: &Params) -> Style {
    if params.is_empty() {
        return Style::new();
    }

    let mut params = params.iter();
    while let Some(param) = params.next() {
        let [code, sub @ ..] = param else { continue };
        let modifiers = &mut style.add_modifier;
        match code {
            0 => style = Style::new(),
            1 => modifiers.insert(Modifier::BOLD),
            2 => modifiers.insert(Modifier::DIM),
            3 => modifiers.insert(Modifier::ITALIC),
            4 => modifiers.insert(Modifier::UNDERLINED),
            7 => modifiers.insert(Modifier::REVERSED),
            9 => modifiers.insert(Modifier::CROSSED_OUT),
            22 => modifiers.remove(Modifier::BOLD | Modifier::DIM),
            23 => modifiers.remove(Modifier::ITALIC),
            24 => modifiers.remove(Modifier::UNDERLINED),
            27 => modifiers.remove(Modifier::REVERSED),
            29 => modifiers.remove(Modifier::CROSSED_OUT),
            30..=37 => style.fg = palette(code - 30),
            90..=97 => style.fg = palette(code - 90 + 8),
            38 => style.fg = extended(sub, &mut params).or(style.fg),
            39 => style.fg = None,
            40..=47 => style.bg = palette(code - 40),
            100..=107 => style.bg = palette(code - 100 + 8),
            48 => style.bg = extended(sub, &mut params).or(style.bg),
            49 => style.bg = None,
            // An underline colour: dropped, but its parameters are consumed.
            58 => {
                extended(sub, &mut params);
            }
            _ => {}
        }
    }

    style
}

/// A `38` or `48` colour, `5;n` or `2;r;g;b` in the params after it, or the same after
/// colons in its own (`38:2::r:g:b`, the colour space id empty or given).
fn extended(sub: &[u16], rest: &mut ParamsIter<'_>) -> Option<Color> {
    let mut values = sub.to_vec();
    if values.is_empty() {
        let kind = *rest.next()?.first()?;
        let count = match kind {
            5 => 1,
            2 => 3,
            _ => return None,
        };
        values.push(kind);
        for _ in 0..count {
            values.push(*rest.next()?.first()?);
        }
    }

    let byte = |value: &u16| u8::try_from(*value).ok();
    match values.as_slice() {
        [5, index] => palette(*index),
        [2, r, g, b] | [2, _, r, g, b] => Some(Color::Rgb(byte(r)?, byte(g)?, byte(b)?)),
        _ => None,
    }
}

fn palette(index: u16) -> Option<Color> {
    u8::try_from(index).ok().map(theme::palette)
}

#[cfg(test)]
mod tests {
    use ratatui::style::{Color, Modifier, Style};
    use ratatui::text::Line;

    use super::lines as lines_at;

    /// `output`'s lines from a pager told nothing of the width.
    fn lines(output: &[u8]) -> Vec<Line<'static>> {
        lines_at(output, 0)
    }

    fn text(line: &Line) -> String {
        line.spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect()
    }

    fn styled(line: &Line) -> Vec<(String, Style)> {
        line.spans
            .iter()
            .map(|span| (span.content.to_string(), span.style))
            .collect()
    }

    #[test]
    fn keeps_sgr_colours_and_styles() {
        let lines = lines(
            b"\x1b[1;31mred\x1b[0m plain \x1b[38;5;208mindexed\x1b[38;2;1;2;3;48;5;4mrgb\x1b[m\n",
        );

        assert_eq!(
            styled(&lines[0]),
            [
                (
                    "red".to_owned(),
                    Style::new().fg(Color::Red).add_modifier(Modifier::BOLD)
                ),
                (" plain ".to_owned(), Style::new()),
                ("indexed".to_owned(), Style::new().fg(Color::Indexed(208))),
                (
                    "rgb".to_owned(),
                    Style::new().fg(Color::Rgb(1, 2, 3)).bg(Color::Blue)
                ),
            ]
        );
    }

    #[test]
    fn reads_colon_separated_and_bright_colours() {
        let lines = lines(b"\x1b[38:2::9:8:7mrgb\x1b[92;22;3mbright\n");

        assert_eq!(
            styled(&lines[0]),
            [
                ("rgb".to_owned(), Style::new().fg(Color::Rgb(9, 8, 7))),
                (
                    "bright".to_owned(),
                    Style::new()
                        .fg(Color::Indexed(10))
                        .add_modifier(Modifier::ITALIC)
                ),
            ]
        );
    }

    #[test]
    fn an_underline_colour_is_dropped_with_its_parameters() {
        let lines = lines(b"\x1b[58;2;1;7;9mrgb\x1b[58;5;3;1mindexed\n");

        assert_eq!(
            styled(&lines[0]),
            [
                ("rgb".to_owned(), Style::new()),
                (
                    "indexed".to_owned(),
                    Style::new().add_modifier(Modifier::BOLD)
                ),
            ]
        );
    }

    #[test]
    fn a_style_carries_to_the_next_line_until_reset() {
        let lines = lines(b"\x1b[32mone\ntwo\x1b[39m three\n");

        assert_eq!(lines[1].spans[0].style, Style::new().fg(Color::Green));
        assert_eq!(lines[1].spans[1].style, Style::new());
    }

    #[test]
    fn drops_every_other_escape() {
        let lines = lines(
            b"\x1b]8;;file:///etc/passwd\x1b\\link\x1b]8;;\x1b\\ \x1b]0;title\x07\x1b[2J\x1b[H\x1b[5Aclear\x1bPq#0\x1b\\\x1bc\x1b7 done\n",
        );

        assert_eq!(lines.len(), 1);
        assert_eq!(text(&lines[0]), "link clear done");
        assert!(
            lines[0].spans.iter().all(|span| span.style == Style::new()),
            "{lines:?}"
        );
    }

    #[test]
    fn control_characters_render_inert() {
        let lines = lines("bell\x07 csi\u{9b}2J\n".as_bytes());

        assert_eq!(text(&lines[0]), "bell^G csi<9b>2J");
    }

    #[test]
    fn erasing_to_the_line_end_fills_the_rest_of_the_width_with_the_background() {
        let lines = lines_at(b"\x1b[2m1\x1b[48;5;22;1mx\x1b[0K\x1b[0m\nplain\x1b[K\n", 5);

        let fill = Style::new().bg(Color::Indexed(22));
        assert_eq!(
            styled(&lines[0]),
            [
                ("1".to_owned(), Style::new().add_modifier(Modifier::DIM)),
                (
                    "x".to_owned(),
                    fill.add_modifier(Modifier::BOLD | Modifier::DIM)
                ),
                ("   ".to_owned(), fill),
            ]
        );
        assert_eq!(text(&lines[1]), "plain");
    }

    #[test]
    fn splits_lines_keeping_blank_and_unterminated_ones() {
        let lines = lines(b"a\n\nb");

        assert_eq!(lines.iter().map(text).collect::<Vec<_>>(), ["a", "", "b"]);
    }
}
