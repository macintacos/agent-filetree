//! A page: one file, its diff, or a feed line's call, over everything but the open feed and the
//! footer, or in a frame beside the tree where there is room for both.

use std::io::ErrorKind;
use std::path::Path;
use std::time::SystemTime;

use agent_filetree::preview::{
    Content, LineKind, MAX_BYTES, MAX_PICTURE_BYTES, MAX_PICTURE_PIXELS, Oversize, PreviewKind,
};
use agent_filetree::theme::{self, Glyphs, Ground, Ink};
use agent_filetree_core::{Badge, FeedLine};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Block;
use ratatui_image::{FilterType, Resize, StatefulImage};

use super::expander::Glyph;
use super::feed::time_ago;
use super::trail::{reason, trail};
use super::tree_view::{counts_text, format_size};
use super::{
    MARGIN, cells, code, cut_end, expander, ground, inspect, line_context, nvim, printable,
    root_name, saturate,
};
use crate::app::{App, Body, DiffBody, FileToVisit, Gutter, NEXT_CHANGED, PageRow, Part, Target};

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
/// goes back and on each row of the body. In a frame, Neovim's screen takes the body's place while
/// it shows.
pub(super) fn draw(frame: &mut Frame, app: &mut App, area: Rect, spot: Spot, now: SystemTime) {
    app.time_page(now);
    let inside = Block::bordered().inner(area);
    let (rows, body) = match spot {
        Spot::Cover => (area, draw_header(frame, app, area, now)),
        Spot::Frame => {
            // Before the page's own layout, which takes the line it lands on.
            app.lay_out_nvim(inside);
            (inside.inner(MARGIN), inside.inner(MARGIN))
        }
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
        let title = Rect {
            width: area.width.saturating_sub(1),
            height: area.height.min(1),
            ..area
        };
        if let Some(control) = expander::target(app, title) {
            app.place_target(control, Target::Expander);
            expander::light(frame.buffer_mut(), app, control, Glyph::Centred);
        }
    }
    if app.is_nvim_shown() {
        nvim::draw(frame, app, inside);
        return;
    }
    draw_rows(frame, app, body, &fields, now);
    ground::draw_ends(frame, app, rows);
    if spot == Spot::Cover {
        raise_controls(frame, app, area);
    }
    if app.inspected().is_none() && app.shown_content().is_none() && app.is_page_slow(now) {
        draw_loading(frame, app, body);
    }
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
    let control = expander::target(app, name);
    if let Some(control) = control {
        app.place_target(control, Target::Expander);
    }

    if app.menu().is_some() {
        ground::lay(frame.buffer_mut(), name, &app.shades(), Ground::Open);
    } else if app.is_hovered(Target::PageHeader) {
        let ground = app.control_ground(Target::PageHeader);
        ground::lay(frame.buffer_mut(), name, &app.shades(), ground);
    }
    if let Some(control) = control {
        expander::light(frame.buffer_mut(), app, control, Glyph::Last);
    }

    body
}

/// On a touchscreen, raises the chevron and the expander at the ends of the header's first row in
/// `area`, unless that row lies on a ground of its own.
fn raise_controls(frame: &mut Frame, app: &mut App, area: Rect) {
    if area.is_empty() || app.menu().is_some() || app.is_hovered(Target::PageHeader) {
        return;
    }

    let chevron = Rect::new(area.x, area.y, 1, 1);
    ground::raise_control(frame, app, chevron);
    if let Some(control) = expander::target(app, Rect { height: 1, ..area })
        && !app.is_hovered(Target::Expander)
    {
        ground::raise_control(frame, app, expander::glyph(control));
    }
}

fn past_chevron(row: Rect) -> Rect {
    let x = TEXT_X.min(row.width);
    Rect {
        x: row.x + x,
        width: row.width - x,
        ..row
    }
}

/// Draws the back chevron, what the page is of, for a file its line counts and its place among the
/// files the agent changed, and the control that shows it larger.
fn draw_name(frame: &mut Frame, app: &App, row: Rect, now: SystemTime) {
    let glyphs = app.glyphs();
    let quiet = Style::new().fg(app.shades().ink(Ink::Quiet));
    let row = expander::draw(frame.buffer_mut(), app, row);
    let text = past_chevron(row);
    let width = usize::from(text.width);
    frame.render_widget(Span::styled(glyphs.back, quiet), row);

    if let Some(line) = app.inspected() {
        let title = inspect::title(line, &line_context(app, now), width);
        frame.render_widget(title.patch_style(Modifier::BOLD), text);
        return;
    }

    let name = shown_name(app);
    let end = standing(app, width.saturating_sub(cells(&name) + GAP));
    frame.render_widget(
        Span::styled(cut_end(&name, width, glyphs.ellipsis), Modifier::BOLD),
        text,
    );
    draw_end(frame, end, quiet, text);
}

