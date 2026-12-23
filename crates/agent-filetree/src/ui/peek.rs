//! A file's peek: a block under its row, over the guides, on the pointer's ground.

use std::time::SystemTime;

use agent_filetree::preview::{Content, LineKind, PatchLine};
use agent_filetree::theme::{Glyphs, Ground, Ink};
use agent_filetree_core::FeedLine;
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::expander::Glyph;
use super::trail::{reason, trail};
use super::{code, cut_end, expander, page, saturate};
use crate::app::{App, Indent, LineAt, PeekRow, Place, Target};

/// The blank cell before everything but code.
const MARGIN: u16 = 1;
/// The column code starts at: a blank, the sign and a blank.
const CODE_X: u16 = 3;

/// Draws the rows of the open peek that show in `tree`, the tree's area.
pub(super) fn draw(frame: &mut Frame, app: &App, tree: Rect, now: SystemTime) {
    let (Some(peek), Some(content), Some(path)) =
        (app.peek(), app.preview_content(), app.preview_path())
    else {
        return;
    };
    let calls: Vec<&FeedLine> = app.calls_on(path).collect();
    let view = PeekView {
        app,
        content,
        calls,
        now,
    };

    let mut indents = app.peek_indents().into_iter();
    let rows: Vec<(PeekRow, Indent)> = peek
        .rows()
        .map(|row| match row {
            PeekRow::Line(_) => (row, indents.next().unwrap_or_default()),
            _ => (row, Indent::default()),
        })
        .collect();
    let lines = app.tree_lines();
    for (line, area) in (app.offset()..lines.len()).zip(tree.rows()) {
        if let Some(LineAt::Block(index)) = lines.at(line)
            && let Some(&(row, indent)) = rows.get(index)
        {
            view.draw_row(row, indent, area, frame.buffer_mut());
            if index + 1 < rows.len() {
                continue;
            }
            if app.is_hovered(Target::Peek) {
                frame.buffer_mut().set_style(area, Modifier::BOLD);
            }
            if let Some(control) = expander::target(app, area) {
                expander::light(frame.buffer_mut(), app, control, Glyph::Last);
            }
        }
    }
}

/// The cells of `tree`, the tree's area, that the open peek and its row show in.
pub(super) fn card(app: &App, tree: Rect) -> Option<Rect> {
    let (row, lines) = (app.peek_row()?, app.tree_lines());
    let [top, bottom] = [row, row + 1]
        .map(|row| saturate(lines.line_of(row).saturating_sub(app.offset())))
        .map(|line| tree.y.saturating_add(line).min(tree.bottom()));

    Some(Rect {
        y: top,
        height: bottom - top,
        ..tree
    })
}

struct PeekView<'a> {
    app: &'a App,
    content: &'a Content,
    calls: Vec<&'a FeedLine>,
    now: SystemTime,
}

