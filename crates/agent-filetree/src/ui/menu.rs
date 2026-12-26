//! The row's menu, drawn over the rows beside it, out of its own.

use std::time::{Duration, SystemTime};

use agent_filetree::corners::{Rounded, Sides};
use agent_filetree::theme::{Ground, Ink, menu_opened};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::text::Span;
use ratatui::widgets::Clear;

use crate::app::{App, Target};
use crate::ui::{ground, saturate};

/// The widest an item draws, so its key stays near its label. The menu is as wide as its row.
const ITEM_MAX: u16 = 60;
/// The blank cells at each end of an item.
const PADDING: u16 = 2;

/// Draws the open menu under the screen's `row`, or above it, wherever in `within` more of it fits,
/// as far as it has opened by `now`, and places a target on each item, uncovered or not.
pub(super) fn draw(frame: &mut Frame, app: &mut App, row: u16, within: Rect, now: SystemTime) {
    let age = app.time_menu(now);
    let Some(menu) = app.menu() else { return };
    let area = place(within, row, saturate(menu.items().len()));
    app.set_menu_viewport(usize::from(area.height));

    let Some(menu) = app.menu() else { return };
    let shades = app.shades();
    let last = menu.offset() + usize::from(area.height);
    let open = opened(area, row, age);
    frame.render_widget(Clear, open);
    let mut targets = Vec::new();
    let mut picked = None;
    for ((index, item), cells) in menu
        .items()
        .iter()
        .enumerate()
        .skip(menu.offset())
        .zip(area.rows())
    {
        targets.push((cells, Target::Item(index)));
        if !open.intersects(cells) {
            continue;
        }

        let key = app
            .keymap()
            .keys(item.action)
            .first()
            .map_or_default(|key| key.label(app.glyphs().enter));
        let key = Span::styled(key, shades.ink(Ink::Quiet));
        let item_cells = Rect {
            width: cells.width.min(ITEM_MAX),
            ..cells
        };
        let [label_cells, key_cells] = Layout::horizontal([
            Constraint::Fill(1),
            Constraint::Length(saturate(key.width())),
        ])
        .spacing(1)
        .areas(item_cells.inner(Margin::new(PADDING, 0)));
        frame.render_widget(item.label.as_str(), label_cells);
        frame.render_widget(key, key_cells);
        let cue = if index == menu.offset() && index > 0 {
            app.glyphs().above
        } else if index + 1 == last && last < menu.items().len() {
            app.glyphs().below
        } else {
            ""
        };
        frame.render_widget(Span::styled(cue, shades.ink(Ink::Quiet)), cells);

        ground::lay(frame.buffer_mut(), cells, &shades, Ground::Menu);
        // A tapped item goes out until it runs, as a menu's does on a Mac.
        if index == menu.cursor() && !app.is_tap_waiting() {
            picked = Some(cells);
        }
    }

    // First the menu's ends, so its own ground shows past the picked item's.
    ground::draw_ends(frame, app, open);
    let row = Rect {
        y: row,
        height: 1,
        ..area
    };
    ground::round_card(app, open.union(row));
    if let Some(cells) = picked {
        ground::lay(frame.buffer_mut(), cells, &shades, Ground::Picked);
        app.round(Rounded {
            sides: Sides::Flush,
            ..Rounded::rows(cells, Ground::Menu)
        });
    }
    app.cover_targets(area);
    for (cells, target) in targets {
        app.place_target(cells, target);
    }
}

/// The part of `within` that shows `len` items beside `row`: under it when they fit there, else
/// above it when they fit there, else as many as fit on the side with more room.
fn place(within: Rect, row: u16, len: u16) -> Rect {
    let below = within.bottom().saturating_sub(row + 1);
    let above = row.saturating_sub(within.y);
    if len <= below || (len > above && below >= above) {
        Rect {
            y: (row + 1).min(within.bottom()),
            height: len.min(below),
            ..within
        }
    } else {
        let height = len.min(above);
        Rect {
            y: row - height,
            height,
            ..within
        }
    }
}

