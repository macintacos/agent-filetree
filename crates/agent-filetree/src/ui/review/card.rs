//! A comment between the lines of a review's diff, or the box one is typed in: a ground of its own
//! that starts where the code does.

use agent_filetree::preview::LineKind;
use agent_filetree::review::{CommentKind, Stage};
use agent_filetree::theme::{self, Ground, Ink};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use super::lines_words;
use crate::app::{
    App, Card, CardPart, DocRow, DocRowKind, Editor, EditorKey, ReviewTarget, Target,
};
use crate::ui::{cells, code, ground, saturate};

/// The blank cells between two of the box's keys.
const GAP: u16 = 3;
/// The blank cells between two of the types a comment can have.
const KIND_GAP: u16 = 2;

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
        (Card::Comment(id), CardPart::Title) => title(app, id, area.width),
        (_, CardPart::Words(_) | CardPart::Code(_)) => {
            Line::raw(app.review().card_row(card, part).unwrap_or_default())
        }
        (_, CardPart::Suggests) => {
            let words = match app.review().code(card) {
                Some(_) => "suggests",
                None => "suggests no lines here",
            };
            Line::styled(words, quiet)
        }
        // They are targets too, so they are drawn once every row is placed.
        (_, CardPart::Kinds | CardPart::Keys) => Line::default(),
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
    if matches!(part, CardPart::Code(_)) {
        code::lay_kind(frame.buffer_mut(), area, &shades, LineKind::Added, ground);
    }
}

/// `󰍩 Issue on line 52`, and what else there is to know before reading it; without the lines, which it
/// stands under, when `width` has no room for them.
fn title(app: &App, id: u64, width: u16) -> Line<'static> {
    let Some(comment) = app.review().comment(id) else {
        return Line::default();
    };
    let quiet = Style::new().fg(app.shades().ink(Ink::Quiet));
    let glyphs = app.glyphs();
    let sign = match comment.stage {
        Stage::Draft => glyphs.draft,
        Stage::Saved => glyphs.comment,
    };
    let anchor = comment.anchor.as_ref();
    let kind = comment.remark.kind.name();
    let draft = (comment.stage == Stage::Draft).then_some("draft");
    let is_outdated = anchor.is_some_and(|anchor| anchor.is_outdated);
    let titled = |about: &str, outdated| {
        let outdated = is_outdated.then_some(outdated);
        let words: Vec<_> = [Some(about), draft, outdated]
            .into_iter()
            .flatten()
            .collect();
        format!("{sign} {}", words.join(&format!(" {} ", glyphs.separator)))
    };

    let whole = titled(
        &format!("{kind} on {}", lines_words(anchor)),
        "these lines have changed",
    );
    let words = if cells(&whole) <= usize::from(width) {
        whole
    } else {
        titled(kind, "outdated")
    };

    Line::from(Span::styled(words, quiet))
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

/// Draws the types and the keys of the box a comment is typed in, each that does something a target.
pub(super) fn draw_buttons(frame: &mut Frame, app: &mut App, rows: &[(usize, DocRow)], body: Rect) {
    for ((_, row), area) in rows.iter().zip(body.rows()) {
        let DocRowKind::Card { part, .. } = &row.kind else {
            continue;
        };
        let area = text_area(app, area);
        let (buttons, gap) = match part {
            CardPart::Kinds => (kinds(app, area.width), KIND_GAP),
            CardPart::Keys => (editor_keys(app, area.width), GAP),
            CardPart::Title | CardPart::Words(_) | CardPart::Suggests | CardPart::Code(_) => {
                continue;
            }
        };

        let mut x = area.x;
        for (key, line) in buttons {
            let width = saturate(line.width()).min(area.right().saturating_sub(x));
            draw_button(frame, app, Rect { x, width, ..area }, (key, line));
            x = x.saturating_add(width + gap);
        }
    }
}

