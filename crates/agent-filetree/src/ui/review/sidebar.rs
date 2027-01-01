//! The list of a review: its comments, then the changed files by section.

use std::ffi::OsStr;

use agent_filetree::review::{Comment, CommentKind, Remark, Stage, Suggestion};
use agent_filetree::theme::{self, Ground, Ink};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::{change_words, notice, split_path, trouble};
use crate::app::{App, Group, ReviewPart, ReviewTarget, SideRow, Standing, Target};
use crate::ui::{cells, cut_end, ground, header, printable, saturate};

/// The cells before a file's name, for its check, and before a comment's place, for its sign.
const MARK_WIDTH: usize = 2;
/// The blank cells between two parts of a row.
const GAP: usize = 2;
/// The fewest cells worth giving a folder or a comment's words.
const LEAST_WORDS: usize = 6;

/// The places of the list's parts in its column.
#[derive(Debug, Clone, Copy)]
pub(super) struct Areas {
    header: Rect,
    /// How far the review is.
    pub(super) about: Rect,
    pub(super) rows: Rect,
    pub(super) keys: Rect,
    pub(super) footer: Rect,
}

/// Splits `text` into the list's parts, with `key_rows` rows for the keys.
pub(super) fn areas(text: Rect, key_rows: u16) -> Areas {
    let air = u16::from(text.height >= super::LEAST_WITH_AIR);
    let [header, about, _, rows, keys, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(air),
        Constraint::Fill(1),
        Constraint::Length(key_rows),
        Constraint::Length(1),
    ])
    .areas(text);

    Areas {
        header,
        about,
        rows,
        keys,
        footer,
    }
}

/// Draws the project and its branch, how much of the review is done, and the rows of the list that
/// show, each a target.
pub(super) fn draw(frame: &mut Frame, app: &mut App, areas: Areas) {
    header::draw_project(frame, app, areas.header);
    draw_about(frame, app, areas.about);
    // The diff says it where that shows too.
    if !app.review().is_split()
        && let Some(notice) = notice(app)
    {
        frame.render_widget(notice, areas.rows);
    }

    app.place_target(
        areas.rows,
        Target::Review(ReviewTarget::Part(ReviewPart::Sidebar)),
    );
    let review = app.review();
    let rows: Vec<(usize, SideRow)> = review
        .sidebar_rows()
        .iter()
        .copied()
        .enumerate()
        .skip(review.sidebar_offset())
        .collect();
    let has_keys = review.part() == ReviewPart::Sidebar && !app.is_palette_shown();
    let cursor = review.sidebar_cursor();
    for ((index, row), area) in rows.into_iter().zip(areas.rows.rows()) {
        if row == SideRow::Blank {
            continue;
        }
        draw_row(frame, app, row, area);
        app.place_target(area, Target::Review(ReviewTarget::ListRow(index)));

        let ground = match index == cursor {
            true if has_keys => app.cursor_ground(),
            true => Ground::Hover,
            false if app.is_hovered(Target::Review(ReviewTarget::ListRow(index))) => Ground::Hover,
            false => Ground::Plain,
        };
        ground::lay(frame.buffer_mut(), area, &app.shades(), ground);
    }
    ground::draw_ends(frame, app, areas.rows);
}

/// Draws `4 of 12 viewed` and what the branch is compared with, or why neither can be told.
fn draw_about(frame: &mut Frame, app: &App, area: Rect) {
    let review = app.review();
    let quiet = Style::new().fg(app.shades().ink(Ink::Quiet));
    if let Standing::Failed(error) = review.standing()
        && review.current_file().is_some()
    {
        frame.render_widget(trouble(error), area);
        return;
    }
    if review.files().is_empty() {
        return;
    }

    let files = review.files().len();
    let viewed = format!("{} of {files} viewed", review.viewed_count());
    let room = usize::from(area.width).saturating_sub(cells(&viewed) + GAP);
    frame.render_widget(Span::styled(viewed, quiet), area);
    let since = match review.base_name() {
        Some(base) => format!("since {}", printable(OsStr::new(base))),
        None => "since the last commit".to_owned(),
    };
    if room >= LEAST_WORDS {
        let since = cut_end(&since, room, app.glyphs().ellipsis);
        frame.render_widget(Line::from(Span::styled(since, quiet)).right_aligned(), area);
    }
}

fn draw_row(frame: &mut Frame, app: &App, row: SideRow, area: Rect) {
    let (start, end) = match row {
        SideRow::Blank => return,
        SideRow::Heading(group) => heading(app, group, usize::from(area.width)),
        SideRow::Comment(id) => match app.review().comment(id) {
            Some(it) => comment(app, it, usize::from(area.width)),
            None => return,
        },
        SideRow::File(index) => file(app, index, usize::from(area.width)),
    };

    frame.render_widget(start, area);
    let width = saturate(end.width()).min(area.width);
    let end_area = Rect {
        x: area.right() - width,
        width,
        ..area
    };
    frame.render_widget(end, end_area);
}

/// `Code` and how many files it has.
fn heading(app: &App, group: Group, width: usize) -> (Line<'static>, Line<'static>) {
    let review = app.review();
    let (name, count, words) = match group {
        Group::Comments => {
            let count = review.comments().len();
            let words = comment_counts(review.saved_count(), count);
            ("Comments", count, words)
        }
        Group::Files(section) => {
            let files = review.files().iter();
            let count = files.filter(|file| file.section == section).count();
            (section.name(), count, count.to_string())
        }
    };
    let closed = if review.is_group_open(group) {
        ""
    } else {
        ", closed"
    };

    let room = width.saturating_sub(cells(name) + GAP);
    let facts = [format!("{words}{closed}"), format!("{count}{closed}")]
        .into_iter()
        .find(|facts| cells(facts) <= room)
        .unwrap_or_default();

    (
        Line::from(Span::styled(name, Modifier::BOLD)),
        Line::from(Span::styled(facts, app.shades().ink(Ink::Quiet))),
    )
}

