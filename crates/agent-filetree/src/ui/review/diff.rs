//! The diff of a review: every changed file one after another, with the comments between its lines.

use std::ops::Range;

use agent_filetree::git_diff::Change;
use agent_filetree::theme::{self, Ground, Ink};
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Block;

use super::{card, change_words, notice, split_path};
use crate::app::{
    App, CLOSE_NODE, DocRow, DocRowKind, Part, Query, Review, ReviewPart, ReviewTarget, Target,
};
use crate::ui::code::{self, CodeRow};
use crate::ui::{cells, cut_end, ground, printable, saturate, search};

/// The blank cells between two parts of a file's row.
const GAP: usize = 2;
/// The shortest rule worth drawing after a file's name.
const LEAST_RULE: usize = 3;

/// The places of the diff's parts in a pane it covers.
#[derive(Debug, Clone, Copy)]
pub(super) struct CoverAreas {
    pub(super) header: Rect,
    pub(super) rows: Rect,
}

/// Splits `text` into the diff's parts, above `key_rows` rows of keys and the footer.
pub(super) fn cover_areas(text: Rect, key_rows: u16) -> CoverAreas {
    let air = u16::from(text.height >= super::LEAST_WITH_AIR);
    let [header, _, rows, _] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(air),
        Constraint::Fill(1),
        Constraint::Length(key_rows + 1),
    ])
    .areas(text);

    CoverAreas { header, rows }
}

/// Draws the frame around the diff: the file its first row is of, where the cursor is, and the kept
/// search. It is lit while the diff has the keys.
pub(super) fn draw_frame(frame: &mut Frame, app: &App, area: Rect) {
    let shades = app.shades();
    let quiet = Style::new().fg(shades.ink(Ink::Quiet));
    let has_keys = app.review().part() == ReviewPart::Diff && !app.is_palette_shown();
    let (border, name) = if has_keys {
        (theme::ACTIVE_BORDER, theme::ACTIVE_BORDER)
    } else {
        let faint = Style::new().fg(shades.ink(Ink::Faint));
        (faint, Style::new().fg(Color::Reset))
    };

    let mut block = Block::bordered()
        .border_set(app.glyphs().border)
        .border_style(border);
    if let Some(file) = first_file(app) {
        // The corners, and a blank at each end of both titles.
        let room = usize::from(area.width.saturating_sub(6));
        let label = FileLabel::fit(app, file, room);
        block = block
            .title(padded(label.start(name, quiet)))
            .title(padded(Line::from(Span::styled(label.place, quiet))).right_aligned());
    }
    if let Some(search) = search::kept_in_review(app) {
        block = block.title_bottom(padded(search));
    }
    block = block.title_bottom(padded(status(app)).right_aligned());

    frame.render_widget(block, area);
}

/// `line` with a blank at each end, unless it is empty.
fn padded(line: Line<'static>) -> Line<'static> {
    if line.width() == 0 {
        return line;
    }
    let mut padded = Line::from(" ");
    padded.extend(line.spans);
    padded.push_span(" ");

    padded
}

/// Draws the way back to the list and the file the first row is of, over a pane the diff covers.
pub(super) fn draw_header(frame: &mut Frame, app: &mut App, area: Rect) {
    let quiet = Style::new().fg(app.shades().ink(Ink::Quiet));
    frame.render_widget(Span::styled(app.glyphs().back, quiet), area);
    let text = Rect {
        x: area.x + 2.min(area.width),
        width: area.width.saturating_sub(2),
        ..area
    };
    if let Some(file) = first_file(app) {
        let label = FileLabel::fit(app, file, usize::from(text.width));
        frame.render_widget(label.start(Modifier::BOLD.into(), quiet), text);
        let place = Line::from(Span::styled(label.place, quiet));
        frame.render_widget(place.right_aligned(), text);
    } else {
        frame.render_widget("files", text);
    }

    let target = Target::Key(&CLOSE_NODE);
    app.place_target(area, target);
    if app.is_hovered(target) {
        let ground = app.control_ground(target);
        ground::lay(frame.buffer_mut(), area, &app.shades(), ground);
    } else {
        ground::raise_control(frame, app, Rect { width: 1, ..area });
    }
}

/// The file whose lines are the first on screen, unless the row that names it is there too.
fn first_file(app: &App) -> Option<usize> {
    let review = app.review();
    let row = review.rows().get(review.offset())?;

    match row.kind {
        DocRowKind::Name => None,
        // It stands above the next file's name.
        DocRowKind::Blank => Some(review.rows().get(review.offset().checked_sub(1)?)?.file),
        _ => Some(row.file),
    }
}

/// `line 60`, with the file before it unless that is named above the first row on screen.
pub(super) fn status(app: &App) -> Line<'static> {
    let review = app.review();
    let (Some(number), Some(file)) = (review.line_number(), review.current_file()) else {
        return Line::default();
    };
    let quiet = app.shades().ink(Ink::Quiet);
    let line = if first_file(app) == Some(file) {
        format!("line {number}")
    } else {
        let (name, _) = split_path(&review.file(file).path);
        format!("{name} line {number}")
    };

    Line::from(Span::styled(line, quiet))
}