/// The line counts of the page's file and its place among the files the agent changed, as much of
/// them as fits `room` columns.
fn standing(app: &App, room: usize) -> String {
    let Some(path) = app.shown_path() else {
        return String::new();
    };
    let place = app.file_to_visit(path);
    let counts = counts(app, path);
    let forms = [
        end_words(counts.as_deref(), place.as_ref()),
        end_words(counts.as_deref(), None),
    ];

    forms
        .into_iter()
        .find(|end| cells(end) <= room)
        .unwrap_or_default()
}

/// Draws `words` at the right end of `row`. A line's own style would colour the rest of the row too.
fn draw_end(frame: &mut Frame, words: String, style: Style, row: Rect) {
    let words = Line::from(Span::styled(words, style));
    frame.render_widget(words.right_aligned(), row);
}

/// `+4 −9  3/5`, less what is not known.
fn end_words(counts: Option<&str>, place: Option<&FileToVisit>) -> String {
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
    let Some(path) = app.shown_path() else {
        return Vec::new();
    };
    let glyphs = app.glyphs();
    let quiet = Style::new().fg(app.shades().ink(Ink::Quiet));
    let folder = match path.parent().and_then(|folder| app.tree().relative(folder)) {
        Some(folder) if !folder.as_os_str().is_empty() => printable(folder.as_os_str()),
        _ => root_name(app.root()),
    };
    let calls: Vec<&FeedLine> = app.calls_on(path).collect();
    let trail = (!calls.is_empty()).then(|| trail(&calls, width, app.signs(), quiet, now));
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
    app.shown_path()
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
        (ink(Ink::Faint), Style::new().fg(Color::Reset))
    };

    // The corners, a blank at each end of the title, and the control after it.
    let control = expander::line(app, Glyph::Centred);
    let taken = 4 + control.as_ref().map_or(0, Line::width);
    let room = usize::from(area.width).saturating_sub(taken);
    let (title, mark) = if let Some(line) = app.inspected() {
        let title = inspect::title(line, &line_context(app, now), room);
        (title, None)
    } else {
        let mark = if app.shown_kind() == PreviewKind::Diff && !app.is_nvim_shown() {
            " diff "
        } else {
            ""
        };
        let file = shown_name(app);
        let standing = standing(app, room.saturating_sub(cells(&file) + GAP + cells(mark)));
        let mut title = Line::from(Span::styled(file, name));
        if !standing.is_empty() {
            let standing = format!("{}{standing}", " ".repeat(GAP));
            title.push_span(Span::styled(standing, ink(Ink::Quiet)));
        }
        (title, Some(Line::styled(mark, ink(Ink::Quiet))))
    };
    let mut padded = Line::from(" ").style(title.style);
    padded.extend(title.spans);
    padded.push_span(" ");

    let mut block = Block::bordered()
        .border_set(glyphs.border)
        .border_style(border)
        .title(padded);
    if let Some(mark) = mark.filter(|mark| mark.width() > 0) {
        block = block.title(mark.right_aligned());
    }
    if let Some(control) = control {
        block = block.title(control.right_aligned());
    }
    // Neovim says its own on its status line.
    let status: Vec<String> = if app.is_nvim_shown() {
        Vec::new()
    } else {
        shortfalls(app).into_iter().chain(line(app)).collect()
    };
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
        None => app.shown_content(),
    };

    content.map_or_default(notes)
}

/// Says that the page's file is still loading, or which pager is still drawing its diff.
fn draw_loading(frame: &mut Frame, app: &App, body: Rect) {
    let Some(row) = body.rows().next() else {
        return;
    };
    let what = app.preview_drawing().unwrap_or("loading");
    let text = format!("{what}{}", app.glyphs().ellipsis);

    let quiet = app.shades().ink(Ink::Quiet);
    frame.render_widget(Span::styled(text, quiet), code_area(Body::Loading, row));
}

/// The cells of `row` that the code of `body` takes.
fn code_area(body: Body<'_>, row: Rect) -> Rect {
    let x = body.code_x(row.width).min(row.width);
    Rect {
        x: row.x + x,
        width: row.width - x,
        ..row
    }
}