impl PeekView<'_> {
    fn draw_row(&self, row: PeekRow, indent: Indent, area: Rect, buf: &mut Buffer) {
        let shades = self.app.shades();
        let glyphs = self.app.glyphs();
        let quiet = Style::new().fg(shades.ink(Ink::Quiet));
        let mut text = Rect {
            x: area.x + MARGIN.min(area.width),
            width: area.width.saturating_sub(MARGIN),
            ..area
        };
        // Either is the last row.
        if matches!(row, PeekRow::Place(_) | PeekRow::Notice) {
            text = expander::draw(buf, self.app, text);
        }
        let room = usize::from(text.width);
        let mut kind = LineKind::Context;

        match row {
            PeekRow::Trail => {
                let line = trail(&self.calls, room, glyphs, quiet, self.now);
                buf.set_line(text.x, text.y, &line, text.width);
            }
            PeekRow::Trouble => {
                let last = self.calls.last();
                if let Some(reason) = last.and_then(|call| reason(call, room, glyphs)) {
                    buf.set_span(text.x, text.y, &reason, text.width);
                }
            }
            PeekRow::Line(index) => kind = self.draw_code(index, indent, area, buf),
            PeekRow::Notice => {
                if let Some(notice) = page::notice(self.content, text.width, glyphs) {
                    let notice = Line::styled(notice, quiet);
                    buf.set_line(text.x, text.y, &notice, text.width);
                }
            }
            PeekRow::Place(place) => draw_place(place, glyphs, quiet, text, buf),
        }

        code::lay_kind(buf, area, &shades, kind, Ground::Hover);
    }

    /// Draws the content's line at `index`, cut at the right edge, and says what kind it is.
    fn draw_code(&self, index: usize, indent: Indent, area: Rect, buf: &mut Buffer) -> LineKind {
        let (kind, line) = match self.content {
            Content::Diff { patch, .. } => match patch.lines.get(index) {
                Some(PatchLine { kind, text, .. }) => (*kind, text),
                None => return LineKind::Context,
            },
            Content::Text { lines, .. } => match lines.get(index) {
                Some(line) => (LineKind::Context, line),
                None => return LineKind::Context,
            },
            _ => return LineKind::Context,
        };
        let sign = Rect {
            x: area.x + MARGIN.min(area.width),
            width: area.width.saturating_sub(MARGIN),
            ..area
        };
        code::draw_sign(buf, sign, kind);

        let len: usize = line.spans.iter().map(|span| span.content.len()).sum();
        let shown = code::slice(line, &(indent.in_file..len));
        let code_x = CODE_X
            .saturating_add(saturate(indent.drawn))
            .min(area.width);
        let width = area.width - code_x;
        buf.set_line(area.x + code_x, area.y, &shown, width);
        if shown.width() > usize::from(width) && width > 0 {
            let ellipsis = self.app.glyphs().ellipsis;
            let cells = saturate(Span::raw(ellipsis).width()).min(width);
            let quiet = Style::new().fg(self.app.shades().ink(Ink::Quiet));
            buf.set_stringn(
                area.right() - cells,
                area.y,
                ellipsis,
                usize::from(cells),
                quiet,
            );
        }

        kind
    }
}

/// Draws where the peek is in its file, and the enter key's glyph at the right.
fn draw_place(place: Place, glyphs: &Glyphs, quiet: Style, area: Rect, buf: &mut Buffer) {
    let enter = Span::styled(glyphs.enter, quiet);
    let enter_width = saturate(enter.width());
    let room = usize::from(area.width.saturating_sub(enter_width + 1));

    let words = place_forms(place, glyphs);
    let text = words
        .iter()
        .find(|words| Span::raw(words.as_str()).width() <= room)
        .cloned()
        .unwrap_or_else(|| cut_end(&words[words.len() - 1], room, glyphs.ellipsis));
    buf.set_span(area.x, area.y, &Span::styled(text, quiet), area.width);
    if area.width >= enter_width {
        let x = area.right() - enter_width;
        buf.set_span(x, area.y, &enter, enter_width);
    }
}

