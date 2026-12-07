//! The preview: the file under the tree cursor, with line numbers, in a bordered region.

use agent_filetree::preview::{
    Content, MAX_BYTES, MAX_PICTURE_BYTES, MAX_PICTURE_PIXELS, Oversize,
};
use agent_filetree::theme::{self, Glyphs};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::{Block, Widget};

use crate::ui::tree_view::format_size;

/// The fewest columns the line numbers take, so short files keep a steady gutter.
const MIN_NUMBER_WIDTH: usize = 3;

/// Draws `content`'s lines from `offset` that fit the area, titled `name`.
#[derive(Debug)]
pub struct PreviewView<'a> {
    pub name: String,
    /// `None` for a folder or a file still loading.
    pub content: Option<&'a Content>,
    /// The first line on screen.
    pub offset: usize,
    /// The highlighted line; `Some` while the preview takes the Move keys.
    pub cursor: Option<usize>,
    pub glyphs: &'static Glyphs,
}

/// Where [`PreviewView`] draws its lines, and `ui::draw_preview` a picture, within `area`.
#[must_use]
pub fn body(area: Rect) -> Rect {
    Block::bordered().inner(area)
}

impl Widget for PreviewView<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let border = if self.cursor.is_some() {
            theme::ACTIVE_BORDER
        } else {
            theme::MUTED
        };
        let mut block = Block::bordered()
            .border_set(self.glyphs.border)
            .border_style(border)
            .title(format!(" {} ", self.name));
        let footer = match self.content {
            Some(Content::Text {
                truncated: Some(len),
                ..
            }) => Some(format!(
                " first {} MiB of {} ",
                MAX_BYTES / (1024 * 1024),
                format_size(*len)
            )),
            Some(Content::Picture(picture)) => {
                Some(format!(" {}×{} ", picture.width, picture.height))
            }
            _ => None,
        };
        if let Some(footer) = footer {
            block = block.title_bottom(Line::styled(footer, theme::MUTED).right_aligned());
        }
        let inner = body(area);
        block.render(area, buf);

        let notice = match self.content {
            // ui::draw_preview draws the picture into the body.
            None | Some(Content::Picture(_)) => return,
            Some(Content::Text { lines, .. }) => return self.render_lines(lines, inner, buf),
            Some(Content::Binary { len }) => format!("binary file ({})", format_size(*len)),
            Some(Content::Special) => "not a regular file".to_owned(),
            Some(Content::Unreadable(kind)) => format!("can't read: {kind}"),
            Some(Content::TooLarge(Oversize::Bytes(len))) => format!(
                "image over {} MiB ({}), not shown",
                MAX_PICTURE_BYTES / (1024 * 1024),
                format_size(*len)
            ),
            Some(Content::TooLarge(Oversize::Pixels { width, height })) => format!(
                "image over {} MP ({width}×{height}), not shown",
                MAX_PICTURE_PIXELS / 1_000_000
            ),
        };
        buf.set_line(
            inner.x,
            inner.y,
            &Line::styled(notice, theme::MUTED),
            inner.width,
        );
    }
}

