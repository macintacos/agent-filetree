//! A page: one file, its diff, or a feed line's call, over everything but the open feed and the
//! footer, or in a frame beside the tree where there is room for both.

use std::path::Path;
use std::time::SystemTime;

use agent_filetree::preview::{
    Content, LineKind, MAX_BYTES, MAX_PICTURE_BYTES, MAX_PICTURE_PIXELS, Oversize, PreviewKind,
};
use agent_filetree::theme::{self, Glyphs, Ground, Ink};
use agent_filetree_core::FeedLine;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Block;
use ratatui_image::{FilterType, Resize, StatefulImage};

use super::trail::{reason, trail};
use super::tree_view::{counts_text, format_size};
use super::{code, cut_end, ground, inspect, line_context, printable, root_name, saturate};
use crate::app::{App, Body, ChangedFile, DiffBody, NEXT_CHANGED, PageRow, Part, Target};

/// The column a page's header and fields start at, past the back chevron.
const TEXT_X: u16 = 2;
/// The blank cells kept before whatever sits at a row's right end.
const GAP: usize = 2;
/// The fewest rows of a pane whose page says more of its file than its name.
const LEAST_WITH_HEADER: u16 = 16;

/// How a picture fits the page: shrunk to fit, never enlarged, smoothed.
const PICTURE_RESIZE: Resize = Resize::Fit(Some(FilterType::Triangle));

/// Where a page draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Spot {
    /// Over the pane, under its own header.
    Cover,
    /// In a frame that names the file.
    Frame,
}

/// Draws the page that shows in `area`, the open feed line's or else the file's, laying it out for
/// its body with `App::lay_out_inspect` or `App::lay_out_page`, and places a target on the row that
/// goes back and on each row of the body.
pub(super) fn draw(frame: &mut Frame, app: &mut App, area: Rect, spot: Spot, now: SystemTime) {
    let body = match spot {
        Spot::Cover => draw_header(frame, app, area, now),
        Spot::Frame => Block::bordered().inner(area),
    };

    let fields = fields(app, body.width, now);
    if app.inspected().is_some() {
        app.lay_out_inspect(body.width, usize::from(body.height), fields.len());
    } else {
        app.lay_out_page(body.width, usize::from(body.height));
    }
    // Its bottom says which line the cursor is on, which only the layout knows.
    if spot == Spot::Frame {
        draw_frame(frame, app, area, now);
    }
    draw_rows(frame, app, body, &fields);
    draw_picture(frame, app, body);
}

/// Draws a covering page's header at the top of `area` and returns the rest. A pane of few rows has
/// the name alone.
fn draw_header(frame: &mut Frame, app: &mut App, area: Rect, now: SystemTime) -> Rect {
    let width = usize::from(area.width.saturating_sub(TEXT_X));
    let mut rows = Vec::new();
    if area.height >= LEAST_WITH_HEADER {
        if app.inspected().is_none() {
            rows = file_rows(app, width, now);
        }
        rows.push(Line::default());
    }

    let [name, about, body] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(saturate(rows.len())),
        Constraint::Fill(1),
    ])
    .areas(area);
    draw_name(frame, app, name, now);
    for (line, row) in rows.into_iter().zip(about.rows()) {
        frame.render_widget(line, past_chevron(row));
    }

    app.place_target(name, Target::PageHeader);
    if app.is_hovered(Target::PageHeader) {
        let ground = app.control_ground(Target::PageHeader);
        ground::lay(frame.buffer_mut(), name, &app.shades(), ground);
    }

    body
}

fn past_chevron(row: Rect) -> Rect {
    let x = TEXT_X.min(row.width);
    Rect {
        x: row.x + x,
        width: row.width - x,
        ..row
    }
}

/// Draws the back chevron, what the page is of, and for a file its line counts and its place among
/// the files the agent changed.
fn draw_name(frame: &mut Frame, app: &App, row: Rect, now: SystemTime) {
    let glyphs = app.glyphs();
    let quiet = Style::new().fg(app.shades().ink(Ink::Quiet));
    let text = past_chevron(row);
    let width = usize::from(text.width);
    frame.render_widget(Span::styled(glyphs.back, quiet), row);

    if let Some(line) = app.inspected() {
        let title = inspect::title(line, &line_context(app, now), width);
        frame.render_widget(title.patch_style(Modifier::BOLD), text);
        return;
    }

    let name = shown_name(app);
    let place = app.preview_path().and_then(|path| app.changed_place(path));
    let counts = app.preview_path().and_then(|path| counts(app, path));
    let forms = [
        end_words(counts.as_deref(), place.as_ref()),
        end_words(counts.as_deref(), None),
        String::new(),
    ];
    let end = forms
        .into_iter()
        .find(|end| cells(&name) + GAP + cells(end) <= width)
        .unwrap_or_default();
    frame.render_widget(
        Span::styled(cut_end(&name, width, glyphs.ellipsis), Modifier::BOLD),
        text,
    );
    draw_end(frame, end, quiet, text);
}

