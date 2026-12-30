//! A comment between the lines of a review's diff, or the box one is typed in: a ground of its own
//! that starts where the code does.

use std::ffi::OsStr;

use agent_filetree::review::Stage;
use agent_filetree::theme::{self, Ground, Ink};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

use super::lines_words;
use crate::app::{App, Card, CardPart, DocRow, DocRowKind, EditorKey, ReviewTarget, Target};
use crate::ui::{cells, ground, printable, saturate};

/// The blank cells between two of the box's keys.
const GAP: u16 = 3;

/// The cells of `row` that a card takes.
fn text_area(app: &App, row: Rect) -> Rect {
    let review = app.review();
    let x = review.gutter().code_x.min(row.width);

    Rect {
        x: row.x + x,
        width: saturate(review.text_width()).min(row.width - x),
        ..row
    }
}

/// Draws one row of `card`, which has the cursor's `ground` or, at rest, one a step off the page.
pub(super) fn draw_row(
    frame: &mut Frame,
    app: &App,
    card: Card,
    part: &CardPart,
    row: Rect,
    ground: Ground,
) {
    let area = text_area(app, row);
    let shades = app.shades();
    let quiet = Style::new().fg(shades.ink(Ink::Quiet));
    let line = match (card, part) {
        (Card::Editor, CardPart::Title) => editor_title(app, area.width),
        (Card::Comment(id), CardPart::Title) => title(app, id, quiet),
        (_, CardPart::Text(range)) => {
            let text = text_of(app, card).and_then(|text| text.get(range.clone()));
            Line::raw(printable(OsStr::new(text.unwrap_or_default())))
        }
        // They are targets too, so they are drawn once every row is placed.
        (_, CardPart::Keys) => Line::default(),
    };
    frame.render_widget(line, area);

    let ground = match (card, ground) {
        (Card::Editor, _) => Ground::Open,
        (Card::Comment(_), Ground::Plain) => Ground::Hover,
        (Card::Comment(_), ground) => ground,
    };
    // With no ground to stand on, its sign and its indent set it apart; an underline would not.
    if shades.on(Ground::Plain, Color::Reset).is_some() || ground == Ground::Band {
        ground::lay(frame.buffer_mut(), area, &shades, ground);
    }
}

/// The words in `card`.
fn text_of(app: &App, card: Card) -> Option<&str> {
    let review = app.review();

    Some(match card {
        Card::Editor => review.editor()?.text(),
        Card::Comment(id) => &review.comment(id)?.body,
    })
}

/// `󰍩 line 52`, and what else there is to know before reading it.
fn title(app: &App, id: u64, quiet: Style) -> Line<'static> {
    let Some(comment) = app.review().comment(id) else {
        return Line::default();
    };
    let glyphs = app.glyphs();
    let sign = match comment.stage {
        Stage::Draft => glyphs.draft,
        Stage::Saved => glyphs.comment,
    };
    let anchor = comment.anchor.as_ref();
    let mut words = vec![lines_words(anchor)];
    if comment.stage == Stage::Draft {
        words.push("draft".to_owned());
    }
    if anchor.is_some_and(|anchor| anchor.is_outdated) {
        words.push("these lines have changed".to_owned());
    }
    let words = words.join(&format!(" {} ", glyphs.separator));

    Line::from(Span::styled(format!("{sign} {words}"), quiet))
}

/// `Comment on lines 58 to 60`, or as much of it as `width` has room for.
fn editor_title(app: &App, width: u16) -> Line<'static> {
    let Some(editor) = app.review().editor() else {
        return Line::default();
    };
    let does = if editor.is_new() {
        "Comment"
    } else {
        "Edit the comment"
    };
    let whole = format!("{does} on {}", lines_words(editor.anchor()));
    let words = if cells(&whole) <= usize::from(width) {
        whole
    } else {
        does.to_owned()
    };

    Line::from(Span::styled(words, theme::ACTIVE_BORDER))
}

/// Ends the ground of each card among `rows`, drawn in `body`, and rounds it.
pub(super) fn draw_ends(frame: &mut Frame, app: &mut App, rows: &[(usize, DocRow)], body: Rect) {
    let cards: Vec<(Card, Rect)> = rows
        .iter()
        .zip(body.rows())
        .filter_map(|((_, row), area)| match row.kind {
            DocRowKind::Card { card, .. } => Some((card, text_area(app, area))),
            _ => None,
        })
        .collect();

    for card_rows in cards.chunk_by(|(card, _), (next, _)| card == next) {
        let height = saturate(card_rows.len());
        ground::draw_ends(
            frame,
            app,
            Rect {
                height,
                ..card_rows[0].1
            },
        );
    }
}

/// Draws the keys of the box a comment is typed in, each a target.
pub(super) fn draw_keys(frame: &mut Frame, app: &mut App, rows: &[(usize, DocRow)], body: Rect) {
    let is_keys = |row: &DocRow| {
        matches!(
            row.kind,
            DocRowKind::Card {
                part: CardPart::Keys,
                ..
            }
        )
    };
    let mut placed_rows = rows.iter().zip(body.rows());
    let Some((_, row)) = placed_rows.find(|((_, row), _)| is_keys(row)) else {
        return;
    };

    let area = text_area(app, row);
    let mut x = area.x;
    for (key, line) in editor_keys(app, area.width) {
        let width = saturate(line.width()).min(area.right().saturating_sub(x));
        let cells = Rect { x, width, ..area };
        // On the card's own ground, which a widget would clear.
        let buf = frame.buffer_mut();
        for (at, grapheme) in cells
            .positions()
            .zip(line.styled_graphemes(Style::default()))
        {
            buf[at]
                .set_symbol(grapheme.symbol)
                .set_fg(grapheme.style.fg.unwrap_or_default());
        }

        let target = Target::Review(ReviewTarget::Editor(key));
        let button = ground::raise_control_to(frame, app, cells, Ground::Menu);
        app.place_target(button, target);
        if app.is_hovered(target) {
            ground::light_button(frame.buffer_mut(), button, &app.shades());
        }
        x = x.saturating_add(width + GAP);
    }
}

/// The keys that end typing and what they do, in the longest words that fit `width`; the words
/// alone where there are no keys to press.
fn editor_keys(app: &App, width: u16) -> [(EditorKey, Line<'static>); 2] {
    let quiet = app.shades().ink(Ink::Quiet);
    let hint = |label, words: &'static str| {
        if app.is_on_touchscreen() {
            return Line::raw(words);
        }
        Line::from(vec![
            Span::styled(label, theme::HELP_KEY),
            Span::raw(" "),
            Span::styled(words, quiet),
        ])
    };

    let save = hint("^s", "save");
    let long = hint("esc", "keep as a draft");
    let has_room = save.width() + usize::from(GAP) + long.width() <= usize::from(width);
    let leave = if has_room { long } else { hint("esc", "draft") };

    [(EditorKey::Save, save), (EditorKey::Leave, leave)]
}