/// How a file is named over its lines, as much of it as there is room for.
#[derive(Debug, Default)]
struct FileLabel {
    name: String,
    /// Empty without room for it.
    folder: String,
    /// What the branch did to it.
    change: String,
    /// `viewed`, `closed`, or nothing.
    state: &'static str,
    /// `3 of 12`; empty for a file that changed no more, or without room for it.
    place: String,
}

impl FileLabel {
    fn fit(app: &App, index: usize, room: usize) -> Self {
        let review = app.review();
        let (name, folder) = split_path(&review.file(index).path);
        let change = change_words(review, index, app.glyphs());
        let state = if review.is_viewed(index) {
            "viewed"
        } else if review.is_file_open(index) {
            ""
        } else {
            "closed"
        };
        let total = review.files().len();
        let places = if review.is_changed(index) {
            [
                format!("{} of {total}", index + 1),
                format!("{}/{total}", index + 1),
            ]
        } else {
            [String::new(), String::new()]
        };
        let [long, short] = places;

        let whole = Self {
            name,
            folder,
            change,
            state,
            place: long,
        };
        let without_folder = |place: String| Self {
            name: whole.name.clone(),
            change: whole.change.clone(),
            place,
            ..Self::default()
        };
        let forms = [
            Self {
                folder: String::new(),
                name: whole.name.clone(),
                change: whole.change.clone(),
                state,
                place: whole.place.clone(),
            },
            without_folder(short),
            without_folder(String::new()),
            Self {
                name: cut_end(&whole.name, room, app.glyphs().ellipsis),
                ..Self::default()
            },
        ];

        [whole]
            .into_iter()
            .chain(forms)
            .find(|form| form.width() <= room)
            .unwrap_or_default()
    }

    fn width(&self) -> usize {
        let parts = [
            &*self.name,
            &self.folder,
            &self.change,
            self.state,
            &self.place,
        ];
        let shown = parts.iter().filter(|part| !part.is_empty());

        shown
            .map(|part| cells(part) + GAP)
            .sum::<usize>()
            .saturating_sub(GAP)
    }

    /// Everything but its place, which goes at the row's right end.
    fn start(&self, name: Style, quiet: Style) -> Line<'static> {
        let mut line = Line::from(Span::styled(self.name.clone(), name));
        for part in [&*self.folder, &self.change, self.state] {
            if !part.is_empty() {
                line.push_span(Span::styled(format!("  {part}"), quiet));
            }
        }

        line
    }
}

/// Draws the rows of the diff in `body` from its first shown, each a target, and what the keys and
/// the pointer are on.
pub(super) fn draw_rows(frame: &mut Frame, app: &mut App, body: Rect) {
    if let Some(notice) = notice(app) {
        frame.render_widget(notice, body);
        return;
    }

    app.place_target(body, Target::Review(ReviewTarget::Part(ReviewPart::Diff)));
    let review = app.review();
    let cursor = review.cursor_rows();
    let rows: Vec<(usize, DocRow)> = review
        .rows()
        .iter()
        .enumerate()
        .skip(review.offset())
        .take(usize::from(body.height))
        .map(|(index, row)| (index, row.clone()))
        .collect();
    for ((index, row), area) in rows.iter().zip(body.rows()) {
        let ground = ground_of(app, *index, &cursor);
        draw_row(frame, app, row, ground, area);
        app.place_target(area, Target::Review(ReviewTarget::Row(*index)));
    }
    ground::draw_ends(frame, app, body);
    card::draw_ends(frame, app, &rows, body);
    card::draw_buttons(frame, app, &rows, body);
    set_caret(frame, app, body);
}

