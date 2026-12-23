//! The preview: the file or diff under the tree cursor, in a bordered region.

use agent_filetree::preview::{
    Content, MAX_BYTES, MAX_PICTURE_BYTES, MAX_PICTURE_PIXELS, Oversize, PreviewKind,
};
use agent_filetree::theme::{self, Glyphs, Ground, Ink, Shades};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::widgets::{Block, Widget};

use crate::ui::ground;
use crate::ui::tree_view::format_size;

/// The fewest columns the line numbers take, so short files keep a steady gutter.
const MIN_NUMBER_WIDTH: usize = 3;

/// Draws `content`'s lines from `offset` that fit the area, titled `name`.
#[derive(Debug)]
pub struct PreviewView<'a> {
    pub name: String,
    /// `None` for a folder, or a file or diff still loading.
    pub content: Option<&'a Content>,
    /// The pager still drawing a diff that is loading, named in the empty body.
    pub drawing: Option<&'a str>,
    /// The first line on screen.
    pub offset: usize,
    /// The highlighted line; `Some` while the preview takes the Move keys.
    pub cursor: Option<usize>,
    pub glyphs: &'static Glyphs,
    /// Marks the title ` diff ` in the diff view, even while it loads.
    pub kind: PreviewKind,
    /// The greys, and what the cursor line draws on; without colours that is reverse video.
    pub shades: Shades,
    pub cursor_ground: Ground,
}

/// Where [`PreviewView`] draws its lines, `ui::draw_preview` a picture and `InspectView` its
/// rows, within `area`.
#[must_use]
pub fn body(area: Rect) -> Rect {
    Block::bordered().inner(area)
}

impl Widget for PreviewView<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let quiet = Style::new().fg(self.shades.ink(Ink::Quiet));
        let (border, name) = if self.cursor.is_some() {
            (theme::ACTIVE_BORDER, theme::ACTIVE_BORDER)
        } else {
            let ink = |ink| Style::new().fg(self.shades.ink(ink));
            (ink(Ink::Faint), ink(Ink::Rest))
        };
        let mut block = Block::bordered()
            .border_set(self.glyphs.border)
            .border_style(border)
            .title(Line::styled(format!(" {} ", self.name), name));
        if self.kind == PreviewKind::Diff {
            block =
                block.title(Line::styled(" diff ", Style::new().fg(theme::ACCENT)).right_aligned());
        }
        let footer = match self.content {
            Some(content @ Content::Diff { .. }) => joined_notes(&diff_notes(content), self.glyphs),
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
            block = block.title_bottom(Line::styled(footer, quiet).right_aligned());
        }
        let inner = body(area);
        block.render(area, buf);

        if let Some(notice) = notice(self.content, self.drawing, self.glyphs) {
            buf.set_line(inner.x, inner.y, &notice.style(quiet), inner.width);
            return;
        }
        match self.content {
            Some(Content::Text { lines, .. }) => {
                let number_width = lines.len().to_string().len().max(MIN_NUMBER_WIDTH);
                self.render_lines(lines, Some(number_width), inner, buf);
            }
            Some(Content::Diff { lines, .. }) => self.render_lines(lines, None, inner, buf),
            // ui::draw_preview draws a picture into the body.
            _ => {}
        }
    }
}

/// The muted line shown for `content` that has no lines to draw, or, while there is none, for
/// the slow pager still `drawing` it; `None` when there are lines or a picture to draw, or
/// nothing to say yet.
pub(super) fn notice(
    content: Option<&Content>,
    drawing: Option<&str>,
    glyphs: &Glyphs,
) -> Option<Line<'static>> {
    let text = match content {
        None => format!("{}{}", drawing?, glyphs.ellipsis),
        Some(Content::Diff { lines, .. }) if lines.is_empty() => "no changes".to_owned(),
        Some(Content::Text { .. } | Content::Diff { .. } | Content::Picture(_)) => return None,
        Some(Content::NotARepo) => "not in a git repository".to_owned(),
        Some(Content::NoCommits) => "no commits yet".to_owned(),
        Some(Content::DiffFailed) => "can't read the diff".to_owned(),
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

    Some(Line::styled(text, theme::MUTED))
}

/// What the frame's bottom border says of a diff: the pager that failed, then that only its
/// start shows. Empty for other content.
pub(super) fn diff_notes(content: &Content) -> Vec<String> {
    let Content::Diff {
        truncated,
        pager_failed,
        ..
    } = content
    else {
        return Vec::new();
    };
    let cut = truncated.then(|| format!("first {} MiB of the diff", MAX_BYTES / (1024 * 1024)));

    pager_failed.iter().cloned().chain(cut).collect()
}

