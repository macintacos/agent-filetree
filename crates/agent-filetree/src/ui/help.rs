//! The keys sheet: the version, then each group's keys and what they do, narrow enough to show
//! whole at 28 columns.

use agent_filetree::keymap::Action;
use agent_filetree::theme::{self, Ink};
use agent_filetree::version::Version;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

use crate::app::{App, Help, SheetKey, SheetLine, SheetRow, Target};
use crate::ui::palette::Palette;
use crate::ui::saturate;
use crate::ui::search::{Part, PromptLine};

/// Stands for the keys of an action with none.
const UNBOUND: &str = "unbound";
/// The cells the keys take before the text starts further right.
const KEY_WIDTH: usize = 7;

/// The sheet, showing up to `rows` of `help`'s lines from its offset on, the last one blank in place
/// of a heading whose keys don't show.
pub(super) fn palette<'a>(app: &'a App, help: &'a Help, rows: usize) -> Palette<'a> {
    let quiet = app.shades().ink(Ink::Quiet);
    let lines: Vec<Line> = help
        .lines()
        .iter()
        .skip(help.offset())
        .take(rows)
        .enumerate()
        .map(|(row, line)| match line {
            SheetLine::Heading(_) if row + 1 == rows => Line::default(),
            line => sheet_line(app, line),
        })
        .collect();

    let below = (help.offset() + lines.len()..help.lines().len())
        .filter(|&index| help.row(index).is_some())
        .count();
    let more =
        (below > 0).then(|| Span::styled(format!("{below} more {}", app.glyphs().below), quiet));

    Palette {
        filter: PromptLine {
            sigil: "/",
            hint: Span::styled(" find a key", quiet),
            prompt: help.filter(),
            status: more.map(Part::from).into_iter().collect(),
        },
        notice: lines.is_empty().then(|| Line::styled("no matches", quiet)),
        cursor: help.cursor().checked_sub(help.offset()),
        lit: app.lit_item(help.offset()),
        lines,
        shades: app.shades(),
        cursor_ground: app.cursor_ground(),
    }
}

fn sheet_line(app: &App, line: &SheetLine) -> Line<'static> {
    match line {
        SheetLine::Blank => Line::default(),
        SheetLine::Heading(name) => Line::styled(*name, Modifier::BOLD),
        SheetLine::Version(version) => version_line(app, *version),
        SheetLine::Keys(row) => row_line(app, row),
    }
}

/// `version 0.1.0-4f2a91c`. The number is in the keys' colour, because pressing it opens the
/// commit. All of it is dim when no commit is known.
fn version_line(app: &App, version: Version) -> Line<'static> {
    let (label, number) = if version.commit.is_some() {
        (app.shades().ink(Ink::Quiet).into(), theme::HELP_KEY)
    } else {
        let dim = app.shades().ink(Ink::Dim).into();
        (dim, dim)
    };

    Line::from(vec![
        Span::styled(format!("{:<KEY_WIDTH$} ", "version"), label),
        Span::styled(version.to_string(), number),
    ])
}

/// `keys    text`, all of it dim when the keys can't run here.
fn row_line(app: &App, row: &SheetRow) -> Line<'static> {
    let labels: Vec<&str> = row.keys.iter().map(|key| key.label.as_str()).collect();
    let (keys, style) = if labels.is_empty() {
        (UNBOUND.to_owned(), app.shades().ink(Ink::Quiet).into())
    } else {
        (labels.join(" "), theme::HELP_KEY)
    };

    let line = Line::from(vec![
        Span::styled(format!("{keys:<KEY_WIDTH$} "), style),
        Span::raw(row.text),
    ]);
    if app.can_run(row.action) {
        line
    } else {
        Line::styled(line.to_string(), app.shades().ink(Ink::Dim))
    }
}

/// Places a target on each key in `area`'s rows whose keys run different actions; elsewhere the
/// row's own target runs its first.
pub(super) fn place_keys(app: &mut App, area: Rect) {
    let Some(help) = app.help() else { return };
    let targets: Vec<_> = (help.offset()..help.lines().len())
        .zip(area.rows())
        .filter_map(|(index, cells)| Some((help.row(index)?, cells)))
        .filter(|(row, _)| row.keys.iter().any(|key| key.action != row.action))
        .flat_map(|(row, cells)| key_cells(&row.keys, cells))
        .filter(|(_, action)| app.can_run(action))
        .collect();

    for (cells, action) in targets {
        app.place_target(cells, Target::Key(action));
    }
}

/// The cells each of `keys` is written in, on the line `row`.
fn key_cells(keys: &[SheetKey], row: Rect) -> Vec<(Rect, &'static Action)> {
    let mut x = row.x;
    keys.iter()
        .map(|key| {
            let width = saturate(Span::raw(&key.label).width());
            let cells = Rect { x, width, ..row }.intersection(row);
            x += width + 1;
            (cells, key.action)
        })
        .collect()
}