/// The rows of a menu's `area` that have opened `age` after it began, from the one beside its own
/// `row` on.
fn opened(area: Rect, row: u16, age: Duration) -> Rect {
    let others = u64::from(area.height.saturating_sub(1));
    // Rounded to the nearest row, or the last one would come late and alone.
    let uncovered = (others * menu_opened(age) + 500) / 1000;
    let height = u16::try_from(uncovered + 1)
        .unwrap_or(u16::MAX)
        .min(area.height);
    let y = if area.y > row {
        area.y
    } else {
        area.bottom() - height
    };

    Rect { y, height, ..area }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use agent_filetree::launch::Os;
    use agent_filetree::preview::{Content, Outcome, PreviewDone};
    use agent_filetree::theme::{GlyphSet, MENU_OPENS};
    use crossterm::event::{MouseButton, MouseEventKind};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::style::{Color, Modifier};
    use ratatui::text::Line;

    use super::*;
    use crate::app::touch::tests::touch_at;
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs;
    use crate::ui::tests::{
        app_with_config, app_with_glyphs, click_at, mouse_at, move_to, pill, press, render_after,
        render_pane, render_pane_after, render_sized, round, row_text, shapes, typed,
        van_helsing_shades,
    };

    /// Draws `app` with room for this much text once its menu is open.
    fn render_open(app: &mut App, width: u16, height: u16) -> Terminal<TestBackend> {
        render_sized(app, width, height);
        render_after(app, (width, height), MENU_OPENS)
    }

    /// As [`render_open`], in a pane `width` cells wide, margins and all.
    fn render_open_pane(app: &mut App, width: u16, height: u16) -> Terminal<TestBackend> {
        render_pane(app, width, height);
        render_pane_after(app, (width, height), MENU_OPENS)
    }

    #[test]
    fn it_opens_under_its_row_or_above_when_only_that_fits() {
        let place = |row, len| {
            let area = place(Rect::new(0, 2, 34, 12), row, len);
            (area.y, area.height)
        };

        assert_eq!(place(2, 8), (3, 8));
        assert_eq!(place(5, 8), (6, 8));
        assert_eq!(place(10, 8), (2, 8));
        assert_eq!(place(13, 8), (5, 8));
        assert_eq!(place(6, 8), (7, 7));
        assert_eq!(place(8, 8), (2, 6));
    }

    #[test]
    fn the_menu_lies_over_the_rows_under_its_row() {
        let mut app = app_with_config(test_fs::fixture(), "");
        app.set_os(Os::MacOs);
        press(&mut app, "3jm");

        insta::assert_snapshot!(render_open(&mut app, 34, 24).backend());
    }

    #[test]
    fn a_pages_menu_lies_under_its_header() {
        let mut app = app_with_config(test_fs::fixture(), "");
        app.set_os(Os::MacOs);
        press(&mut app, "G<CR>m");
        app.take_preview_request();

        insta::assert_snapshot!(render_open(&mut app, 34, 24).backend());
    }

    #[test]
    fn a_pages_header_and_its_menu_share_both_edges() {
        let mut app = typed("G<CR>");
        let job = app.take_preview_request().expect("a request");
        let lines = (0..40).map(|n| Line::raw(format!("line {n}"))).collect();
        let done = PreviewDone {
            path: job.path,
            kind: job.kind,
            outcome: Outcome::Loaded(Arc::new(Content::Text {
                lines,
                truncated: None,
            })),
        };
        flow_for_event(&mut app, AppEvent::Previewed(done), &test_fs::fixture_fs());
        app.set_shades(&van_helsing_shades());
        render_pane(&mut app, 34, 24);
        press(&mut app, "20jmj");
        let items = saturate(app.menu().unwrap().items().len());

        let terminal = render_open_pane(&mut app, 34, 24);

        let mut expected = vec![Area::Row];
        expected.extend(body(items, 1));
        assert_eq!(card(&app, &terminal), (0, expected));
    }

    #[test]
    fn a_row_and_its_menu_share_both_edges() {
        for (glyphs, width, keys, first, is_under) in [
            (GlyphSet::Nerd, 34, "3jmj", 5, true),
            (GlyphSet::Text, 34, "3jmj", 5, true),
            (GlyphSet::Nerd, 34, "Gmj", 10, false),
            (GlyphSet::Nerd, 90, "3jmj", 5, true),
        ] {
            let mut app = coloured_with(glyphs, "", keys);

            let terminal = render_open_pane(&mut app, width, 24);

            let mut expected = body(8, 1);
            if is_under {
                expected.insert(0, Area::Row);
            } else {
                expected.push(Area::Row);
            }
            assert_eq!(
                card(&app, &terminal),
                (first, expected),
                "{glyphs:?} {keys} at {width}"
            );
        }
    }

    #[test]
    fn a_wide_panes_item_keeps_its_key_near_its_label() {
        let mut app = coloured("", "3jm");

        let terminal = render_open(&mut app, 90, 24);

        let item = row_text(&terminal, 7);
        assert_eq!(item.trim_end().len(), usize::from(ITEM_MAX - PADDING));
    }

    #[test]
    fn without_colours_the_row_is_bold_and_the_picked_item_reversed() {
        let mut app = typed("3jm");

        let terminal = render_open(&mut app, 34, 24);

        let look = |y| terminal.backend().buffer()[(2, y)].modifier;
        assert_eq!(look(5), Modifier::BOLD | Modifier::UNDERLINED);
        assert_eq!(look(6), Modifier::REVERSED);
        assert_eq!(look(7), Modifier::empty());
    }

    /// The fixture app in colour, on macOS, after `keys`.
    fn coloured(config: &str, keys: &str) -> App {
        coloured_with(GlyphSet::Text, config, keys)
    }

    fn coloured_with(glyphs: GlyphSet, config: &str, keys: &str) -> App {
        let mut app = app_with_glyphs(test_fs::fixture(), glyphs, config);
        app.set_os(Os::MacOs);
        app.set_shades(&van_helsing_shades());
        press(&mut app, keys);
        app
    }

    /// The rows on a card, the menu's own row with those that have opened `waited` milliseconds
    /// after its first frame, in a pane of 24.
    fn open_rows(app: &mut App, waited: u64) -> Vec<u16> {
        let terminal = render_pane_after(app, (34, 24), Duration::from_millis(waited));
        let is_open = |&(_, area): &(u16, Area)| area != Area::Elsewhere;
        areas(app, &terminal)
            .into_iter()
            .filter(is_open)
            .map(|(y, _)| y)
            .collect()
    }

    /// What a row of the pane belongs to.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Area {
        /// The row the menu is for.
        Row,
        Item,
        /// The item under the cursor, whose own ground stops at the text, inside the menu's.
        Picked,
        Elsewhere,
    }

    /// The area each row of `terminal` belongs to, the same from one margin to the other.
    fn areas(app: &App, terminal: &Terminal<TestBackend>) -> Vec<(u16, Area)> {
        let ground = |ground| app.shades().on(ground, Color::Reset).unwrap().bg.unwrap();
        let [row, menu, picked] = [Ground::Open, Ground::Menu, Ground::Picked].map(ground);
        let ends = [app.glyphs().ground_start, app.glyphs().ground_end];
        let buffer = terminal.backend().buffer();
        let right = buffer.area.right() - 1;

        let area = |y| {
            let [start, end] = [(0, ends[0]), (right, ends[1])].map(|(x, part)| {
                let cell = &buffer[(x, y)];
                if part.is_empty() {
                    cell.bg
                } else if cell.symbol() == part {
                    cell.fg
                } else {
                    Color::Reset
                }
            });
            let text: Vec<Color> = (1..right).map(|x| buffer[(x, y)].bg).collect();
            let is_all = |ground| text.iter().all(|&under| under == ground);

            if [start, end] == [row; 2] && is_all(row) {
                Area::Row
            } else if [start, end] == [menu; 2] && is_all(menu) {
                Area::Item
            } else if [start, end] == [menu; 2] && is_all(picked) {
                Area::Picked
            } else {
                assert!(!text.contains(&menu) && !text.contains(&picked), "row {y}");
                Area::Elsewhere
            }
        };
        (0..buffer.area.height).map(|y| (y, area(y))).collect()
    }

    /// The areas of a menu of `items` whose item `picked` has the cursor, from the first.
    fn body(items: u16, picked: u16) -> Vec<Area> {
        let area = |item| {
            if item == picked {
                Area::Picked
            } else {
                Area::Item
            }
        };
        (0..items).map(area).collect()
    }

    /// The areas of the rows a menu and its own row take, and the first of them.
    fn card(app: &App, terminal: &Terminal<TestBackend>) -> (u16, Vec<Area>) {
        let rows = areas(app, terminal);
        let is_open = |&(_, area): &(u16, Area)| area != Area::Elsewhere;
        let first = rows.iter().copied().find(is_open).expect("an open menu").0;
        (
            first,
            rows.into_iter()
                .filter(is_open)
                .map(|(_, area)| area)
                .collect(),
        )
    }

    #[test]
    fn a_tapped_item_goes_out_while_the_tap_waits_and_its_row_stays_open() {
        let mut app = coloured("", "3jm");
        render_open_pane(&mut app, 34, 24);

        touch_at(&mut app, (10, 1), 0);
        let terminal = render_open_pane(&mut app, 34, 24);

        let mut expected = vec![Area::Item; 9];
        expected[0] = Area::Row;
        assert_eq!(card(&app, &terminal), (7, expected));
        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn it_opens_downward_out_of_its_row_fast_then_slower() {
        let mut app = coloured("", "3jm");
        let row = 5;

        for (waited, last) in [(0, 6), (33, 9), (66, 11), (99, 12), (132, 13), (900, 13)] {
            let rows = open_rows(&mut app, waited);
            assert_eq!(rows, Vec::from_iter(row..=last), "after {waited} ms");
        }
    }

    #[test]
    fn a_menu_above_its_row_opens_upward() {
        let mut app = coloured("", "Gm");
        let row = 18;

        for (waited, first) in [(0, 17), (33, 14), (132, 10)] {
            let rows = open_rows(&mut app, waited);
            assert_eq!(rows, Vec::from_iter(first..=row), "after {waited} ms");
        }
    }

    #[test]
    fn in_every_frame_a_row_and_its_menu_are_round_as_one_and_the_picked_item_within() {
        for keys in ["3jm", "3jmG", "Gm", "GmG"] {
            let mut app = coloured("", keys);
            for waited in (0..=198).step_by(33) {
                let terminal = render_pane_after(&mut app, (34, 24), Duration::from_millis(waited));

                let (first, rows) = card(&app, &terminal);
                let mut expected = vec![round(first, first + saturate(rows.len()) - 1)];
                let picked = rows.iter().position(|&area| area == Area::Picked);
                expected.extend(picked.map(|row| pill(first + saturate(row))));
                assert_eq!(shapes(&app), expected, "{keys} after {waited} ms");
            }
        }
    }

    #[test]
    fn a_menu_covers_nothing_of_the_page_beside_its_tree() {
        let mut app = coloured("", "3j<CR>");
        let beside_tree = |terminal: &Terminal<TestBackend>| -> Vec<String> {
            let page = |y| row_text(terminal, y).chars().skip(48).collect();
            (0..24).map(page).collect()
        };
        let before = render_open_pane(&mut app, 120, 24);

        for press_or_release in [MouseEventKind::Down, MouseEventKind::Up] {
            mouse_at(&mut app, press_or_release(MouseButton::Right), 9, 6);
        }
        let after = render_open_pane(&mut app, 120, 24);

        assert!(app.menu().is_some());
        assert_eq!(beside_tree(&after), beside_tree(&before));
    }

    #[test]
    fn half_open_it_shows_its_items_where_they_will_be_over_the_rows_it_has_yet_to_reach() {
        let mut app = app_with_config(test_fs::fixture(), "");
        app.set_os(Os::MacOs);
        press(&mut app, "3jm");
        render_sized(&mut app, 34, 24);

        let terminal = render_after(&mut app, (34, 24), Duration::from_millis(33));

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn a_hovered_rows_button_opens_its_menu_and_names_the_quicker_ways() {
        let button = (33, 5);
        let mut app = coloured("", "");
        render_sized(&mut app, 34, 24);
        move_to(&mut app, (10, 5));
        insta::assert_snapshot!("button_at_rest", render_sized(&mut app, 34, 24).backend());

        move_to(&mut app, button);
        render_sized(&mut app, 34, 24);
        click_at(&mut app, button, 0);
        insta::assert_snapshot!("button_lit", render_open(&mut app, 34, 24).backend());
    }

    #[test]
    fn a_menu_takes_keys_and_clicks_from_its_first_frame() {
        // The first frame has yet to reach it.
        let shell_here = (10, 13);
        let opening = || {
            let mut app = coloured("", "3jm");
            render_sized(&mut app, 34, 24);
            app
        };

        let mut by_key = opening();
        press(&mut by_key, "G<CR>");
        assert!(by_key.take_launch().is_some());

        let mut by_click = opening();
        click_at(&mut by_click, shell_here, 0);
        assert!(by_click.take_launch().is_some());
    }

    #[test]
    fn frames_are_asked_for_only_while_a_menu_opens() {
        let mut app = typed("3jm");
        render_sized(&mut app, 34, 24);

        for (waited, expected) in [(0, true), (179, true), (180, false)] {
            let now = test_fs::now() + Duration::from_millis(waited);
            assert_eq!(app.is_animating(now), expected, "after {waited} ms");
        }
    }

    #[test]
    fn with_motion_off_a_menu_opens_at_once() {
        let mut app = coloured("[shimmer]\nenabled = false\n", "3jm");

        assert_eq!(open_rows(&mut app, 0), Vec::from_iter(5..=13));
        assert!(!app.is_animating(test_fs::now()));
    }

    #[test]
    fn a_menu_too_tall_for_the_pane_points_at_the_items_it_hides() {
        let screen = |keys| {
            let mut app = app_with_config(test_fs::fixture(), "");
            app.set_os(Os::MacOs);
            press(&mut app, &format!("Gm{keys}"));
            render_open(&mut app, 28, 8).backend().to_string()
        };

        insta::assert_snapshot!([screen(""), screen("3j"), screen("G")].join("\n"));
    }

    #[test]
    fn a_pane_of_any_size_draws() {
        for (width, height) in [(1, 1), (3, 4), (12, 5), (28, 16), (200, 60)] {
            let mut app = app_with_config(test_fs::fixture(), "");
            press(&mut app, "GmG");
            render_sized(&mut app, width, height);
        }
    }
}