/// Draws `words` at the right end of `row`. A line's own style would colour the rest of the row too.
fn draw_end(frame: &mut Frame, words: String, style: Style, row: Rect) {
    let words = Line::from(Span::styled(words, style));
    frame.render_widget(words.right_aligned(), row);
}

fn cells(text: &str) -> usize {
    Span::raw(text).width()
}

/// `+4 −9  3/5`, less what is not known.
fn end_words(counts: Option<&str>, place: Option<&ChangedFile>) -> String {
    let place = place.map(|place| format!("{}/{}", place.nth, place.of));
    let words: Vec<&str> = counts.into_iter().chain(place.as_deref()).collect();

    words.join("  ")
}

/// The lines git counts as added to and removed from `path`.
fn counts(app: &App, path: &Path) -> Option<String> {
    let relative = app.tree().relative(path)?;
    let counts = *app.repo()?.line_counts.get(&relative)?;

    Some(counts_text(counts, app.glyphs())).filter(|counts| !counts.is_empty())
}

/// The folder of the page's file, the calls on it, and why the last of them failed.
fn file_rows(app: &App, width: usize, now: SystemTime) -> Vec<Line<'static>> {
    let Some(path) = app.preview_path() else {
        return Vec::new();
    };
    let glyphs = app.glyphs();
    let quiet = Style::new().fg(app.shades().ink(Ink::Quiet));
    let folder = match path.parent().and_then(|folder| app.tree().relative(folder)) {
        Some(folder) if !folder.as_os_str().is_empty() => printable(folder.as_os_str()),
        _ => root_name(app.root()),
    };
    let calls: Vec<&FeedLine> = app.calls_on(path).collect();
    let trail = (!calls.is_empty()).then(|| trail(&calls, width, glyphs, quiet, now));
    let reason = calls
        .last()
        .and_then(|call| reason(call, width, glyphs))
        .map(Line::from);

    [Line::styled(
        super::jump::fit(&folder, width, glyphs.ellipsis),
        quiet,
    )]
    .into_iter()
    .chain(trail)
    .chain(reason)
    .collect()
}

/// The fields of the open feed line's call; none on a file's page.
fn fields(app: &App, width: u16, now: SystemTime) -> Vec<Line<'static>> {
    let Some(line) = app.inspected() else {
        return Vec::new();
    };
    let width = usize::from(width.saturating_sub(TEXT_X));

    inspect::details(line, &line_context(app, now), app.time_zone(), width)
}

fn shown_name(app: &App) -> String {
    app.preview_path()
        .and_then(Path::file_name)
        .map_or_default(printable)
}

/// Draws the frame of a page beside the tree, lit while the page has the keys.
fn draw_frame(frame: &mut Frame, app: &App, area: Rect, now: SystemTime) {
    let glyphs = app.glyphs();
    let ink = |ink| Style::new().fg(app.shades().ink(ink));
    let (border, name) = if app.is_page_open() && !app.are_keys_on_feed_lines() {
        (theme::ACTIVE_BORDER, theme::ACTIVE_BORDER)
    } else {
        (ink(Ink::Faint), ink(Ink::Rest))
    };

    let (title, mark) = if let Some(line) = app.inspected() {
        let room = usize::from(area.width).saturating_sub(4);
        let title = inspect::title(line, &line_context(app, now), room);
        (title, None)
    } else {
        let mark = (app.preview_kind() == PreviewKind::Diff)
            .then(|| Line::styled(" diff ", Style::new().fg(theme::ACCENT)));
        (Line::styled(shown_name(app), name), mark)
    };
    let mut padded = Line::from(" ").style(title.style);
    padded.extend(title.spans);
    padded.push_span(" ");

    let mut block = Block::bordered()
        .border_set(glyphs.border)
        .border_style(border)
        .title(padded);
    if let Some(mark) = mark {
        block = block.title(mark.right_aligned());
    }
    let status: Vec<String> = shortfalls(app).into_iter().chain(line(app)).collect();
    if !status.is_empty() {
        let status = status.join(&format!(" {} ", glyphs.separator));
        let status = Line::styled(format!(" {status} "), ink(Ink::Quiet));
        block = block.title_bottom(status.right_aligned());
    }
    frame.render_widget(block, area);
}