/// Draws `line` in `cells`, a target for its key when it has one.
fn draw_button(frame: &mut Frame, app: &mut App, cells: Rect, (key, line): Button) {
    // On the card's own ground, which a widget would clear.
    let buf = frame.buffer_mut();
    for (at, grapheme) in cells
        .positions()
        .zip(line.styled_graphemes(Style::default()))
    {
        buf[at]
            .set_symbol(grapheme.symbol)
            .set_style(Style::new().add_modifier(grapheme.style.add_modifier))
            .set_fg(grapheme.style.fg.unwrap_or_default());
    }
    let Some(key) = key else { return };

    let target = Target::Review(ReviewTarget::Editor(key));
    let button = ground::raise_control_to(frame, app, cells, Ground::Menu);
    app.place_target(button, target);
    if app.is_hovered(target) {
        ground::light_button(frame.buffer_mut(), button, &app.shades());
    }
}

/// What a press on it does, if anything, and its words.
type Button = (Option<EditorKey>, Line<'static>);

/// A key's `label` and what it does; the words alone where there are no keys to press.
fn key_words(app: &App, label: &'static str, words: &'static str) -> Line<'static> {
    if app.is_on_touchscreen() {
        return Line::raw(words);
    }

    Line::from(vec![
        Span::styled(label, theme::HELP_KEY),
        Span::raw(" "),
        Span::styled(words, app.shades().ink(Ink::Quiet)),
    ])
}

/// The cells `buttons` take with `gap` between them.
fn width_of(buttons: &[Button], gap: u16) -> u16 {
    let widths = buttons.iter().map(|(_, line)| saturate(line.width()) + gap);
    widths.sum::<u16>().saturating_sub(gap)
}

/// Every type a comment can have, the one it has in bold, and the key that takes the next; that one
/// alone in a box too narrow for them, where a press takes the next.
fn kinds(app: &App, width: u16) -> Vec<Button> {
    let Some(editor) = app.review().editor() else {
        return Vec::new();
    };
    let quiet = Style::new().fg(app.shades().ink(Ink::Quiet));
    let on = Style::new().add_modifier(Modifier::BOLD);
    // Not the one a comment starts with, so it takes the accent too.
    let picked = on.patch(theme::OPTION_ON);

    let kind = editor.kind();
    let button = |it: CommentKind| {
        let style = if it != kind {
            quiet
        } else if it == CommentKind::default() {
            on
        } else {
            picked
        };
        let key = (it != kind).then_some(EditorKey::Kind(it));
        (key, Line::from(Span::styled(it.name(), style)))
    };
    let next = Some(EditorKey::Kind(kind.next()));
    // A tab indents the code.
    let label = if editor.is_in_suggestion() {
        "shift-tab"
    } else {
        "tab"
    };
    let next_button = (!app.is_on_touchscreen()).then(|| (next, key_words(app, label, "type")));

    let all: Vec<_> = CommentKind::ALL
        .into_iter()
        .map(button)
        .chain(next_button.clone())
        .collect();
    if width_of(&all, KIND_GAP) <= width {
        return all;
    }

    let (_, words) = button(kind);
    [(next, words)].into_iter().chain(next_button).collect()
}

/// The keys that act on the whole box, in the longest words that fit `width`.
fn editor_keys(app: &App, width: u16) -> Vec<Button> {
    let can_suggest = app.review().editor().is_some_and(Editor::can_suggest);
    let keys = |suggest: Option<&'static str>, leave| {
        let suggest = suggest.filter(|_| can_suggest);
        [
            Some((Some(EditorKey::Save), key_words(app, "^s", "save"))),
            suggest.map(|words| (Some(EditorKey::Suggest), key_words(app, "^g", words))),
            Some((Some(EditorKey::Leave), key_words(app, "esc", leave))),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
    };

    [
        keys(Some("suggest code"), "keep as a draft"),
        keys(Some("code"), "draft"),
    ]
    .into_iter()
    .find(|keys| width_of(keys, GAP) <= width)
    .unwrap_or_else(|| keys(None, "draft"))
}
