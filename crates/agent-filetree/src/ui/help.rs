//! The `?` palette's rows: each key action's keys and what it does, its group at the right.

use agent_filetree::theme;
use ratatui::text::{Line, Span};

use crate::app::{App, Entry, Help};
use crate::ui::palette::{Palette, Row};
use crate::ui::search::PromptLine;

/// Fills the keys column of an action with no keys.
const UNBOUND: &str = "unbound";

/// The `?` palette, showing up to `rows` of the matching entries from `help`'s offset on. The keys
/// column fits every entry, so filtering never shifts it.
pub(super) fn palette<'a>(app: &'a App, help: &'a Help, rows: usize) -> Palette<'a> {
    let key_width = help
        .entries()
        .iter()
        .map(|entry| entry.keys.chars().count())
        .chain([UNBOUND.len()])
        .max()
        .unwrap_or_default();

    let rows: Vec<Row> = help
        .matching()
        .skip(help.offset())
        .take(rows)
        .map(|entry| {
            let mut row = row(entry, key_width);
            if !app.can_run(entry.action) {
                for span in &mut row.line.spans {
                    span.style = theme::MUTED;
                }
            }
            row
        })
        .collect();

    Palette {
        filter: PromptLine {
            sigil: "/",
            prompt: help.filter(),
            status: Vec::new(),
        },
        notice: rows
            .is_empty()
            .then(|| Line::styled("no matches", theme::MUTED)),
        cursor: help.cursor().checked_sub(help.offset()),
        rows,
        shades: app.shades(),
        cursor_ground: app.cursor_ground(),
    }
}