/// `3`, `1 draft`, or `2 saved, 1 draft`.
fn comment_counts(saved: usize, count: usize) -> String {
    let drafts = match count - saved {
        0 => return count.to_string(),
        1 => "1 draft".to_owned(),
        drafts => format!("{drafts} drafts"),
    };
    if saved == 0 {
        return drafts;
    }

    format!("{saved} saved, {drafts}")
}

/// `sessions.rs:52  Keep the lock out of…`, with a word for a draft or lines that are gone.
fn comment(app: &App, comment: &Comment, width: usize) -> (Line<'static>, Line<'static>) {
    let glyphs = app.glyphs();
    let quiet = Style::new().fg(app.shades().ink(Ink::Quiet));
    let is_outdated = comment.anchor.as_ref().is_some_and(|it| it.is_outdated);
    let (sign, state) = match comment.stage {
        Stage::Draft => (glyphs.draft, "draft"),
        Stage::Saved if is_outdated => (glyphs.comment, "outdated"),
        Stage::Saved => (glyphs.comment, ""),
    };

    let (name, _) = split_path(&comment.path);
    let place = match comment.anchor.as_ref().map(|anchor| anchor.numbers().0) {
        Some(number) => format!("{name}:{number}"),
        None => name,
    };
    let room = width.saturating_sub(MARK_WIDTH);
    let place = cut_end(&place, room, glyphs.ellipsis);
    let after_place = room.saturating_sub(cells(&place) + GAP);
    let state = if cells(state) <= after_place {
        state
    } else {
        ""
    };
    let words_room = after_place.saturating_sub(match cells(state) {
        0 => 0,
        width => width + GAP,
    });

    let mut start = Line::from(vec![
        Span::styled(format!("{sign} "), quiet),
        Span::raw(place),
    ]);
    if words_room >= LEAST_WORDS {
        let words = cut_end(&comment_words(comment), words_room, glyphs.ellipsis);
        start.push_span(Span::styled(format!("  {words}"), quiet));
    }

    (start, Line::from(Span::styled(state, quiet)))
}

/// The start of what `comment` says, or else of the code it suggests, after its type unless that is
/// the one every comment starts with.
fn comment_words(comment: &Comment) -> String {
    let first_line = |text: &str| {
        let line = text.lines().next().unwrap_or_default();
        printable(OsStr::new(line.trim()))
    };
    let Remark {
        kind,
        body,
        suggestion,
    } = &comment.remark;
    let words = match suggestion {
        Some(Suggestion::Delete) if body.is_empty() => "suggests no lines".to_owned(),
        Some(Suggestion::Replace(code)) if body.is_empty() => {
            format!("suggests {}", first_line(code))
        }
        _ => first_line(body),
    };

    if *kind == CommentKind::default() {
        words
    } else {
        format!("{}: {words}", kind.name())
    }
}

/// `✓ app.rs src` and, at the row's end, how many comments it has and what the branch did to it.
fn file(app: &App, index: usize, width: usize) -> (Line<'static>, Line<'static>) {
    let review = app.review();
    let glyphs = app.glyphs();
    let shades = app.shades();
    let [quiet, dim] = [Ink::Quiet, Ink::Dim].map(|ink| Style::new().fg(shades.ink(ink)));
    let is_viewed = review.is_viewed(index);
    let path = &review.file(index).path;
    let (name, folder) = split_path(path);

    let comments = review.comments().iter();
    let count = comments.filter(|comment| comment.path == *path).count();
    let count = (count > 0).then(|| {
        let sign = Span::styled(format!("{} {count}", glyphs.comment), quiet);
        Line::from(sign)
    });
    let change = change_words(review, index, glyphs);
    let change = Span::styled(change, if is_viewed { dim } else { quiet });
    let updated = review
        .is_changed_since_viewed(index)
        .then(|| Line::from(Span::styled("updated", theme::WARNING)));

    // The most useful first: each goes left of the last, or is left out without room for it.
    let room = width.saturating_sub(MARK_WIDTH + cells(&name) + GAP);
    let mut end = Line::default();
    for part in [Some(Line::from(change)), count, updated]
        .into_iter()
        .flatten()
    {
        let gap = if end.spans.is_empty() { 0 } else { GAP };
        if end.width() + gap + part.width() <= room {
            let gap = Line::from(" ".repeat(gap));
            let parts = [part, gap, end].into_iter().flat_map(|line| line.spans);
            end = Line::from_iter(parts.filter(|span| !span.content.is_empty()));
        }
    }

    let check = if is_viewed { glyphs.check } else { "" };
    let name_room = width.saturating_sub(MARK_WIDTH);
    let name = cut_end(&name, name_room, glyphs.ellipsis);
    let after_name = name_room.saturating_sub(cells(&name) + 1 + end.width() + GAP);
    let mut start = Line::from(vec![
        Span::styled(format!("{check:<MARK_WIDTH$}"), quiet),
        Span::styled(name, if is_viewed { dim } else { Style::new() }),
    ]);
    if after_name >= LEAST_WORDS || cells(&folder) <= after_name {
        let folder = crate::ui::jump::fit(&folder, after_name, glyphs.ellipsis);
        start.push_span(Span::styled(format!(" {folder}"), dim));
    }

    (start, end)
}