/// `line 8`, where the cursor of a page with the keys is. A frame says it on its bottom border, and
/// the footer for a page over the pane.
pub(super) fn line(app: &App) -> Option<String> {
    let line = app.page_line().filter(|_| app.is_page_open())?;
    Some(format!("line {line}"))
}

/// What the page's content is short of, said beside its line.
pub(super) fn shortfalls(app: &App) -> Vec<String> {
    let content = match app.inspect_diff() {
        Some(DiffBody::Loaded(content)) => Some(content),
        Some(_) => None,
        None => app.preview_content(),
    };

    content.map_or_default(notes)
}

/// Draws the rows of the page in `body` from its first shown, with the cursor's row on its ground,
/// and places a target on each.
fn draw_rows(frame: &mut Frame, app: &mut App, body: Rect, fields: &[Line<'static>]) {
    let drawn: Vec<(usize, PageRow)> = app
        .page_rows()
        .iter()
        .cloned()
        .enumerate()
        .skip(app.page_offset())
        .take(usize::from(body.height))
        .collect();
    let shows_cursor = app.is_page_open() && app.is_page_cursor_shown();
    let is_file = app.inspected().is_none();

    for ((index, row), area) in drawn.into_iter().zip(body.rows()) {
        let target = match row {
            PageRow::Next if is_file => Target::Key(&NEXT_CHANGED),
            _ => Target::PageRow(index),
        };
        draw_row(frame, app, &row, area, fields);
        if shows_cursor && index == app.page_cursor() {
            let ground = app.page_cursor_ground();
            ground::lay(frame.buffer_mut(), area, &app.shades(), ground);
        }
        app.place_target(area, target);
    }
}

fn draw_row(frame: &mut Frame, app: &App, row: &PageRow, area: Rect, fields: &[Line<'static>]) {
    let quiet = Style::new().fg(app.shades().ink(Ink::Quiet));
    match row {
        PageRow::Blank => {}
        PageRow::Field(index) => {
            if let Some(field) = fields.get(*index) {
                frame.render_widget(field, past_chevron(area));
            }
        }
        PageRow::DiffNow => {
            let heading = inspect::diff_heading(area.width);
            frame.render_widget(Span::styled(heading, quiet), area);
        }
        PageRow::Notice => {
            if let Some(notice) = page_notice(app, area.width) {
                let area = if app.inspected().is_some() {
                    area
                } else {
                    past_chevron(area)
                };
                frame.render_widget(Span::styled(notice, quiet), area);
            }
        }
        PageRow::Line(part) => draw_line(frame, app, part, area),
        PageRow::Next => draw_next(frame, app, area),
    }
}

/// Draws one row of the content, behind its line number in a page with room for one.
fn draw_line(frame: &mut Frame, app: &App, part: &Part, area: Rect) {
    let body = shown_body(app, area.width);
    let shades = app.shades();
    let quiet = Style::new().fg(shades.ink(Ink::Quiet));
    let buf = frame.buffer_mut();
    let (kind, line) = match body {
        Body::Text(lines) => (LineKind::Context, lines.get(part.line)),
        Body::Paged(lines) => (LineKind::Note, lines.get(part.line)),
        Body::Patch(lines) => match lines.get(part.line) {
            Some(line) => (line.kind, Some(&line.text)),
            None => return,
        },
        Body::Empty | Body::Notice => return,
    };
    let Some(line) = line else { return };

    let shown = code::slice(line, &part.text);
    if kind == LineKind::Hunk {
        let number = part
            .number
            .map(|number| Span::styled(format!("{number} "), quiet));
        let scope = shown.spans.into_iter();
        let mut line: Line = number.into_iter().chain(scope).collect();
        line = line.patch_style(quiet);
        buf.set_line(area.x, area.y, &line, area.width);
        return;
    }
    if matches!(kind, LineKind::File | LineKind::Note) {
        buf.set_line(area.x, area.y, &shown, area.width);
        return;
    }

    let numbers = body.number_width(area.width);
    let is_first = part.text.start == 0;
    if numbers > 0
        && is_first
        && let Some(number) = part.number
    {
        let number = format!("{number:>numbers$}");
        buf.set_stringn(area.x, area.y, number, usize::from(area.width), quiet);
    }
    if is_first {
        let x = if numbers > 0 {
            saturate(numbers + 1)
        } else {
            0
        }
        .min(area.width);
        let sign = Rect {
            x: area.x + x,
            width: area.width - x,
            ..area
        };
        code::draw_sign(buf, sign, kind);
    }
    let x = body
        .code_x(area.width)
        .saturating_add(part.hang)
        .min(area.width);
    buf.set_line(area.x + x, area.y, &shown, area.width - x);
    code::lay_kind(buf, area, &shades, kind, Ground::Plain);
}

/// What the page that shows draws in a body `width` columns wide.
fn shown_body(app: &App, width: u16) -> Body<'_> {
    match app.inspect_diff() {
        Some(DiffBody::Loaded(content)) => Body::of(Some(content), width),
        Some(_) => Body::Empty,
        None => Body::of(app.preview_content(), width),
    }
}

/// Draws the key and the name of the next file the agent changed, with its counts and place.
fn draw_next(frame: &mut Frame, app: &App, area: Rect) {
    let Some(next) = app.next_changed_file() else {
        return;
    };
    let quiet = Style::new().fg(app.shades().ink(Ink::Quiet));
    let key = app.keymap().keys(&NEXT_CHANGED).first();
    let key = key.map_or_default(|key| format!("{key} "));
    let name = next.path.file_name().map_or_default(printable);
    let end = end_words(counts(app, &next.path).as_deref(), Some(&next));

    let width = usize::from(area.width);
    let room = width.saturating_sub(cells(&key) + GAP + cells(&end));
    let name = cut_end(&name, room, app.glyphs().ellipsis);
    let start = Line::from(vec![Span::styled(key, quiet), Span::raw(name)]);
    frame.render_widget(start, area);
    draw_end(frame, end, quiet, area);
}

/// Draws a loaded picture into `body`.
fn draw_picture(frame: &mut Frame, app: &mut App, body: Rect) {
    // Kitty sends a picture once, into its first cell; an overlay drawn over that cell would
    // swallow it, so the picture waits until no overlay is open. The header's hint covers only the
    // frame's top border.
    if app.is_palette_shown() || app.inspected().is_some() {
        return;
    }

    if let Some(image) = app.preview_image() {
        // ponytail: resize and encode run here, on the loop, over at most 1024×1024 pixels;
        // move them to ratatui-image's ThreadProtocol if a draw ever hitches.
        frame.render_stateful_widget(StatefulImage::default().resize(PICTURE_RESIZE), body, image);
    }
}

/// Why the page that shows has no lines.
fn page_notice(app: &App, width: u16) -> Option<String> {
    let glyphs = app.glyphs();
    match app.inspect_diff() {
        None => notice(app.preview_content(), app.preview_drawing(), glyphs),
        Some(DiffBody::Absent) => None,
        Some(DiffBody::OutsideTree) => Some("outside the tree".to_owned()),
        Some(DiffBody::Loading { drawing }) => notice(None, drawing, glyphs),
        Some(DiffBody::Loaded(Content::Diff { patch, .. })) if patch.lines.is_empty() => {
            Some(inspect::unchanged(width).to_owned())
        }
        Some(DiffBody::Loaded(content)) => notice(Some(content), None, glyphs),
    }
}

/// What stands in for the lines of `content` that has none, or, while there is none, for the slow
/// pager still `drawing` it; `None` when there are lines or a picture, or nothing to say yet.
pub(super) fn notice(
    content: Option<&Content>,
    drawing: Option<&str>,
    glyphs: &Glyphs,
) -> Option<String> {
    let text = match content {
        None => format!("{}{}", drawing?, glyphs.ellipsis),
        Some(Content::Diff { patch, .. }) if patch.lines.is_empty() => "no changes".to_owned(),
        Some(Content::Text { lines, .. }) if lines.is_empty() => "empty file".to_owned(),
        Some(Content::Diff { .. } | Content::Text { .. }) => return None,
        Some(Content::Picture(picture)) => {
            format!("picture ({}×{})", picture.width, picture.height)
        }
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

    Some(text)
}

/// What a page says besides the lines of `content`: the pager that failed, that only its start
/// shows, or a picture's size.
fn notes(content: &Content) -> Vec<String> {
    let start = MAX_BYTES / (1024 * 1024);
    match content {
        Content::Diff {
            truncated,
            pager_failed,
            ..
        } => {
            let cut = truncated.then(|| format!("first {start} MiB of the diff"));
            pager_failed.iter().cloned().chain(cut).collect()
        }
        Content::Text {
            truncated: Some(len),
            ..
        } => vec![format!("first {start} MiB of {}", format_size(*len))],
        Content::Picture(picture) => vec![format!("{}×{}", picture.width, picture.height)],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::num::NonZeroUsize;
    use std::path::PathBuf;
    use std::sync::Arc;

    use agent_filetree::follow::Followed;
    use agent_filetree::git_status::{Branch, GitRead, Head, LineCounts, Repo};
    use agent_filetree::preview::{Highlighter, Outcome, Patch, PatchLine, Picture, PreviewDone};
    use agent_filetree::tree::GitStatus;
    use agent_filetree_core::{Activity, Kind, Phase, WriteKind};
    use image::DynamicImage;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::style::Color;

    use super::*;
    use crate::app::mouse::tests::{click_at, move_to};
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs::{self, ROOT};
    use crate::ui::tests::{
        app_with_an_edit, band_rows, press, render_sized, row_text, typed, van_helsing_shades,
    };

    fn line(kind: LineKind, number: usize, text: &str) -> PatchLine {
        PatchLine {
            kind,
            number: NonZeroUsize::new(number),
            text: Line::from(text.to_owned()),
        }
    }

    /// Two changes to a file, the second with a line too long for a narrow page.
    fn edited() -> Content {
        diff(vec![
            line(LineKind::File, 0, "M src/session.rs"),
            line(LineKind::Hunk, 41, "impl SessionStore"),
            line(LineKind::Context, 41, "    pub fn load(&self) {"),
            line(LineKind::Removed, 42, "        let s = self.get(id)?;"),
            line(
                LineKind::Added,
                42,
                "        let session = self.store.get(id).await?.ok_or(Expired)?;",
            ),
            line(LineKind::Context, 43, "    }"),
            line(LineKind::Hunk, 90, ""),
            line(LineKind::Added, 90, "// end"),
        ])
    }

    fn diff(lines: Vec<PatchLine>) -> Content {
        Content::Diff {
            patch: Patch { lines },
            paged: None,
            truncated: false,
            pager_failed: None,
        }
    }

    /// Lands `content` for the peek or the page that waits on it.
    fn land(app: &mut App, content: Content) {
        let job = app.take_preview_request().expect("a request");
        let done = PreviewDone {
            path: job.path,
            kind: job.kind,
            outcome: Outcome::Loaded(Arc::new(content)),
        };
        flow_for_event(app, AppEvent::Previewed(done), &test_fs::fixture_fs());
    }

    /// An app on the page of README.md, which the agent edited, over `content`.
    fn on_readme(content: Content) -> App {
        let mut app = app_with_an_edit("G<CR>");
        land(&mut app, content);
        app
    }

    /// Gives `app` a git read that saw README.md and docs/config.md change.
    fn read_git(app: &mut App) {
        let counts = |added, deleted| LineCounts { added, deleted };
        let read = AppEvent::GitRead(GitRead {
            root: PathBuf::from(ROOT),
            repo: Some(Repo {
                branch: Branch {
                    head: Head::Branch("main".into()),
                    upstream: None,
                    ahead_behind: None,
                    dirty: 2,
                },
                statuses: ["README.md", "docs/config.md"]
                    .map(|path| (PathBuf::from(path), GitStatus::Modified))
                    .into(),
                line_counts: [
                    (PathBuf::from("README.md"), counts(2, 1)),
                    (PathBuf::from("docs/config.md"), counts(0, 9)),
                ]
                .into(),
            }),
        });
        flow_for_event(app, read, &test_fs::fixture_fs());
    }

    #[test]
    fn draws_an_edited_files_page() {
        let mut app = on_readme(edited());
        read_git(&mut app);

        insta::assert_snapshot!(render_sized(&mut app, 34, 30).backend());
    }

    #[test]
    fn a_short_pane_keeps_only_the_name_above_the_code() {
        let mut app = on_readme(edited());

        let terminal = render_sized(&mut app, 34, 16);

        assert!(row_text(&terminal, 0).contains("README.md"));
        assert!(row_text(&terminal, 1).starts_with("41 impl SessionStore"));
    }

    #[test]
    fn a_page_with_room_for_numbers_puts_them_before_the_signs() {
        let mut app = on_readme(edited());

        insta::assert_snapshot!(render_sized(&mut app, 72, 20).backend());
    }

    #[test]
    fn changed_lines_lie_on_their_own_grounds_or_take_their_signs_colour() {
        let content = || {
            diff(vec![
                line(LineKind::Context, 1, "same"),
                line(LineKind::Removed, 2, "old"),
                line(LineKind::Added, 2, "new"),
            ])
        };
        let shades = van_helsing_shades();
        let ground = |ground| shades.on(ground, Color::Reset).unwrap().bg.unwrap();
        let mut known = on_readme(content());
        known.set_shades(&shades);
        press(&mut known, "gg");
        let mut unknown = on_readme(content());
        press(&mut unknown, "gg");

        let (known, unknown) = (
            render_sized(&mut known, 34, 20),
            render_sized(&mut unknown, 34, 20),
        );

        let [known, unknown] = [&known, &unknown].map(|terminal| terminal.backend().buffer());
        // The header takes the first four rows, and the cursor is on the fifth.
        assert_eq!(known[(30, 5)].bg, ground(Ground::Removed));
        assert_eq!(known[(30, 6)].bg, ground(Ground::Added));
        assert_eq!(unknown[(2, 5)].fg, Color::Red);
        assert_eq!(unknown[(2, 6)].fg, Color::Green);
    }

    #[test]
    fn a_file_without_lines_says_why() {
        let oversize = Content::TooLarge(Oversize::Pixels {
            width: 8000,
            height: 7000,
        });
        let empty = Content::Text {
            lines: Vec::new(),
            truncated: None,
        };
        for (content, expected) in [
            (diff(Vec::new()), "no changes"),
            (empty, "empty file"),
            (Content::Binary { len: 2_300_000 }, "binary file (2.1M)"),
            (Content::Special, "not a regular file"),
            (
                Content::Unreadable(io::ErrorKind::PermissionDenied),
                "can't read: permission denied",
            ),
            (
                Content::TooLarge(Oversize::Bytes(64_000_000)),
                "image over 50 MiB (61M), not shown",
            ),
            (oversize, "image over 50 MP (8000×7000), not shown"),
            (Content::DiffFailed, "can't read the diff"),
            (Content::NotARepo, "not in a git repository"),
            (Content::NoCommits, "no commits yet"),
        ] {
            let mut app = typed("7jd");
            land(&mut app, content);

            let terminal = render_sized(&mut app, 48, 20);

            assert_eq!(row_text(&terminal, 3).trim(), expected);
        }
    }

    #[test]
    fn a_page_names_the_pager_still_drawing_its_diff() {
        let mut app = typed("7jd");
        let job = app.take_preview_request().expect("a request");
        let drawing = AppEvent::Previewed(PreviewDone {
            path: job.path,
            kind: PreviewKind::Diff,
            outcome: Outcome::Drawing {
                pager: "delta".to_owned(),
            },
        });
        flow_for_event(&mut app, drawing, &test_fs::fixture_fs());

        let terminal = render_sized(&mut app, 72, 20);

        assert_eq!(row_text(&terminal, 3).trim(), "delta~");
    }

    #[test]
    fn the_footer_says_what_the_page_is_short_of_and_the_line_it_is_on() {
        let start = || Content::Text {
            lines: vec![Line::raw("a"), Line::raw("b")],
            truncated: Some(1_100_000),
        };
        let picture = Content::Picture(Picture {
            image: DynamicImage::new_rgb8(1, 1),
            width: 4032,
            height: 3024,
        });
        for (content, width, expected) in [
            (start(), 48, "?  line 2 - first 1 MiB of 1.0M  "),
            (start(), 28, "?  line 2   "),
            (picture, 48, "?  4032×3024   "),
        ] {
            let mut app = typed("7j<CR>");
            land(&mut app, content);
            render_sized(&mut app, width, 20);
            press(&mut app, "j");

            let terminal = render_sized(&mut app, width, 20);

            let footer = row_text(&terminal, 19);
            assert!(footer.starts_with(expected), "{footer}");
        }
    }

    #[test]
    fn a_page_beside_the_tree_says_so_on_its_frame() {
        let mut app = typed("7jd");
        land(
            &mut app,
            Content::Diff {
                patch: Patch {
                    lines: vec![line(LineKind::Added, 7, "a")],
                },
                paged: None,
                truncated: true,
                pager_failed: Some("delta timed out".to_owned()),
            },
        );

        let terminal = render_sized(&mut app, 120, 12);

        let row = |y| row_text(&terminal, y);
        assert!((0..4).any(|y| row(y).ends_with(" diff +")));
        assert!(
            (6..12)
                .any(|y| row(y).ends_with(" delta timed out - first 1 MiB of the diff - line 7 +")),
            "{}",
            terminal.backend()
        );
    }

    #[test]
    fn escape_sequences_render_inert() {
        let source = "let s = \"\x1b[2J\x1b]0;title\x07ok\tx\"; // \u{9b}31m\n";
        let lines = Highlighter::load()
            .highlight("evil.rs", source, &|| false)
            .expect("never stopped");
        let mut app = typed("7j<CR>");
        land(
            &mut app,
            Content::Text {
                lines,
                truncated: None,
            },
        );

        let terminal = render_sized(&mut app, 72, 20);

        assert!(row_text(&terminal, 3).contains("^[[2J"));
        let cells = terminal.backend().buffer().content();
        assert!(
            cells
                .iter()
                .all(|cell| !cell.symbol().contains(char::is_control))
        );
    }

    #[test]
    fn draws_a_calls_page_over_the_pane() {
        let mut app = app_with_an_edit("<C-w>j<Space>");
        land(&mut app, edited());

        insta::assert_snapshot!(render_sized(&mut app, 34, 30).backend());
    }

    /// The first row of the feed, its rule.
    fn feed_top(terminal: &Terminal<TestBackend>) -> Option<u16> {
        let height = terminal.backend().buffer().area.height;
        (1..height).find(|&y| row_text(terminal, y).starts_with("----"))
    }

    #[test]
    fn draws_the_activity_under_a_page_and_the_band_where_the_keys_are() {
        let mut app = on_readme(edited());
        render_sized(&mut app, 34, 30);
        press(&mut app, "2jA<C-w>j");
        insta::assert_snapshot!(render_sized(&mut app, 34, 30).backend());

        app.set_shades(&van_helsing_shades());
        let terminal = render_sized(&mut app, 34, 30);
        let feed = feed_top(&terminal).unwrap();
        assert_eq!(band_rows(&terminal, 5), [feed + 1]);

        press(&mut app, "<C-w>j");
        let terminal = render_sized(&mut app, 34, 30);
        let cursor = cell_row(&terminal, "let session =");
        assert_eq!(band_rows(&terminal, 5), [cursor]);

        press(&mut app, "<C-w>j<Space>");
        let terminal = render_sized(&mut app, 34, 30);
        assert!(row_text(&terminal, 0).starts_with("< E README.md"));
        assert_eq!(band_rows(&terminal, 5), [0; 0]);
    }

    #[test]
    fn a_click_on_the_corner_or_a_line_leaves_a_page_over_the_activity() {
        let mut app = on_readme(edited());
        render_sized(&mut app, 34, 30);
        press(&mut app, "2j");
        let line = app.page_line();

        click_at(&mut app, (33, 29), 0);
        let feed = feed_top(&render_sized(&mut app, 34, 30)).unwrap();
        assert!(app.is_page_covering() && !app.is_feed_active());
        assert_eq!(app.page_line(), line);

        click_at(&mut app, (5, feed + 1), 1_000);
        assert!(app.is_page_covering() && app.is_feed_active());

        // A row of the page takes the keys back, and its header closes it.
        let terminal = render_sized(&mut app, 34, 30);
        click_at(&mut app, (5, cell_row(&terminal, "}")), 2_000);
        assert!(app.is_page_covering() && !app.is_feed_active());

        press(&mut app, "<C-w>j");
        render_sized(&mut app, 34, 30);
        click_at(&mut app, (5, 0), 3_000);
        assert!(!app.is_page_covering());
        assert!(app.is_feed_shown() && !app.is_feed_active());
    }

    #[test]
    fn the_activity_under_a_page_resizes_as_far_as_it_does_under_the_tree() {
        let mut app = on_readme(edited());
        press(&mut app, "A");
        let feed = feed_top(&render_sized(&mut app, 34, 30));

        press(&mut app, "2<C-w>+");
        assert_eq!(
            feed_top(&render_sized(&mut app, 34, 30)),
            feed.map(|y| y - 2)
        );

        // The header, the blank row under it and one more stay.
        press(&mut app, "99<C-w>+");
        assert_eq!(feed_top(&render_sized(&mut app, 34, 30)), Some(3));
    }

    #[test]
    fn a_calls_page_says_why_it_has_no_diff() {
        for (content, width, reason) in [
            (Content::NotARepo, 48, "not in a git repository"),
            (diff(Vec::new()), 34, "unchanged since the last commit"),
            (diff(Vec::new()), 28, "unchanged since last commit"),
        ] {
            let mut app = app_with_an_edit("<C-w>j<Space>");
            land(&mut app, content);

            let terminal = render_sized(&mut app, width, 20);

            let row = row_text(&terminal, cell_row(&terminal, "tool") + 2);
            assert_eq!(row.trim_end(), reason);
        }
    }

    #[test]
    fn a_calls_page_heads_its_diff_with_what_it_is() {
        for (width, heading) in [
            (34, "changes since the last commit"),
            (28, "changes since last commit"),
        ] {
            let mut app = app_with_an_edit("<C-w>j<Space>");
            land(&mut app, edited());

            let terminal = render_sized(&mut app, width, 30);

            let row = row_text(&terminal, cell_row(&terminal, "tool") + 2);
            assert_eq!(row.trim_end(), heading);
        }
    }

    #[test]
    fn a_calls_page_shows_its_cursor_only_on_the_diff() {
        let mut app = app_with_an_edit("<C-w>j<Space>");
        land(&mut app, edited());
        app.set_shades(&van_helsing_shades());
        let band = app.shades().on(Ground::Band, Color::Reset).unwrap().bg;
        let mut banded_rows = |keys| {
            press(&mut app, keys);
            let terminal = render_sized(&mut app, 34, 30);
            let buffer = terminal.backend().buffer();
            let rows = (0..30).filter(|&y| buffer[(33, y)].style().bg == band);
            rows.map(|y| row_text(&terminal, y).trim_end().to_owned())
                .collect::<Vec<String>>()
        };

        assert_eq!(banded_rows(""), [""; 0]);
        assert_eq!(banded_rows("j"), ["41 impl SessionStore"]);
        assert_eq!(banded_rows("k"), [""; 0]);
    }

    #[test]
    fn a_page_draws_at_any_size() {
        for keys in ["G<CR>", "G<CR>?", "Gl", "<C-w>j<Space>"] {
            for (width, height) in [(1, 1), (2, 3), (5, 2), (12, 4), (34, 5), (100, 2)] {
                let mut app = app_with_an_edit(keys);
                land(&mut app, edited());
                render_sized(&mut app, width, height);
                press(&mut app, "G");
                render_sized(&mut app, width, height);
            }
        }
    }

    fn cell_row(terminal: &Terminal<TestBackend>, text: &str) -> u16 {
        let height = terminal.backend().buffer().area.height;
        (0..height)
            .find(|&y| row_text(terminal, y).contains(text))
            .unwrap_or_else(|| panic!("no row says {text}:\n{}", terminal.backend()))
    }

    #[test]
    fn a_quick_second_click_leaves_alone_what_the_first_one_uncovered() {
        let mut app = on_readme(edited());
        let auto_collapse = app.is_auto_collapse_on();
        render_sized(&mut app, 34, 30);

        for millis in [0, 100] {
            click_at(&mut app, (27, 0), millis);
            let terminal = render_sized(&mut app, 34, 30);
            assert_eq!(row_text(&terminal, 0).trim_end(), "agent-filetree");
        }

        assert_eq!(app.is_auto_collapse_on(), auto_collapse);
    }

    #[test]
    fn the_pages_header_and_next_file_light_up_under_the_pointer() {
        let mut app = on_readme(edited());
        read_git(&mut app);
        let other = Activity {
            paths: vec![Path::new(ROOT).join("docs/config.md")],
            write_kind: Some(WriteKind::Modified),
            ..test_fs::activity("2", Kind::Write, Phase::Succeeded)
        };
        let followed = AppEvent::Followed(Followed::Activity(vec![other]));
        flow_for_event(&mut app, followed, &test_fs::fixture_fs());
        app.set_shades(&van_helsing_shades());
        let hover = app.shades().on(Ground::Hover, Color::Reset).unwrap().bg;
        let terminal = render_sized(&mut app, 34, 30);
        let next = cell_row(&terminal, "config.md");

        move_to(&mut app, (5, 0));
        let terminal = render_sized(&mut app, 34, 30);
        assert_eq!(terminal.backend().buffer()[(5, 0)].style().bg, hover);

        click_at(&mut app, (5, next), 0);
        assert_eq!(
            app.tree().path(app.rows()[app.cursor()].id),
            Path::new(ROOT).join("docs/config.md")
        );
    }
}