/// What the last row says, longest first.
fn place_forms(place: Place, glyphs: &Glyphs) -> Vec<String> {
    let lines = |count| if count == 1 { "line" } else { "lines" };
    match place {
        Place::Change { line, nth, of } => {
            let line = line.map_or_default(|line| format!("line {line} {} ", glyphs.separator));
            if of == 1 {
                vec![format!("{line}1 change")]
            } else {
                vec![
                    format!("{line}{nth} of {of} changes"),
                    format!("{line}{nth} of {of}"),
                ]
            }
        }
        Place::Above(count) => vec![format!("{count} more {}", lines(count))],
        Place::Whole(count) => vec![format!("{count} {}", lines(count))],
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;
    use std::sync::Arc;

    use agent_filetree::preview::{Outcome, Patch, PreviewDone};
    use agent_filetree::rex::Request;
    use agent_filetree::theme::{GlyphSet, Shades};
    use crossterm::event::Event;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::style::Color;

    use super::*;
    use crate::app::{AppEvent, flow_for_event, flow_for_input};
    use crate::test_fs;
    use crate::ui::tests::{
        app_with_an_edit, click_at, locate, move_to, press, render_pane, render_sized, row_text,
        typed, van_helsing_shades,
    };

    fn line(kind: LineKind, number: usize, text: &str) -> PatchLine {
        PatchLine {
            kind,
            number: NonZeroUsize::new(number),
            text: Line::from(text.to_owned()),
        }
    }

    /// Two changes, the first inside a function.
    fn edited() -> Content {
        Content::Diff {
            patch: Patch {
                lines: vec![
                    line(LineKind::File, 0, "M README.md"),
                    line(LineKind::Hunk, 41, "impl SessionStore"),
                    line(LineKind::Context, 41, "    pub fn load(&self) {"),
                    line(LineKind::Removed, 42, "        let s = self.get(id)?;"),
                    line(
                        LineKind::Added,
                        42,
                        "        let s = self.store.get(id).await?;",
                    ),
                    line(LineKind::Context, 43, "    }"),
                    line(LineKind::Hunk, 90, ""),
                    line(LineKind::Added, 90, "// end"),
                ],
            },
            paged: None,
            truncated: false,
            pager_failed: None,
        }
    }

    /// An app with the peek of README.md, which the agent edited, open over `content`.
    fn peeking(content: Content) -> App {
        let mut app = app_with_an_edit("Gl");
        let job = app.take_preview_request().expect("a request");
        let done = PreviewDone {
            path: job.path,
            kind: job.kind,
            outcome: Outcome::Loaded(Arc::new(content)),
        };
        flow_for_event(&mut app, AppEvent::Previewed(done), &test_fs::fixture_fs());
        app
    }

    /// The rows of the peek, from the one under its file's.
    fn peek_rows(app: &mut App, terminal: &Terminal<TestBackend>) -> Vec<(u16, String)> {
        let height = app.peek().expect("an open peek").height();
        let file = (0..terminal.backend().buffer().area.height)
            .find(|&y| row_text(terminal, y).starts_with("E README.md"))
            .expect("the file's row");

        (file + 1..)
            .take(height)
            .map(|y| (y, row_text(terminal, y)))
            .collect()
    }

    #[test]
    fn draws_an_edited_files_peek() {
        let mut app = peeking(edited());

        insta::assert_snapshot!(render_sized(&mut app, 34, 30).backend());
    }

    #[test]
    fn a_line_is_as_deep_in_its_peek_as_on_its_page() {
        let method = [
            "impl Store {",
            "    fn load() {",
            "        get()",
            "    }",
            "}",
        ];
        let whole = Content::Text {
            lines: method.map(Line::raw).into(),
            truncated: None,
        };
        for (content, starts) in [
            (edited(), ["pub fn", "let s", "}"]),
            (whole, ["impl", "fn load", "get()"]),
        ] {
            let mut app = peeking(content);
            let columns = |app: &mut App| {
                let terminal = render_sized(app, 34, 30);
                starts.map(|start| {
                    (0..30)
                        .find_map(|y| {
                            let row = row_text(&terminal, y);
                            row.find(start)
                                .filter(|&at| row[..at].trim_matches([' ', '-', '+']).is_empty())
                        })
                        .unwrap_or_else(|| panic!("no {start}:\n{}", terminal.backend()))
                })
            };

            let peek = columns(&mut app).map(|column| column - usize::from(CODE_X));
            press(&mut app, "l");
            let page = columns(&mut app).map(|column| column - 2);

            assert_eq!(peek, page);
        }
    }

    #[test]
    fn a_peek_lies_on_the_hover_ground_and_its_changes_on_theirs() {
        let mut app = peeking(edited());
        let shades = van_helsing_shades();
        app.set_shades(&shades);
        press(&mut app, "k");

        let terminal = render_sized(&mut app, 34, 30);

        let ground = |ground| {
            let style = shades.over(Ground::Hover, ground, Color::Reset);
            style.unwrap().bg.unwrap()
        };
        let grounds: Vec<Color> = peek_rows(&mut app, &terminal)
            .iter()
            .map(|&(y, _)| terminal.backend().buffer()[(33, y)].bg)
            .collect();
        let expected = [
            Ground::Hover,
            Ground::Hover,
            Ground::Removed,
            Ground::Added,
            Ground::Hover,
            Ground::Hover,
        ];
        assert_eq!(grounds, expected.map(ground));
    }

    #[test]
    fn the_last_row_says_more_as_it_gets_wider() {
        for (width, expected) in [
            (34, " line 42 - 1 of 2 changes"),
            (28, " line 42 - 1 of 2  "),
        ] {
            let mut app = peeking(edited());

            let terminal = render_sized(&mut app, width, 30);

            let rows = peek_rows(&mut app, &terminal);
            let (_, last) = rows.last().unwrap();
            assert!(last.starts_with(expected), "{last}");
        }
    }

    /// The last row of the peek, and where it is.
    fn last_row(app: &mut App, width: u16) -> (u16, String) {
        let terminal = render_sized(app, width, 30);
        peek_rows(app, &terminal).pop().unwrap()
    }

    #[test]
    fn the_last_row_ends_in_the_control_where_the_window_has_room() {
        let mut app = peeking(edited());
        let (_, without) = last_row(&mut app, 34);
        assert!(without.ends_with(" enter"), "{without}");

        locate(&mut app);

        for (width, expected) in [
            (34, " line 42 - 1 of 2        enter  <>"),
            (28, " line 42 - 1 of 2  enter  <>"),
        ] {
            assert_eq!(last_row(&mut app, width).1, expected);
        }
    }

    #[test]
    fn the_last_rows_control_goes_to_the_window_and_the_rest_to_the_page() {
        for (x, asks) in [
            (30, vec![Request::Locate]),
            (33, vec![Request::Locate]),
            (29, vec![]),
        ] {
            let mut app = peeking(edited());
            app.set_shades(&van_helsing_shades());
            render_sized(&mut app, 34, 30);
            locate(&mut app);
            let (y, _) = last_row(&mut app, 34);

            move_to(&mut app, (x, y));
            let terminal = render_pane(&mut app, 36, 30);
            let menu = app.shades().on(Ground::Menu, Color::Reset).unwrap().bg;
            let right_margin = &terminal.backend().buffer()[(35, y)];
            let is_lit = Some(right_margin.bg) == menu;
            assert_eq!(is_lit, !asks.is_empty(), "{x}");

            click_at(&mut app, (x, y), 0);
            assert_eq!(app.take_rex_requests(), asks, "{x}");
            assert_eq!(app.is_page_covering(), asks.is_empty(), "{x}");
        }
    }

    #[test]
    fn the_control_opens_the_window_on_the_change_the_peek_is_at() {
        let mut app = peeking(edited());
        render_sized(&mut app, 34, 30);
        locate(&mut app);
        press(&mut app, "]c");
        let (y, last) = last_row(&mut app, 34);
        assert!(last.starts_with(" line 90 - 2 of 2"), "{last}");

        click_at(&mut app, (32, y), 0);
        locate(&mut app);
        let widened = Event::Resize(113, 30);
        flow_for_input(&mut app, &widened, &test_fs::fixture_fs());
        render_sized(&mut app, 113, 30);

        assert!(app.is_look_across_window());
        assert_eq!(app.page_line(), NonZeroUsize::new(90));
    }

    #[test]
    fn the_last_row_is_bold_while_the_pointer_is_on_the_peek() {
        let mut app = peeking(edited());
        let terminal = render_sized(&mut app, 34, 30);
        let rows = peek_rows(&mut app, &terminal);

        move_to(&mut app, (5, rows[0].0));
        let terminal = render_sized(&mut app, 34, 30);

        let is_bold = |y| {
            let cell = &terminal.backend().buffer()[(1, y)];
            cell.modifier.contains(Modifier::BOLD)
        };
        let bold: Vec<bool> = rows.iter().map(|&(y, _)| is_bold(y)).collect();
        assert_eq!(bold, [false, false, false, false, false, true]);
    }

    #[test]
    fn a_file_without_lines_says_what_it_is() {
        let mut app = peeking(Content::Binary { len: 2_300_000 });

        let terminal = render_sized(&mut app, 34, 30);

        let rows = peek_rows(&mut app, &terminal);
        assert!(
            rows.iter()
                .any(|(_, row)| row.starts_with(" binary - 2.1 MB")),
            "{rows:?}"
        );
    }

    #[test]
    fn each_place_has_its_words() {
        let place = |line, nth, of| Place::Change {
            line: NonZeroUsize::new(line),
            nth,
            of,
        };
        for (place, expected) in [
            (place(41, 1, 2), "line 41 - 1 of 2 changes"),
            (place(41, 1, 1), "line 41 - 1 change"),
            (place(0, 1, 1), "1 change"),
            (Place::Above(81), "81 more lines"),
            (Place::Above(1), "1 more line"),
            (Place::Whole(3), "3 lines"),
        ] {
            assert_eq!(place_forms(place, GlyphSet::Text.glyphs())[0], expected);
        }
    }

    #[test]
    fn without_reported_colours_a_peek_has_no_ground() {
        let mut app = typed("7jl");
        app.set_shades(&Shades::default());

        let terminal = render_sized(&mut app, 34, 20);

        assert!(
            terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .all(|cell| cell.bg == Color::Reset)
        );
    }
}
