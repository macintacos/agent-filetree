//! Keys and what they do, side by side: above the footer, in a peek and under a look. A click on one
//! runs it. A touchscreen, which has no keys to press, gets the words alone as buttons.

use agent_filetree::keymap::Action;
use agent_filetree::theme::{self, Ink};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};

use super::{ground, saturate};
use crate::app::{App, Hint, Target};

/// The blank cells between two hints.
const GAP: u16 = 2;
/// The blank cells between two buttons, whose grounds take one each.
const BUTTON_GAP: u16 = 3;
/// How many hints take short words before one of them is left out.
const MAIN: usize = 4;
/// The fewest rows a pane has for a row of keys.
const LEAST_WITH_KEYS: u16 = 16;

/// The rows the keys above the footer take in a pane `height` rows tall.
pub(super) fn rows(app: &App, height: u16) -> u16 {
    u16::from(app.is_key_hint_shown() && height >= LEAST_WITH_KEYS)
}

/// Draws as many of `hints` as fit `row`, in order, and places a target on each.
pub(super) fn draw(frame: &mut Frame, app: &mut App, row: Rect, hints: &[Hint]) {
    let gap = gap(app);
    let mut x = row.x;
    for (hint, line) in fit(app, hints, row.width) {
        let width = saturate(line.width());
        let cells = Rect { x, width, ..row };
        frame.render_widget(line, cells);
        let button = ground::raise_control(frame, app, cells);
        app.place_target(button, Target::Key(hint.action));
        x += width + gap;
    }
}

fn gap(app: &App) -> u16 {
    if app.is_on_touchscreen() {
        BUTTON_GAP
    } else {
        GAP
    }
}

/// The hints that fit `room` cells: the most of them that do in full, but the first [`MAIN`] in
/// short words before one of those is left out.
pub(super) fn fit(app: &App, hints: &[Hint], room: u16) -> Vec<(Hint, Line<'static>)> {
    let lines = |words: fn(&Hint) -> &'static str| -> Vec<(Hint, Line<'static>)> {
        hints
            .iter()
            .filter_map(|hint| Some((*hint, line(app, hint, words(hint))?)))
            .collect()
    };
    let (long, short) = (lines(|hint| hint.words), lines(|hint| hint.short));
    let fits = |lines: &[(Hint, Line)]| {
        let widths = lines.iter().map(|(_, line)| saturate(line.width()));
        widths.sum::<u16>() + gap(app) * saturate(lines.len().saturating_sub(1)) <= room
    };

    for count in (1..=long.len()).rev() {
        if fits(&long[..count]) {
            return long[..count].to_vec();
        }
        if count <= MAIN && fits(&short[..count]) {
            return short[..count].to_vec();
        }
    }

    Vec::new()
}

/// The key of the hint's action, then `words`; `None` with none to show for it. On a touchscreen,
/// the words alone.
pub(super) fn line(app: &App, hint: &Hint, words: &'static str) -> Option<Line<'static>> {
    if app.is_on_touchscreen() {
        return Some(Line::raw(words));
    }

    Some(Line::from(vec![
        key(app, hint.action)?,
        Span::styled(format!(" {words}"), app.shades().ink(Ink::Quiet)),
    ]))
}

/// The key of `action`; `None` with none to show for it.
pub(super) fn key(app: &App, action: &Action) -> Option<Span<'static>> {
    let key = app.key_for(action)?;

    Some(Span::styled(key.label(app.glyphs().enter), theme::HELP_KEY))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::look::tests::place_in_rex;
    use crate::test_fs;
    use crate::ui::tests::{app_with_an_edit, app_with_config, click_at, render_sized, row_text};

    /// The row above the footer in a pane `width` by `height`.
    fn keys_row(app: &mut App, width: u16, height: u16) -> String {
        let terminal = render_sized(app, width, height);
        row_text(&terminal, height - 2).trim_end().to_owned()
    }

    #[test]
    fn a_narrower_pane_shortens_the_words_and_then_leaves_out_the_last_hints() {
        for (width, expected) in [
            (40, "l peek  enter page  e edit  w next file"),
            (34, "l peek  enter page  e edit  w next"),
            (28, "l peek  enter page  e edit"),
            (20, "l peek  enter page"),
            (8, "l peek"),
            (4, ""),
        ] {
            let mut app = app_with_an_edit("G2k");
            place_in_rex(&mut app);

            assert_eq!(keys_row(&mut app, width, 24), expected, "{width}");
        }
    }

    #[test]
    fn a_short_pane_and_one_told_to_show_no_keys_keep_their_rows() {
        for (config, height, has_keys) in [
            ("", 16, true),
            ("", 15, false),
            ("[footer]\nkey_hint = false\n", 24, false),
        ] {
            let mut app = app_with_config(test_fs::fixture(), config);

            let row = keys_row(&mut app, 34, height);

            assert_eq!(row.contains("/ find"), has_keys, "{config:?} {height}");
        }
    }

    #[test]
    fn a_click_on_a_key_runs_it() {
        let mut app = app_with_an_edit("G");
        place_in_rex(&mut app);
        assert_eq!(keys_row(&mut app, 34, 24), "l peek  enter page  e edit");

        click_at(&mut app, (9, 22), 0);

        assert!(app.is_page_covering());
    }
}