fn draw_row(frame: &mut Frame, app: &App, row: &DocRow, ground: Ground, area: Rect) {
    match &row.kind {
        DocRowKind::Blank => {}
        DocRowKind::Name => {
            draw_name(frame.buffer_mut(), app, row.file, area);
            ground::lay(frame.buffer_mut(), area, &app.shades(), ground);
        }
        DocRowKind::Bare => {
            let quiet = app.shades().ink(Ink::Quiet);
            let words = why_bare(app.review(), row.file);
            frame.render_widget(Span::styled(words, quiet), area);
        }
        DocRowKind::Line(part) => {
            let line = app.review().file(row.file).patch.lines.get(part.line);
            let Some(line) = line else { return };
            let row = CodeRow {
                line: &line.text,
                part,
                gutter: app.review().gutter(),
            };
            let buf = frame.buffer_mut();
            code::draw_row(buf, area, app, &row);

            let matches = match_cells(app, &line.text, part, area);
            let matches: Vec<_> = matches.into_iter().map(|at| (at, buf[at].fg)).collect();
            ground::lay(buf, area, &app.shades(), ground);
            ground::mark_matches(buf, &app.shades(), ground, &matches);
        }
        DocRowKind::Card { card, part } => card::draw_row(frame, app, *card, part, area, ground),
    }
}

/// Why the file at `index` has no lines to show.
fn why_bare(review: &Review, index: usize) -> String {
    if !review.is_changed(index) {
        return "it reads as it did before the branch".to_owned();
    }

    match &review.file(index).change {
        Change::Renamed { from } => format!("moved from {}", printable(from.as_os_str())),
        Change::Added | Change::Untracked | Change::Deleted | Change::Modified => {
            "no lines to show".to_owned()
        }
    }
}

/// What the row at `index` lies on: the band of the `cursor`'s rows, or a fainter ground while its
/// keys are elsewhere and on the other lines that are selected.
fn ground_of(app: &App, index: usize, cursor: &Range<usize>) -> Ground {
    let review = app.review();
    let is_typing = review.editor().is_some();
    if cursor.contains(&index) && !is_typing {
        return if review.part() == ReviewPart::Diff && !app.is_palette_shown() {
            app.cursor_ground()
        } else {
            Ground::Hover
        };
    }

    if review.is_selected(index) && (is_typing || review.is_selecting()) {
        Ground::Hover
    } else {
        Ground::Plain
    }
}

/// Draws the row that names a file, on a rule that runs to its place among the files.
fn draw_name(buf: &mut Buffer, app: &App, file: usize, area: Rect) {
    let [quiet, faint] = [Ink::Quiet, Ink::Faint].map(|ink| app.shades().ink(ink));
    let label = FileLabel::fit(app, file, usize::from(area.width));
    let start = label.start(Style::new(), Style::new().fg(quiet));
    buf.set_line(area.x, area.y, &start, area.width);

    let used = start.width() + 1;
    let place_width = cells(&label.place);
    let end = usize::from(area.width).saturating_sub(place_width + usize::from(place_width > 0));
    let rule = end.saturating_sub(used);
    if rule >= LEAST_RULE {
        let rule = app.glyphs().border.horizontal_top.repeat(rule);
        buf.set_span(
            area.x + saturate(used),
            area.y,
            &Span::styled(rule, faint),
            area.width,
        );
    }
    let place = Span::styled(label.place, quiet);
    let x = area.right() - saturate(place_width).min(area.width);
    buf.set_span(x, area.y, &place, area.right() - x);
}

/// The cells of a row of code that match the search.
fn match_cells(app: &App, line: &Line<'static>, part: &Part, area: Rect) -> Vec<Position> {
    let Query::Valid(matcher) = app.review().search_prompt().query() else {
        return Vec::new();
    };
    let text = line.to_string();
    let shown = &part.text;
    let start = usize::from(app.review().gutter().code_x + part.indent);
    let column = |byte: usize| start + cells(&text[shown.start..byte]);

    matcher
        .ranges(&text)
        .map(|range| range.start.max(shown.start)..range.end.min(shown.end))
        .filter(|range| range.start < range.end)
        .flat_map(|Range { start, end }| column(start)..column(end))
        .map(|x| Position::new(area.x.saturating_add(saturate(x)), area.y))
        .filter(|at| area.contains(*at))
        .collect()
}

/// Puts the terminal's cursor in the box a comment is typed in.
fn set_caret(frame: &mut Frame, app: &App, body: Rect) {
    let review = app.review();
    let Some((row, column)) = review.caret() else {
        return;
    };
    let Some(line) = row.checked_sub(review.offset()) else {
        return;
    };
    let at = Position::new(
        (body.x + review.gutter().code_x).saturating_add(saturate(column)),
        body.y.saturating_add(saturate(line)),
    );

    if body.contains(at) && !app.is_palette_shown() {
        frame.set_cursor_position(at);
    }
}