impl PreviewView<'_> {
    /// Draws `lines[offset..]` that fit `area`, each behind its right-aligned line number.
    fn render_lines(&self, lines: &[Line<'static>], area: Rect, buf: &mut Buffer) {
        let number_width = lines.len().to_string().len().max(MIN_NUMBER_WIDTH);
        let gutter = u16::try_from(number_width + 1).unwrap_or(u16::MAX);
        let text_width = area.width.saturating_sub(gutter);

        let on_screen = lines
            .iter()
            .enumerate()
            .skip(self.offset)
            .take(usize::from(area.height));
        for (y, (index, line)) in (area.y..).zip(on_screen) {
            let number = format!("{:>number_width$} ", index + 1);
            buf.set_stringn(area.x, y, number, usize::from(area.width), theme::MUTED);
            buf.set_line(area.x + gutter, y, line, text_width);

            if self.cursor == Some(index) {
                buf.set_style(Rect::new(area.x, y, area.width, 1), theme::CURSOR_ROW);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::sync::LazyLock;

    use agent_filetree::preview::{Content, Highlighter, Oversize, Picture};
    use agent_filetree::theme::{self, GlyphSet};
    use image::DynamicImage;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::style::Modifier;
    use ratatui::text::Line;

    use super::PreviewView;

    static HIGHLIGHTER: LazyLock<Highlighter> = LazyLock::new(Highlighter::load);

    fn text(name: &str, source: &str) -> Content {
        Content::Text {
            lines: HIGHLIGHTER
                .highlight(name, source, &|| false)
                .expect("never stopped"),
            truncated: None,
        }
    }

    fn view<'a>(name: &str, content: Option<&'a Content>) -> PreviewView<'a> {
        PreviewView {
            name: name.to_owned(),
            content,
            offset: 0,
            cursor: None,
            glyphs: GlyphSet::Text.glyphs(),
        }
    }

    fn render(view: PreviewView, width: u16, height: u16) -> Terminal<TestBackend> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| frame.render_widget(view, frame.area()))
            .unwrap();
        terminal
    }

    fn snapshot_highlighted(name: &str, source: &str) -> Terminal<TestBackend> {
        let content = text(name, source);
        render(view(name, Some(&content)), 48, 12)
    }

    #[test]
    fn renders_rust() {
        let terminal = snapshot_highlighted(
            "main.rs",
            "// Greets the world.\nfn main() {\n    let name = \"world\";\n    if name.is_empty() { return; }\n    println!(\"hello {name}\");\n}\n",
        );

        insta::assert_debug_snapshot!(terminal.backend().buffer());
    }

    #[test]
    fn renders_typescript() {
        let terminal = snapshot_highlighted(
            "index.ts",
            "// Greets someone.\nexport function greet(name: string): string {\n  const greeting = \"hello\";\n  return `${greeting} ${name}`;\n}\n",
        );

        insta::assert_debug_snapshot!(terminal.backend().buffer());
    }

    #[test]
    fn renders_markdown() {
        let terminal = snapshot_highlighted(
            "README.md",
            "# Title\n\nSome **bold**, *italic* and `code`.\n\n```rust\nfn main() {}\n```\n",
        );

        insta::assert_debug_snapshot!(terminal.backend().buffer());
    }

    #[test]
    fn renders_json() {
        let terminal = snapshot_highlighted(
            "package.json",
            "{\n  \"name\": \"demo\",\n  \"version\": 2,\n  \"private\": true,\n  \"files\": [\"src\"]\n}\n",
        );

        insta::assert_debug_snapshot!(terminal.backend().buffer());
    }

    #[test]
    fn renders_toml() {
        let terminal = snapshot_highlighted(
            "Cargo.toml",
            "# The package.\n[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[dependencies]\nserde = { version = \"1\" }\n",
        );

        insta::assert_debug_snapshot!(terminal.backend().buffer());
    }

    #[test]
    fn shows_a_truncation_notice() {
        let content = Content::Text {
            lines: vec![Line::raw("a"), Line::raw("b")],
            truncated: Some(1_100_000),
        };

        let terminal = render(view("big.log", Some(&content)), 48, 6);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn shows_a_binary_size() {
        let content = Content::Binary { len: 2_300_000 };

        let terminal = render(view("app.bin", Some(&content)), 48, 6);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn notes_a_pictures_size() {
        let content = Content::Picture(Picture {
            image: DynamicImage::new_rgb8(1, 1),
            width: 4032,
            height: 3024,
        });

        let terminal = render(view("photo.jpg", Some(&content)), 48, 6);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn refuses_a_picture_over_50_mib() {
        let content = Content::TooLarge(Oversize::Bytes(64_000_000));

        let terminal = render(view("huge.png", Some(&content)), 48, 6);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn refuses_a_picture_over_50_mp() {
        let content = Content::TooLarge(Oversize::Pixels {
            width: 8000,
            height: 7000,
        });

        let terminal = render(view("huge.jpg", Some(&content)), 48, 6);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn names_an_unreadable_file() {
        let content = Content::Unreadable(io::ErrorKind::PermissionDenied);

        let terminal = render(view("secret", Some(&content)), 48, 6);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn notes_a_special_file() {
        let terminal = render(view("pipe", Some(&Content::Special)), 48, 6);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn escape_sequences_render_inert() {
        let terminal = snapshot_highlighted(
            "evil.rs",
            "let s = \"\x1b[2J\x1b]0;title\x07ok\tx\"; // \u{9b}31m\n",
        );

        let text = terminal.backend().to_string();
        assert!(text.contains("^[[2J"), "{text}");
        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn draws_only_the_rows_on_screen() {
        let content = Content::Text {
            lines: (1..=100).map(|n| Line::raw(format!("line {n}"))).collect(),
            truncated: None,
        };
        let mut view = view("long.txt", Some(&content));
        view.offset = 40;

        let terminal = render(view, 30, 12);

        let text = terminal.backend().to_string();
        let first = text.lines().nth(1).unwrap();
        let last = text.lines().nth(10).unwrap();
        assert!(first.contains(" 41 line 41"), "{text}");
        assert!(last.contains(" 50 line 50"), "{text}");
        assert!(!text.contains("line 51"), "{text}");
    }

    #[test]
    fn the_cursor_line_shows_only_when_active() {
        let content = Content::Text {
            lines: (1..=5).map(|n| Line::raw(format!("line {n}"))).collect(),
            truncated: None,
        };
        let active = render(
            PreviewView {
                cursor: Some(2),
                ..view("a.txt", Some(&content))
            },
            20,
            7,
        );
        let inactive = render(view("a.txt", Some(&content)), 20, 7);

        let active = active.backend().buffer();
        let inactive = inactive.backend().buffer();
        assert!(active[(10, 3)].modifier.contains(Modifier::REVERSED));
        assert!(!inactive[(10, 3)].modifier.contains(Modifier::REVERSED));
        assert_eq!(active[(0, 0)].fg, theme::ACTIVE_BORDER.fg.unwrap());
        assert_eq!(inactive[(0, 0)].fg, theme::MUTED.fg.unwrap());
    }
}