/// ` keys  description`, the keys padded to `key_width`.
fn row(entry: &Entry, key_width: usize) -> Row {
    let (keys, key_style) = if entry.keys.is_empty() {
        (UNBOUND, theme::MUTED)
    } else {
        (entry.keys.as_str(), theme::HELP_KEY)
    };

    Row {
        line: Line::from(vec![
            Span::raw(" "),
            Span::styled(format!("{keys:<key_width$}"), key_style),
            Span::raw("  "),
            Span::raw(entry.action.description),
        ]),
        label: Span::styled(entry.action.group, theme::MUTED),
    }
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::{Backend, TestBackend};

    use super::*;
    use crate::app::actions;
    use crate::test_fs;
    use crate::ui::tests::{app_with_config, press, render_sized, typed, van_helsing_shades};

    /// Just tall enough to show every entry, with the title row, the filter and the footer.
    fn tall() -> u16 {
        u16::try_from(actions().len() + 3).unwrap()
    }

    /// The line of `terminal` that holds `text`: its row, and what it shows.
    fn line_with(terminal: &Terminal<TestBackend>, text: &str) -> (u16, String) {
        let screen = terminal.backend().to_string();
        let (y, line) = screen
            .lines()
            .enumerate()
            .find(|(_, line)| line.contains(text))
            .unwrap_or_else(|| panic!("no `{text}` line in\n{screen}"));
        (u16::try_from(y).unwrap(), line.trim_matches('"').to_owned())
    }

    #[test]
    fn draws_the_palette_at_each_width() {
        for width in [48, 84] {
            for (state, keys, height) in [
                ("unfiltered", "?", tall()),
                ("filtered", "?/fold", 12),
                ("no_matches", "?/zzz", 12),
            ] {
                let terminal = render_sized(&mut typed(keys), width, height);
                insta::assert_snapshot!(format!("{state}_at_{width}"), terminal.backend());
            }

            let mut app = typed("?");
            render_sized(&mut app, width, 12);
            press(&mut app, "<C-d><C-d>");
            let terminal = render_sized(&mut app, width, 12);
            insta::assert_snapshot!(format!("scrolled_at_{width}"), terminal.backend());
        }
    }

    #[test]
    fn marks_the_cursor_row_and_keys_that_cannot_run() {
        let terminal = render_sized(&mut typed("?j"), 84, tall());
        let buffer = terminal.backend().buffer();
        let reversed_cells = |y| {
            (0..84)
                .filter(|&x| buffer[(x, y)].modifier == theme::CURSOR_ROW.add_modifier)
                .count()
        };

        let (cursor_row, _) = line_with(&terminal, "move up");
        assert_eq!(
            (reversed_cells(cursor_row - 1), reversed_cells(cursor_row)),
            (0, 84)
        );

        let (regex_row, line) = line_with(&terminal, "toggle regex");
        let description_x = u16::try_from(line.find("in / and").unwrap()).unwrap();
        let colour = |x, y| Some(buffer[(x, y)].fg);
        assert_eq!(colour(1, regex_row), theme::MUTED.fg);
        assert_eq!(colour(description_x, regex_row), theme::MUTED.fg);
        let (next_match_row, _) = line_with(&terminal, "next match");
        assert_eq!(colour(1, next_match_row), theme::HELP_KEY.fg);
    }

    #[test]
    fn the_palette_cursor_is_bold_on_the_band() {
        let mut app = typed("?j");
        app.set_shades(van_helsing_shades());

        let terminal = render_sized(&mut app, 60, 6);

        insta::assert_debug_snapshot!(terminal.backend().buffer());
    }

    #[test]
    fn group_names_drop_below_sixty_columns() {
        for (width, shown) in [(60, true), (59, false)] {
            let terminal = render_sized(&mut typed("?"), width, 12);

            let (_, line) = line_with(&terminal, "move down");

            assert_eq!(line.ends_with("  Move"), shown, "{width}: {line}");
        }
    }

    #[test]
    fn a_long_description_gives_way_to_its_group() {
        let terminal = render_sized(&mut typed("?"), 60, tall());

        let (_, line) = line_with(&terminal, "switch the preview between");

        let cut = line.strip_suffix("  Preview").unwrap();
        assert!(!cut.ends_with(' '), "{line}");
        assert!(!cut.contains("the file"), "{line}");
    }

    #[test]
    fn the_terminal_cursor_sits_in_the_focused_filter() {
        let mut terminal = render_sized(&mut typed("?/ab"), 60, 12);

        let cursor = terminal.backend_mut().get_cursor_position().unwrap();

        // Under the title row; the fixture is in no repo, so there is no branch row.
        assert_eq!((cursor.x, cursor.y), (3, 1));
    }

    #[test]
    fn a_pane_too_short_for_the_list_still_draws() {
        for height in 1..=4 {
            render_sized(&mut typed("?"), 60, height);
        }
    }

    #[test]
    fn the_text_glyph_set_draws_the_palette_in_ascii() {
        let terminal = render_sized(&mut typed("?"), 84, tall());

        let text = terminal.backend().to_string();
        assert!(text.contains("move down") && text.is_ascii(), "{text}");
    }

    #[test]
    fn a_remapped_key_shows_in_the_palette() {
        let mut app = palette_with_down_on(r#"["<C-n>"]"#);

        assert_eq!(keys_of_down(&mut app), "<C-n>");
    }

    #[test]
    fn an_unbound_action_is_listed_as_unbound_and_still_runs() {
        let mut app = palette_with_down_on("[]");

        assert_eq!(keys_of_down(&mut app), "unbound");

        press(&mut app, "<CR>");
        assert_eq!(app.cursor(), 1);
    }

    /// The open palette with `keys`, a TOML array, bound to `down`, its first entry.
    fn palette_with_down_on(keys: &str) -> App {
        let config = format!("[keymap]\ndown = {keys}\n");
        let mut app = app_with_config(test_fs::fixture(), &config);
        press(&mut app, "?");
        app
    }

    /// What the keys column shows for `down`.
    fn keys_of_down(app: &mut App) -> String {
        let terminal = render_sized(app, 84, 12);
        let (_, line) = line_with(&terminal, "move down");
        line.split_whitespace().next().unwrap().to_owned()
    }
}