/// Draws the rows of the page in `body` from its first shown, with the cursor's row on its ground
/// unless a menu has the keys, and places a target on each.
fn draw_rows(
    frame: &mut Frame,
    app: &mut App,
    body: Rect,
    fields: &[Line<'static>],
    now: SystemTime,
) {
    let drawn: Vec<(usize, PageRow)> = app
        .page_rows()
        .iter()
        .cloned()
        .enumerate()
        .skip(app.drawn_page_offset())
        .take(usize::from(body.height))
        .collect();
    let shows_cursor = app.is_page_open() && app.is_page_cursor_shown() && app.menu().is_none();
    let lit = app.drawn_page_cursor_rows();
    let is_file = app.inspected().is_none();

    for ((index, row), area) in drawn.into_iter().zip(body.rows()) {
        let target = match row {
            PageRow::Next if is_file => Target::Key(&NEXT_CHANGED),
            _ => Target::PageRow(index),
        };
        draw_row(frame, app, &row, area, fields, now);
        if shows_cursor && lit.contains(&index) {
            let ground = app.page_cursor_ground();
            ground::lay(frame.buffer_mut(), area, &app.shades(), ground);
        }
        app.place_target(area, target);
    }
}

fn draw_row(
    frame: &mut Frame,
    app: &App,
    row: &PageRow,
    area: Rect,
    fields: &[Line<'static>],
    now: SystemTime,
) {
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
            // On a call's page it stands in for the heading over the diff.
            let area = if app.inspected().is_some() {
                area
            } else {
                code_area(Body::Notice, area)
            };
            if let Some(notice) = page_notice(app, area.width, now) {
                frame.render_widget(Span::styled(notice, quiet), area);
            }
        }
        PageRow::Committed => {
            let area = code_area(shown_body(app, area.width), area);
            let words = committed(app, now).unwrap_or_default();
            frame.render_widget(Span::styled(words, quiet), area);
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
    let line = match body {
        Body::Text(lines) | Body::Paged(lines) => lines.get(part.line),
        Body::Patch(lines) => lines.get(part.line).map(|line| &line.text),
        Body::Empty | Body::Notice | Body::Loading => None,
    };
    let Some(line) = line else { return };
    let kind = part.kind;

    let shown = code::slice(line, &part.text);
    let Gutter { numbers, code_x } = app.page_gutter();
    if kind == LineKind::Hunk {
        let number = part
            .number
            .filter(|_| numbers == 0)
            .map(|number| format!("line {number}"));
        let scope = Some(line.to_string()).filter(|scope| !scope.is_empty());
        let words: Vec<String> = number.into_iter().chain(scope).collect();
        let words = words.join(&format!(" {} ", app.glyphs().separator));

        let x = if numbers == 0 { 0 } else { code_x }.min(area.width);
        let room = area.width - x;
        let words = cut_end(&words, usize::from(room), app.glyphs().ellipsis);
        buf.set_span(area.x + x, area.y, &Span::styled(words, quiet), room);
        return;
    }
    if kind == LineKind::Note && !matches!(body, Body::Paged(_)) {
        let x = code_x.min(area.width);
        let shown = shown.patch_style(quiet);
        buf.set_line(area.x + x, area.y, &shown, area.width - x);
        return;
    }
    if matches!(kind, LineKind::File | LineKind::Note) {
        buf.set_line(area.x, area.y, &shown, area.width);
        return;
    }

    if numbers > 0
        && part.is_first
        && kind != LineKind::Removed
        && let Some(number) = part.number
    {
        let number = format!("{number:>numbers$}");
        buf.set_stringn(area.x, area.y, number, usize::from(area.width), quiet);
    }
    if part.is_first {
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
    let x = code_x.saturating_add(part.indent).min(area.width);
    buf.set_line(area.x + x, area.y, &shown, area.width - x);
    code::lay_kind(buf, area, &shades, kind, Ground::Plain);
}

/// What the page that shows draws in a body `width` columns wide.
fn shown_body(app: &App, width: u16) -> Body<'_> {
    match app.inspect_diff() {
        Some(DiffBody::Loaded(content)) => Body::of(Some(content), width),
        Some(_) => Body::Empty,
        None => Body::of(app.shown_content(), width),
    }
}

/// Draws the key and the name of the next file `w` goes to, with its counts and place.
fn draw_next(frame: &mut Frame, app: &App, area: Rect) {
    let Some(next) = app.next_file_to_visit() else {
        return;
    };
    let quiet = Style::new().fg(app.shades().ink(Ink::Quiet));
    let key = app
        .key_for(&NEXT_CHANGED)
        .map_or_default(|key| format!("{key} "));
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

/// When the agent committed or pushed the page's file, if it did last.
fn committed(app: &App, now: SystemTime) -> Option<String> {
    let file = app.committed()?;
    let verb = if file.badge == Badge::Pushed {
        "pushed"
    } else {
        "committed"
    };

    Some(format!("{verb} {}", time_ago(file.at, now)))
}

/// Why the page that shows has no lines, in at most `width` columns where it has a shorter form;
/// `None` when a call named no file, or its diff is not slow yet.
fn page_notice(app: &App, width: u16, now: SystemTime) -> Option<String> {
    let glyphs = app.glyphs();
    let content = match app.inspect_diff() {
        None => app.shown_content()?,
        Some(DiffBody::Loaded(content)) => content,
        Some(DiffBody::Absent) => return None,
        Some(DiffBody::OutsideTree) => return Some("outside the tree".to_owned()),
        Some(DiffBody::Loading { drawing }) => {
            let what = drawing.or_else(|| app.is_page_slow(now).then_some("loading"))?;
            return Some(format!("{what}{}", glyphs.ellipsis));
        }
    };

    if matches!(content, Content::Diff { patch, .. } if patch.lines.is_empty()) {
        if app.is_page_ignored() {
            return Some("ignored by git".to_owned());
        }
        if app.inspected().is_none()
            && let Some(committed) = committed(app, now)
        {
            return Some(committed);
        }
    }
    notice(content, width, glyphs)
}

/// What stands in for the lines of `content` that has none, in at most `width` columns where it has
/// a shorter form; `None` when there are lines.
pub(super) fn notice(content: &Content, width: u16, glyphs: &Glyphs) -> Option<String> {
    let text = match content {
        Content::Diff { patch, .. } if patch.lines.is_empty() => {
            inspect::unchanged(width).to_owned()
        }
        Content::Diff { patch, .. } if patch.is_of_empty_file() => "empty file".to_owned(),
        Content::Text { lines, .. } if lines.is_empty() => "empty file".to_owned(),
        Content::Diff { .. } | Content::Text { .. } => return None,
        Content::Picture(picture) => {
            format!("picture ({}×{})", picture.width, picture.height)
        }
        Content::NotARepo => "not in a git repository".to_owned(),
        Content::NoCommits => "no commits yet".to_owned(),
        Content::DiffFailed => "can't read the diff".to_owned(),
        Content::Binary { len } => {
            let size = format_size(*len);
            let digits = size.trim_end_matches(char::is_alphabetic);
            let unit = size[digits.len()..].trim_end_matches('B');
            format!("binary {} {digits} {unit}B", glyphs.separator)
        }
        Content::Special => "not a regular file".to_owned(),
        Content::Unreadable(ErrorKind::NotFound) => "not on disk".to_owned(),
        Content::Unreadable(kind) => format!("can't read: {kind}"),
        Content::TooLarge(Oversize::Bytes(len)) => format!(
            "image over {} MiB ({}), not shown",
            MAX_PICTURE_BYTES / (1024 * 1024),
            format_size(*len)
        ),
        Content::TooLarge(Oversize::Pixels { width, height }) => format!(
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
    use std::time::Duration;

    use agent_filetree::follow::Followed;
    use agent_filetree::git_status::{Branch, GitRead, Head, LineCounts, Repo};
    use agent_filetree::preview::{
        Highlighter, Outcome, Patch, PatchLine, Picture, PreviewDone, PreviewJob,
    };
    use agent_filetree::rex::Request;
    use agent_filetree::tree::GitStatus;
    use agent_filetree_core::{Activity, GitAction, Kind, Phase, WriteKind};
    use image::DynamicImage;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::style::Color;

    use super::*;
    use crate::app::touch::tests::touch_at;
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs::{self, ROOT, patch_line as line};
    use crate::ui::tests::{
        app_with_an_edit, band_rows, click_at, locate, move_to, press, render_after, render_pane,
        render_sized, row_text, typed, van_helsing_shades,
    };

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
        finish(app, job, content);
    }

    /// Lands `content` for `job`.
    fn finish(app: &mut App, job: PreviewJob, content: Content) {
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

    /// As `on_readme`, for an agent that edited docs/config.md too.
    fn on_readme_of_two(content: Content) -> App {
        let mut app = app_with_an_edit("");
        let edit = Activity {
            paths: vec![Path::new(ROOT).join("docs/config.md")],
            ..test_fs::activity("2", Kind::Write, Phase::Succeeded)
        };
        let edited = AppEvent::Followed(Followed::Activity(vec![edit]));
        flow_for_event(&mut app, edited, &test_fs::fixture_fs());

        press(&mut app, "G<CR>");
        land(&mut app, content);
        app
    }

    fn whole_file() -> Content {
        Content::Text {
            lines: vec![Line::raw("the whole file")],
            truncated: None,
        }
    }

    #[test]
    fn a_step_keeps_the_page_on_screen_until_the_next_one_is_ready() {
        for (key, name) in [
            ("w", "config.md"),
            ("b", "config.md"),
            ("]c", "config.md"),
            ("d", "README.md"),
        ] {
            let mut app = on_readme_of_two(diff(vec![
                line(LineKind::File, 0, "M README.md"),
                line(LineKind::Hunk, 1, ""),
                line(LineKind::Added, 1, "new"),
            ]));
            let before = render_sized(&mut app, 34, 20).backend().clone();

            press(&mut app, key);
            let mut job = app.take_preview_request().expect("a request");
            assert_eq!(render_sized(&mut app, 34, 20).backend(), &before, "{key}");

            // A file whose diff turns out empty loads its lines next.
            if name == "config.md" {
                finish(&mut app, job, diff(Vec::new()));
                job = app.take_preview_request().expect("a request");
                assert_eq!(render_sized(&mut app, 34, 20).backend(), &before, "{key}");
            }
            finish(&mut app, job, whole_file());
            let after = render_sized(&mut app, 34, 20);
            assert!(row_text(&after, 0).contains(name), "{key}");
            assert!(
                after.backend().to_string().contains("the whole file"),
                "{key}"
            );
        }
    }

    #[test]
    fn a_page_slow_to_load_says_so_under_its_own_name() {
        let mut app = on_readme_of_two(edited());
        app.set_shades(&van_helsing_shades());
        render_sized(&mut app, 34, 20);

        press(&mut app, "w");
        app.take_preview_request();
        render_sized(&mut app, 34, 20);
        let slow = Duration::from_millis(200);
        assert_eq!(app.next_wake(test_fs::now()), Some(slow));
        // Another step does not start the wait again.
        for _ in 0..2 {
            press(&mut app, "w");
            app.take_preview_request();
        }
        let terminal = render_after(&mut app, (34, 20), slow);

        assert!(row_text(&terminal, 0).contains("config.md"));
        let screen = terminal.backend().to_string();
        assert!(screen.contains("  loading~"), "{screen}");
        assert!(!screen.contains("w README.md"), "{screen}");
        assert_eq!(band_rows(&terminal, 20), [0; 0]);
        assert_eq!(app.next_wake(test_fs::now() + slow), None);
    }

    #[test]
    fn a_page_opened_from_the_tree_says_nothing_until_it_is_slow() {
        let mut app = typed("7j<CR>");
        app.set_shades(&van_helsing_shades());
        app.take_preview_request();

        let at_once = render_sized(&mut app, 34, 20);
        let slow = render_after(&mut app, (34, 20), Duration::from_millis(200));

        assert_eq!(band_rows(&at_once, 20), [0; 0]);
        assert!(!at_once.backend().to_string().contains("loading"));
        assert!(slow.backend().to_string().contains("  loading~"));
    }

    #[test]
    fn a_page_closed_before_its_step_landed_opens_on_the_new_file() {
        let from_the_tree = on_readme_of_two(edited());
        let mut from_a_peek = on_readme_of_two(edited());
        press(&mut from_a_peek, "hl");
        land(&mut from_a_peek, edited());
        press(&mut from_a_peek, "<CR>");

        for mut app in [from_the_tree, from_a_peek] {
            render_sized(&mut app, 34, 20);
            press(&mut app, "w");
            app.take_preview_request();
            render_sized(&mut app, 34, 20);

            press(&mut app, "h<CR>");
            app.take_preview_request();
            let terminal = render_sized(&mut app, 34, 20);

            assert!(row_text(&terminal, 0).contains("config.md"));
        }
    }

    #[test]
    fn a_page_opened_on_an_empty_diff_is_blank_until_the_files_lines_load() {
        let mut app = app_with_an_edit("G<CR>");
        let job = app.take_preview_request().expect("a request");
        let before = render_sized(&mut app, 34, 20).backend().clone();

        finish(&mut app, job, diff(Vec::new()));
        app.take_preview_request();

        assert_eq!(render_sized(&mut app, 34, 20).backend(), &before);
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
        assert!(row_text(&terminal, 1).starts_with("line 41 - impl SessionStore"));
    }

    #[test]
    fn the_line_above_a_hunk_is_one_quiet_grey_cut_where_the_page_ends() {
        let mut hunk = line(LineKind::Hunk, 48, "fn session_for(id: SessionId)");
        hunk.text = hunk.text.patch_style(Color::Blue);
        let mut app = on_readme(diff(vec![
            line(LineKind::File, 0, "M README.md"),
            hunk,
            line(LineKind::Added, 48, "new"),
        ]));
        app.set_shades(&van_helsing_shades());

        let terminal = render_sized(&mut app, 28, 16);

        assert_eq!(row_text(&terminal, 1), "line 48 - fn session_for(id~");
        let quiet = app.shades().ink(Ink::Quiet);
        let buffer = terminal.backend().buffer();
        assert!((0..28).all(|x| buffer[(x, 1)].fg == quiet));
    }

    #[test]
    fn a_count_sends_the_top_and_bottom_keys_to_that_line_of_the_file() {
        let mut app = on_readme(edited());
        render_sized(&mut app, 34, 30);

        for (keys, line) in [("43gg", 43), ("41G", 41), ("70G", 90), ("2gg", 41)] {
            press(&mut app, keys);
            assert_eq!(app.page_line(), NonZeroUsize::new(line), "{keys}");
        }
    }

    #[test]
    fn a_count_goes_by_rows_where_a_pager_drew_the_diff() {
        let drawn = Content::Diff {
            patch: Patch {
                lines: vec![line(LineKind::Added, 1, "new")],
            },
            paged: Some(vec![Line::raw("from delta"); 5]),
            truncated: false,
            pager_failed: None,
        };
        let mut app = on_readme(drawn);
        render_sized(&mut app, 72, 30);

        press(&mut app, "3G");

        assert_eq!(app.page_cursor_rows(), 2..3);
    }

    #[test]
    fn the_band_covers_every_row_of_a_wrapped_line() {
        let long = "one two three four five six seven eight nine ten";
        let mut app = on_readme(Content::Text {
            lines: vec![Line::raw("short"), Line::raw(long), Line::raw("end")],
            truncated: None,
        });
        app.set_shades(&van_helsing_shades());
        render_sized(&mut app, 28, 20);

        press(&mut app, "j");
        let on_long = band_rows(&render_sized(&mut app, 28, 20), 20);
        press(&mut app, "j");
        let on_end = band_rows(&render_sized(&mut app, 28, 20), 20);

        assert_eq!((on_long, on_end), (vec![5, 6], vec![7]));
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
            (diff(Vec::new()), "unchanged since the last commit"),
            (empty, "empty file"),
            (diff(vec![line(LineKind::File, 0, "A a.rs")]), "empty file"),
            (Content::Binary { len: 2_300_000 }, "binary - 2.1 MB"),
            (Content::Binary { len: 12 }, "binary - 12 B"),
            (Content::Special, "not a regular file"),
            (Content::Unreadable(io::ErrorKind::NotFound), "not on disk"),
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

    /// The page of the folder `crates` in a pane of `columns`, over `content`.
    fn folder_page(content: Content, columns: u16) -> Terminal<TestBackend> {
        let mut app = typed("jd");
        render_pane(&mut app, columns, 20);
        land(&mut app, content);

        render_pane(&mut app, columns, 20)
    }

    /// The first cell of `text` on screen.
    fn cell_of(terminal: &Terminal<TestBackend>, text: &str) -> (u16, u16) {
        let buffer = terminal.backend().buffer();
        (0..buffer.area.height)
            .find_map(|y| {
                let row: Vec<&str> = (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect();
                let x = (0..row.len()).find(|&x| row[x..].concat().starts_with(text))?;
                Some((saturate(x), y))
            })
            .unwrap_or_else(|| panic!("no {text}:\n{}", terminal.backend()))
    }

    #[test]
    fn an_unchanged_folder_says_so_where_its_code_would_start() {
        for columns in [34, 110] {
            let (code, _) = cell_of(&folder_page(edited(), columns), "// end");

            let unchanged = folder_page(diff(Vec::new()), columns);

            assert_eq!(cell_of(&unchanged, "unchanged since").0, code, "{columns}");
        }
    }

    #[test]
    fn draws_an_unchanged_folders_page() {
        insta::assert_snapshot!(folder_page(diff(Vec::new()), 36).backend());
    }

    #[test]
    fn a_page_beside_the_tree_says_of_each_folder_the_cursor_is_on_that_it_is_unchanged() {
        let mut app = typed("7j<CR>");
        app.set_shades(&van_helsing_shades());
        render_pane(&mut app, 110, 20);
        land(&mut app, whole_file());
        press(&mut app, "<Tab>ggj");
        land(&mut app, diff(Vec::new()));

        let terminal = render_pane(&mut app, 110, 20);

        let words = cell_of(&terminal, "unchanged since the last commit");
        let ink = terminal.backend().buffer()[words].fg;
        assert_eq!(ink, app.shades().ink(Ink::Quiet));
    }

    #[test]
    fn an_unchanged_folder_says_so_in_whole_words() {
        for (columns, words) in [
            (35, "unchanged since the last commit"),
            (34, "unchanged since last commit"),
            (31, "unchanged since last commit"),
            (28, "unchanged"),
        ] {
            let terminal = folder_page(diff(Vec::new()), columns);

            let row = row_text(&terminal, cell_of(&terminal, "unchanged").1);
            assert_eq!(row.trim(), words, "{columns}");
        }
    }

    #[test]
    fn a_page_of_what_git_ignores_says_so() {
        let mut app = typed("10jd");
        land(&mut app, diff(Vec::new()));

        let terminal = render_sized(&mut app, 34, 20);

        assert_eq!(row_text(&terminal, 0).trim_end(), "< ignored.log");
        cell_of(&terminal, "ignored by git");
    }

    #[test]
    fn what_git_says_of_a_file_is_quiet_and_starts_where_its_code_does() {
        for (width, column) in [(34, 2), (72, 6)] {
            let mut app = on_readme(diff(vec![
                line(LineKind::File, 0, "R README.md"),
                line(LineKind::Note, 0, "renamed from old.md"),
                line(LineKind::Hunk, 8, ""),
                line(LineKind::Added, 8, "new"),
            ]));
            app.set_shades(&van_helsing_shades());

            let terminal = render_sized(&mut app, width, 20);

            let row = row_text(&terminal, 4);
            assert_eq!(row.find("renamed from old.md"), Some(column), "{row}");
            let cell = &terminal.backend().buffer()[(6, 4)];
            assert_eq!(cell.fg, app.shades().ink(Ink::Quiet));
        }
    }

    /// README.md's commit, two minutes ago.
    fn commit() -> AppEvent {
        AppEvent::Followed(Followed::Activity(vec![Activity {
            git_action: Some(GitAction::Commit),
            paths: vec![Path::new(ROOT).join("README.md")],
            at: 1_699_999_880_000,
            ..test_fs::activity("2", Kind::Git, Phase::Succeeded)
        }]))
    }

    #[test]
    fn a_call_on_a_committed_file_says_that_the_file_is_unchanged() {
        let mut app = app_with_an_edit("G");
        flow_for_event(&mut app, commit(), &test_fs::fixture_fs());
        press(&mut app, "<CR>");
        land(&mut app, whole_file());
        press(&mut app, "<C-w>j<CR>");
        land(&mut app, diff(Vec::new()));

        let terminal = render_sized(&mut app, 34, 30);

        cell_of(&terminal, "unchanged since the last commit");
    }

    #[test]
    fn a_page_says_when_the_agent_committed_the_file_it_shows() {
        let whole = || Content::Text {
            lines: vec![Line::raw("# Readme")],
            truncated: None,
        };
        let committed = |keys: &str, content| {
            let mut app = app_with_an_edit("G");
            flow_for_event(&mut app, commit(), &test_fs::fixture_fs());
            press(&mut app, keys);
            land(&mut app, content);
            let terminal = render_sized(&mut app, 34, 20);
            [4, 5, 6].map(|y| row_text(&terminal, y).trim().to_owned())
        };

        assert_eq!(
            committed("<CR>", whole()),
            ["committed 2m ago", "", "# Readme"]
        );
        assert_eq!(
            committed("d", diff(Vec::new())),
            ["committed 2m ago", "", ""]
        );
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

        render_sized(&mut app, 72, 20);
        let terminal = render_after(&mut app, (72, 20), Duration::from_millis(200));

        let row = row_text(&terminal, 3);
        assert_eq!(row.trim_end(), format!("{:6}delta~", ""));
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
    fn a_frames_title_says_what_a_covering_pages_header_does() {
        let mut app = on_readme(edited());
        read_git(&mut app);
        app.set_shades(&van_helsing_shades());
        let title = |app: &mut App| {
            let terminal = render_pane(app, 110, 20);
            let y = (0..4)
                .find(|&y| row_text(&terminal, y).ends_with('+'))
                .unwrap();
            (terminal, y)
        };

        let (terminal, y) = title(&mut app);
        let row = row_text(&terminal, y);
        let frame = &row[row.find("+ README").unwrap()..];
        assert!(frame.starts_with("+ README.md  +2 -1  1/1 --"), "{frame}");
        assert!(frame.ends_with("-- diff +"), "{frame}");

        let buffer = terminal.backend().buffer();
        let quiet = app.shades().ink(Ink::Quiet);
        for text in ["+2 -1", "1/1", " diff"] {
            let x = u16::try_from(row.find(text).unwrap()).unwrap() + 1;
            assert_eq!(buffer[(x, y)].fg, quiet, "{text}");
        }

        press(&mut app, "A<C-w>j");
        assert!(app.are_keys_on_feed_lines());
        let (terminal, y) = title(&mut app);
        let corner_x = row_text(&terminal, y).find("+ README").unwrap();
        let corner_x = u16::try_from(corner_x).unwrap();
        let colour = |x| terminal.backend().buffer()[(x, y)].fg;
        assert_eq!(colour(corner_x), app.shades().ink(Ink::Faint));
        assert_eq!(colour(corner_x + 2), Color::Reset, "the name");
    }

    #[test]
    fn the_header_ends_in_its_control_and_the_counts_give_way_to_it() {
        let mut app = on_readme_of_two(edited());
        read_git(&mut app);
        render_sized(&mut app, 34, 20);
        assert_eq!(
            row_text(&render_sized(&mut app, 34, 20), 0),
            "< README.md             +2 -1  2/2"
        );

        locate(&mut app);
        for (width, expected) in [
            (34, "< README.md         +2 -1  2/2  <>"),
            (28, "< README.md   +2 -1  2/2  <>"),
        ] {
            let terminal = render_sized(&mut app, width, 20);

            assert_eq!(row_text(&terminal, 0), expected);
        }
    }

    #[test]
    fn the_headers_control_lights_alone_and_takes_the_page_to_the_window() {
        let mut app = on_readme(edited());
        app.set_shades(&van_helsing_shades());
        render_sized(&mut app, 34, 20);
        locate(&mut app);
        render_sized(&mut app, 34, 20);

        move_to(&mut app, (30, 0));
        let terminal = render_sized(&mut app, 34, 20);
        let shades = app.shades();
        let ground = |x: u16| terminal.backend().buffer()[(x, 0)].bg;
        let lit = shades.on(Ground::Menu, Color::Reset).unwrap().bg.unwrap();
        assert_eq!(
            [5, 30, 31, 32, 33].map(|x| ground(x) == lit),
            [false, false, true, true, true],
            "its target starts a cell before what lights"
        );
        assert_eq!(ground(5), Color::Reset);

        press(&mut app, "m");
        let terminal = render_sized(&mut app, 34, 20);
        let under_menu = |x: u16| terminal.backend().buffer()[(x, 0)].bg;
        assert_eq!(under_menu(33), under_menu(5), "while a menu has the keys");
        press(&mut app, "<Esc>");
        render_sized(&mut app, 34, 20);

        click_at(&mut app, (30, 0), 0);
        assert_eq!(app.take_rex_requests(), [Request::Locate]);
        assert!(app.is_page_covering());
    }

    #[test]
    fn a_frame_beside_the_tree_ends_in_the_control_too() {
        let mut app = on_readme(edited());
        render_pane(&mut app, 110, 20);
        locate(&mut app);

        let terminal = render_pane(&mut app, 110, 20);

        let title = (0..4)
            .map(|y| row_text(&terminal, y))
            .find(|row| row.ends_with('+'))
            .unwrap();
        assert!(title.ends_with("-- diff - <> +"), "{title}");
    }

    #[test]
    fn draws_a_page_that_can_expand() {
        let mut app = on_readme_of_two(edited());
        read_git(&mut app);
        render_sized(&mut app, 28, 20);
        locate(&mut app);

        insta::assert_snapshot!(render_sized(&mut app, 28, 20).backend());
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

        let terminal = render_pane(&mut app, 120, 12);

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
        press(&mut app, "kA<C-w>j");
        insta::assert_snapshot!(render_sized(&mut app, 34, 30).backend());

        app.set_shades(&van_helsing_shades());
        let terminal = render_sized(&mut app, 34, 30);
        let feed = feed_top(&terminal).unwrap();
        assert_eq!(band_rows(&terminal, 5), [feed + 1]);

        press(&mut app, "<C-w>j");
        let terminal = render_sized(&mut app, 34, 30);
        let cursor = cell_row(&terminal, "pub fn load");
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

        // The header, the switch's row, the blank row under it and one more stay.
        press(&mut app, "99<C-w>+");
        assert_eq!(feed_top(&render_sized(&mut app, 34, 30)), Some(4));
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
    fn a_calls_page_says_that_its_diff_is_loading_once_that_is_slow() {
        let mut app = app_with_an_edit("<C-w>j<Space>");
        let under_the_fields = |terminal: &Terminal<TestBackend>| {
            let row = row_text(terminal, cell_row(terminal, "tool") + 2);
            row.trim_end().to_owned()
        };

        assert_eq!(under_the_fields(&render_sized(&mut app, 34, 20)), "");
        let slow = render_after(&mut app, (34, 20), Duration::from_millis(200));
        assert_eq!(under_the_fields(&slow), "loading~");

        // The next page to open starts its own wait.
        press(&mut app, "h<C-w>kG<CR>");
        app.take_preview_request();
        let opened = render_after(&mut app, (34, 20), Duration::from_secs(9));
        assert!(!opened.backend().to_string().contains("loading"));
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
        assert_eq!(banded_rows("j"), ["line 41 - impl SessionStore"]);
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

    #[test]
    fn a_fingertip_beside_the_way_back_or_the_expander_presses_it() {
        #[derive(Debug, PartialEq)]
        enum Did {
            WentBack,
            Expanded,
            Nothing,
        }
        for (at, expected) in [
            ((10, 0), Did::WentBack),
            ((10, 1), Did::WentBack),
            ((10, 2), Did::Nothing),
            ((27, 0), Did::WentBack),
            ((28, 0), Did::Expanded),
            ((34, 1), Did::Expanded),
        ] {
            let mut app = on_readme(edited());
            render_sized(&mut app, 34, 30);
            locate(&mut app);
            render_sized(&mut app, 34, 30);
            app.take_rex_requests();

            touch_at(&mut app, at, 0);

            let did = if !app.is_page_covering() {
                Did::WentBack
            } else if app.take_rex_requests().is_empty() {
                Did::Nothing
            } else {
                Did::Expanded
            };
            assert_eq!(did, expected, "{at:?}");
        }
    }
}