/// `notes` as one border title, ` a · b `; `None` when there are none.
pub(super) fn joined_notes(notes: &[String], glyphs: &Glyphs) -> Option<String> {
    let separator = format!(" {} ", glyphs.separator);

    (!notes.is_empty()).then(|| format!(" {} ", notes.join(&separator)))
}

impl PreviewView<'_> {
    /// Draws `lines[offset..]` that fit `area`, each behind its line number right-aligned in
    /// `numbers` columns when it is `Some`.
    fn render_lines(
        &self,
        lines: &[Line<'static>],
        numbers: Option<usize>,
        area: Rect,
        buf: &mut Buffer,
    ) {
        let quiet = Style::new().fg(self.shades.ink(Ink::Quiet));
        let gutter = numbers.map_or(0, |width| u16::try_from(width + 1).unwrap_or(u16::MAX));
        let text_width = area.width.saturating_sub(gutter);

        let on_screen = lines
            .iter()
            .enumerate()
            .skip(self.offset)
            .take(usize::from(area.height));
        for (y, (index, line)) in (area.y..).zip(on_screen) {
            if let Some(width) = numbers {
                let number = format!("{:>width$} ", index + 1);
                buf.set_stringn(area.x, y, number, usize::from(area.width), quiet);
            }
            buf.set_line(area.x + gutter, y, line, text_width);

            if self.cursor == Some(index) {
                ground::lay(
                    buf,
                    Rect::new(area.x, y, area.width, 1),
                    &self.shades,
                    self.cursor_ground,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::path::PathBuf;
    use std::sync::LazyLock;

    use agent_filetree::git_diff::{Body, Change, DiffLine, FileDiff, RepoDiff};
    use agent_filetree::preview::{Content, Highlighter, Oversize, Picture, PreviewKind};
    use agent_filetree::theme::{self, GlyphSet, Ground, Ink, Shades};
    use image::DynamicImage;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::style::{Color, Modifier, Style};
    use ratatui::text::Line;

    use super::PreviewView;
    use crate::ui::tests::van_helsing_shades;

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
            drawing: None,
            offset: 0,
            cursor: None,
            glyphs: GlyphSet::Text.glyphs(),
            kind: PreviewKind::File,
            shades: Shades::default(),
            cursor_ground: Ground::Band,
        }
    }

    fn render_diff(name: &str, diff: RepoDiff, height: u16) -> Terminal<TestBackend> {
        let content = Content::from(diff);
        let view = PreviewView {
            kind: PreviewKind::Diff,
            ..view(name, Some(&content))
        };
        render(view, 48, height)
    }

    fn file(path: &str, change: Change, body: Body) -> FileDiff {
        FileDiff {
            path: PathBuf::from(path),
            change,
            body,
        }
    }

    #[test]
    fn renders_a_file_diff() {
        let diff = RepoDiff::Files {
            files: vec![file(
                "src/main.rs",
                Change::Modified,
                Body::Lines(vec![
                    DiffLine::Hunk("@@ -1,3 +1,3 @@".into()),
                    DiffLine::Context("fn main() {".into()),
                    DiffLine::Deleted("    println!(\"hi\");".into()),
                    DiffLine::Added("    println!(\"hello\");".into()),
                    DiffLine::Context("}".into()),
                ]),
            )],
            truncated: false,
        };

        let terminal = render_diff("main.rs", diff, 9);

        insta::assert_debug_snapshot!(terminal.backend().buffer());
    }

    #[test]
    fn renders_a_folder_diff() {
        let hunk = |added: &str| {
            Body::Lines(vec![
                DiffLine::Hunk("@@ -0,0 +1 @@".into()),
                DiffLine::Added(added.into()),
            ])
        };
        let diff = RepoDiff::Files {
            files: vec![
                file("docs/logo.png", Change::Modified, Body::Binary),
                file(
                    "docs/new-name.md",
                    Change::Renamed {
                        from: PathBuf::from("docs/old-name.md"),
                    },
                    Body::Lines(vec![]),
                ),
                file("docs/notes.md", Change::Untracked, hunk("draft")),
                file(
                    "docs/old.md",
                    Change::Deleted,
                    Body::Lines(vec![
                        DiffLine::Hunk("@@ -1 +0,0 @@".into()),
                        DiffLine::Deleted("gone".into()),
                    ]),
                ),
                file(
                    "docs/readme.md",
                    Change::Modified,
                    Body::Lines(vec![
                        DiffLine::Hunk("@@ -1 +1 @@".into()),
                        DiffLine::Deleted("old".into()),
                        DiffLine::Added("new".into()),
                        DiffLine::Note("\\ No newline at end of file".into()),
                    ]),
                ),
            ],
            truncated: false,
        };

        let terminal = render_diff("docs", diff, 22);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn shows_no_changes() {
        let diff = RepoDiff::Files {
            files: vec![],
            truncated: false,
        };

        let terminal = render_diff("README.md", diff, 6);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn notes_a_truncated_diff() {
        let diff = RepoDiff::Files {
            files: vec![file(
                "big.log",
                Change::Modified,
                Body::Lines(vec![
                    DiffLine::Hunk("@@ -1 +1 @@".into()),
                    DiffLine::Added("a".into()),
                ]),
            )],
            truncated: true,
        };

        let terminal = render_diff("big.log", diff, 6);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn notes_a_pager_that_failed_beside_a_cut() {
        let Content::Diff { lines, .. } = Content::from(RepoDiff::Files {
            files: vec![file(
                "big.log",
                Change::Modified,
                Body::Lines(vec![
                    DiffLine::Hunk("@@ -1 +1 @@".into()),
                    DiffLine::Added("a".into()),
                ]),
            )],
            truncated: true,
        }) else {
            unreachable!("files make a diff");
        };
        let content = Content::Diff {
            lines,
            truncated: true,
            pager_failed: Some("delta timed out".to_owned()),
        };
        let view = PreviewView {
            kind: PreviewKind::Diff,
            ..view("big.log", Some(&content))
        };

        let terminal = render(view, 48, 6);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn notes_a_failed_diff() {
        let content = Content::DiffFailed;
        let view = PreviewView {
            kind: PreviewKind::Diff,
            ..view(".git", Some(&content))
        };

        let terminal = render(view, 48, 6);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn names_the_pager_still_drawing_a_diff() {
        let view = PreviewView {
            kind: PreviewKind::Diff,
            drawing: Some("delta"),
            ..view("main.rs", None)
        };

        let terminal = render(view, 48, 6);

        insta::assert_snapshot!(terminal.backend());
        assert_eq!(
            terminal.backend().buffer()[(1, 1)].fg,
            theme::MUTED.fg.unwrap()
        );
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

    #[test]
    fn its_greys_are_worked_out_from_the_terminals_colours() {
        let shades = van_helsing_shades();
        let content = text("main.rs", "fn main() {}\n");
        let draw = |content| PreviewView {
            shades,
            ..view("main.rs", content)
        };

        let file = render(draw(Some(&content)), 20, 4);
        let notice = render(draw(Some(&Content::Special)), 20, 4);

        let (file, notice) = (file.backend().buffer(), notice.backend().buffer());
        assert_eq!(file[(0, 0)].fg, shades.ink(Ink::Faint), "border");
        assert_eq!(file[(2, 0)].fg, shades.ink(Ink::Rest), "name");
        assert_eq!(file[(3, 1)].fg, shades.ink(Ink::Quiet), "line number");
        assert_eq!(notice[(1, 1)].fg, shades.ink(Ink::Quiet), "notice");
    }

    #[test]
    fn the_preview_cursor_is_bold_on_the_band() {
        let content = text("main.rs", "// Greets.\nfn main() {}\n");
        let shades = van_helsing_shades();

        let terminal = render(
            PreviewView {
                cursor: Some(1),
                shades,
                cursor_ground: Ground::Band,
                ..view("main.rs", Some(&content))
            },
            24,
            4,
        );

        insta::assert_debug_snapshot!(terminal.backend().buffer());
    }

    #[test]
    fn a_pagers_background_gives_way_to_the_band() {
        let added = Style::new()
            .fg(Color::Rgb(0x30, 0x50, 0x30))
            .bg(Color::Rgb(0xd0, 0xff, 0xd0));
        let content = Content::Diff {
            lines: vec![Line::styled("added", added)],
            truncated: false,
            pager_failed: None,
        };
        let shades = van_helsing_shades();

        let terminal = render(
            PreviewView {
                cursor: Some(0),
                kind: PreviewKind::Diff,
                shades,
                cursor_ground: Ground::Band,
                ..view("a.txt", Some(&content))
            },
            20,
            3,
        );

        let buffer = terminal.backend().buffer();
        for x in 1..19 {
            assert_eq!(buffer[(x, 1)].bg, Color::Rgb(35, 36, 38), "x={x}");
        }
        // 38% of the way to the foreground, the first 2% step at 4.5:1 on the band.
        assert_eq!(buffer[(1, 1)].fg, Color::Rgb(124, 144, 122));
    }
}