/// What the footer says while the sheet is open: how to run a key.
pub(super) fn footer(app: &App) -> Option<Line<'static>> {
    let text = if app.help()?.filter().is_open() {
        format!("{} runs it", app.glyphs().enter)
    } else {
        "press one to run it".to_owned()
    };

    Some(Line::styled(text, app.shades().ink(Ink::Quiet)))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use agent_filetree::launch::Launch;
    use agent_filetree::theme::GlyphSet;
    use crossterm::event::MouseEventKind;
    use ratatui::Terminal;
    use ratatui::backend::{Backend, TestBackend};

    use super::*;
    use crate::app::mouse::tests::wheel_at;
    use crate::app::touch::tests::touch_at;
    use crate::test_fs;
    use crate::ui::tests::{
        app_with_config, app_with_glyphs, click_at, move_to, press, render_pane, render_sized,
        row_text, typed, van_helsing_shades,
    };

    /// Tall enough for the whole sheet.
    const TALL: u16 = 100;

    /// The screen row of the line of `terminal` that holds `text`, and what it shows.
    #[track_caller]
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
    fn draws_the_sheet() {
        for (state, keys, width, height) in [
            ("whole_at_28", "?", 28, 82),
            ("at_34_by_41", "?", 34, 41),
            ("scrolled_at_16_rows", "?20j", 34, 16),
            ("filtered", "?/age", 34, 16),
            ("no_matches", "?/zzz", 34, 16),
        ] {
            let mut app = typed("");
            press(&mut app, keys);
            render_sized(&mut app, width, height);
            let terminal = render_sized(&mut app, width, height);
            insta::assert_snapshot!(state, terminal.backend());
        }
    }

    #[test]
    fn every_line_shows_whole_at_28_columns() {
        let lines = |width| {
            let terminal = render_pane(&mut typed("?"), width, TALL);
            let screen = terminal.backend().to_string();
            screen
                .lines()
                .skip(2)
                .map(|line| line.trim_matches('"').trim().to_owned())
                .take_while(|line| !line.starts_with('?'))
                .collect::<Vec<_>>()
        };

        assert_eq!(lines(28), lines(84));
    }

    #[test]
    fn a_heading_never_ends_the_sheet() {
        for height in 8..60 {
            let mut app = typed("?");

            let terminal = render_sized(&mut app, 34, height);

            let last = row_text(&terminal, height - 2);
            let lines = app.help().unwrap().lines();
            let is_heading = lines
                .iter()
                .any(|line| matches!(line, SheetLine::Heading(name) if *name == last.trim()));
            assert!(!is_heading, "{height}: {last}");
        }
    }

    #[test]
    fn keys_that_cannot_run_here_are_dim() {
        let mut app = typed("?");
        app.set_shades(&van_helsing_shades());
        let dim = app.shades().ink(Ink::Dim);

        let terminal = render_sized(&mut app, 34, TALL);

        let buffer = terminal.backend().buffer();
        for (text, is_dim) in [("regex, one folder", true), ("between matches", false)] {
            let (y, line) = line_with(&terminal, text);
            let text_x = u16::try_from(line.find(text).unwrap()).unwrap();
            for x in [0, text_x] {
                assert_eq!(buffer[(x, y)].fg == dim, is_dim, "{text} at {x}");
            }
        }
    }

    #[test]
    fn the_cursors_row_is_bold_on_the_band() {
        let mut app = typed("?j");
        app.set_shades(&van_helsing_shades());

        let terminal = render_sized(&mut app, 34, 8);

        insta::assert_debug_snapshot!(terminal.backend().buffer());
    }

    #[test]
    fn the_pointer_lights_the_row_or_the_key_under_it_and_a_click_runs_it() {
        for (text, x, lit, action) in [
            ("give to the agent", 20, 0..34, "a"),
            ("down, up", 0, 0..1, "j"),
            ("down, up", 2, 2..3, "k"),
            ("down, up", 20, 0..34, "j"),
        ] {
            let mut app = typed("j?G");
            app.set_shades(&van_helsing_shades());
            let (y, _) = line_with(&render_sized(&mut app, 34, TALL), text);

            move_to(&mut app, (x, y));
            let terminal = render_sized(&mut app, 34, TALL);
            let buffer = terminal.backend().buffer();
            let plain = buffer[(0, y + 1)].bg;
            let cells: Vec<u16> = (0..34).filter(|&x| buffer[(x, y)].bg != plain).collect();
            assert_eq!(cells, Vec::from_iter(lit), "{text} at {x}");

            click_at(&mut app, (x, y), 0);
            assert!(!app.is_help_open(), "{text} at {x}");
            let expected = typed(&format!("j{action}"));
            assert_eq!(app.cursor(), expected.cursor(), "{text} at {x}");
        }
    }

    #[test]
    fn a_click_or_a_tap_on_the_version_opens_its_commit() {
        for press_at in [click_at, touch_at] {
            let mut app = typed("?");
            let (y, _) = line_with(&render_sized(&mut app, 34, 41), "0.1.0-4f2a91c");

            press_at(&mut app, (10, y), 0);
            app.finish_tap(
                test_fs::now() + Duration::from_secs(1),
                &test_fs::fixture_fs(),
            );

            let url = test_fs::VERSION.commit_url().unwrap();
            assert_eq!(app.take_launch(), Some(Launch::Link { url }));
        }
    }

    #[test]
    fn a_key_that_cannot_run_here_ignores_the_pointer() {
        let mut app = typed("?");
        let (y, _) = line_with(&render_sized(&mut app, 34, TALL), "regex, one folder");

        for x in [0, 20] {
            click_at(&mut app, (x, y), 0);
            assert!(app.is_help_open(), "{x}");
            assert_eq!((app.lit_key(), app.lit_item(0)), (None, None), "{x}");
        }
    }

    #[test]
    fn the_wheel_scrolls_the_sheet_and_leaves_its_cursor() {
        let mut app = typed("?");
        render_sized(&mut app, 34, 16);

        for _ in 0..3 {
            wheel_at(&mut app, (5, 5), MouseEventKind::ScrollDown);
        }
        render_sized(&mut app, 34, 16);
        let help = app.help().unwrap();
        assert_eq!((help.cursor(), help.offset()), (2, 3));

        press(&mut app, "j");
        let help = app.help().unwrap();
        assert_eq!((help.cursor(), help.offset()), (3, 3));
    }

    #[test]
    fn a_double_click_or_tap_on_a_key_leaves_the_tree_the_sheet_covered_alone() {
        for press_at in [click_at, touch_at] {
            // On an open folder, which a tap anywhere on the tree closes.
            let mut app = typed("j?");
            let sheet = render_sized(&mut app, 34, 24);
            let row = (0..24)
                .find(|&y| row_text(&sheet, y).starts_with("P "))
                .unwrap();
            let rows = app.rows().len();

            for millis in [0, 200] {
                press_at(&mut app, (1, row), millis);
                render_sized(&mut app, 34, 24);
            }
            app.finish_tap(
                test_fs::now() + Duration::from_secs(1),
                &test_fs::fixture_fs(),
            );

            assert!(app.keeps_peek() && !app.is_help_open());
            assert_eq!((app.cursor(), app.rows().len()), (1, rows));
        }
    }

    #[test]
    fn the_footer_says_how_to_run_a_key_in_place_of_the_counts() {
        let mut app = typed("vjv?");
        for (keys, expected) in [
            ("j", "?     press one to run it  ^"),
            ("/", "?           enter runs it  ^"),
        ] {
            press(&mut app, keys);

            let terminal = render_sized(&mut app, 28, 12);

            assert_eq!(row_text(&terminal, 11), expected, "after {keys}");
        }
    }

    #[test]
    fn the_terminal_cursor_sits_in_the_focused_filter() {
        let mut terminal = render_sized(&mut typed("?/ab"), 60, 12);

        let cursor = terminal.backend_mut().get_cursor_position().unwrap();

        // Under the header, in a pane too short for the blank row after it.
        assert_eq!((cursor.x, cursor.y), (3, 1));
    }

    #[test]
    fn a_pane_too_small_for_the_list_still_draws() {
        for (width, height) in [(1, 1), (1, 20), (60, 1), (60, 2), (60, 3), (60, 4)] {
            for keys in ["?", "?/a"] {
                render_sized(&mut typed(keys), width, height);
            }
        }
    }

    #[test]
    fn the_text_glyph_set_draws_the_sheet_in_ascii() {
        let terminal = render_sized(&mut typed("?"), 84, 20);

        let text = terminal.backend().to_string();
        assert!(text.contains("down, up") && text.is_ascii(), "{text}");
    }

    #[test]
    fn a_remapped_key_shows_on_the_sheet() {
        for (keys, shown) in [(r#"["<C-n>"]"#, "^n k"), ("[]", "k")] {
            let config = format!("[keymap]\ndown = {keys}\n");
            let mut app = app_with_config(test_fs::fixture(), &config);
            press(&mut app, "?");

            let (_, line) = line_with(&render_sized(&mut app, 34, 12), "down, up");

            assert_eq!(line.trim_start().split("  ").next(), Some(shown), "{keys}");
        }
    }

    #[test]
    fn an_unbound_action_is_listed_as_unbound_and_still_runs() {
        let mut app = app_with_config(test_fs::fixture(), "[keymap]\nsend_context = []\n");
        press(&mut app, "?/give");

        let (_, line) = line_with(&render_sized(&mut app, 34, 12), "give to the agent");
        assert!(line.starts_with("unbound "), "{line}");

        press(&mut app, "<CR>");
        assert!(!app.is_help_open());
    }

    #[test]
    fn the_enter_key_reads_as_its_glyph_set_draws_it() {
        for (glyphs, shown) in [(GlyphSet::Text, " enter "), (GlyphSet::Plain, " ↵ ")] {
            let mut app = app_with_glyphs(test_fs::fixture(), glyphs, "");
            press(&mut app, "?/open<Down>");

            let screen = render_sized(&mut app, 34, 16).backend().to_string();

            assert!(screen.contains(shown), "{screen}");
        }
    }
}
