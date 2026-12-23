//! The row's menu, drawn over the rows beside it.

use agent_filetree::theme::{Ground, Ink};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::text::Span;
use ratatui::widgets::Clear;

use crate::app::{App, Target};
use crate::ui::{ground, saturate};

/// The widest the menu draws, so an item's key stays near its label.
const MAX_WIDTH: u16 = 60;
/// The blank cells at each end of an item.
const PADDING: u16 = 2;

/// Draws the open menu under the screen's `row`, or above it, wherever in `within` more of it fits,
/// and places a target on each item.
pub(super) fn draw(frame: &mut Frame, app: &mut App, row: u16, within: Rect) {
    let Some(menu) = app.menu() else { return };
    let row_width = within.width;
    let within = Rect {
        width: row_width.min(MAX_WIDTH),
        ..within
    };
    let area = place(within, row, saturate(menu.items().len()));
    app.set_menu_viewport(usize::from(area.height));

    let Some(menu) = app.menu() else { return };
    let shades = app.shades();
    let last = menu.offset() + usize::from(area.height);
    frame.render_widget(Clear, area);
    let mut drawn = Vec::new();
    for ((index, item), cells) in menu
        .items()
        .iter()
        .enumerate()
        .skip(menu.offset())
        .zip(area.rows())
    {
        let key = app
            .keymap()
            .keys(item.action)
            .first()
            .map_or_default(|key| key.label(app.glyphs().enter));
        let key = Span::styled(key, shades.ink(Ink::Quiet));
        let [label_cells, key_cells] = Layout::horizontal([
            Constraint::Fill(1),
            Constraint::Length(saturate(key.width())),
        ])
        .spacing(1)
        .areas(cells.inner(Margin::new(PADDING, 0)));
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

        let lies_on = if index == menu.cursor() {
            Ground::Band
        } else {
            Ground::Hover
        };
        ground::lay(frame.buffer_mut(), cells, &shades, lies_on);
        drawn.push((cells, Target::Item(index)));
    }

    ground::draw_ends(frame, app, area);
    // Of two widths, the row and the menu are each round on their own.
    if area.width == row_width {
        let row = Rect {
            y: row,
            height: 1,
            ..area
        };
        ground::round_card(app, area.union(row));
    }
    app.cover_targets(area);
    for (cells, target) in drawn {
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use agent_filetree::launch::Os;
    use agent_filetree::preview::{Content, Outcome, PreviewDone};
    use ratatui::style::Color;
    use ratatui::text::Line;

    use super::*;
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs;
    use crate::ui::tests::{
        app_with_config, band_rows, press, render_sized, typed, van_helsing_shades,
    };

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

        insta::assert_snapshot!(render_sized(&mut app, 34, 24).backend());
    }

    #[test]
    fn a_pages_menu_lies_under_its_header() {
        let mut app = app_with_config(test_fs::fixture(), "");
        app.set_os(Os::MacOs);
        press(&mut app, "G<CR>m");
        app.take_preview_request();

        insta::assert_snapshot!(render_sized(&mut app, 34, 24).backend());
    }

    #[test]
    fn a_pages_header_and_its_menu_are_one_card_with_the_band_under_one_item() {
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
        render_sized(&mut app, 34, 24);
        press(&mut app, "20jmj");
        let hover = app.shades().on(Ground::Hover, Color::Reset).unwrap().bg;
        let items = saturate(app.menu().unwrap().items().len());

        let terminal = render_sized(&mut app, 34, 24);

        let picked = 2;
        assert_eq!(band_rows(&terminal, 0), [picked]);
        let buffer = terminal.backend().buffer();
        let card: Vec<u16> = (0..24)
            .filter(|&y| y == picked || Some(buffer[(0, y)].bg) == hover)
            .collect();
        assert_eq!(card, Vec::from_iter(0..=items));
    }

    #[test]
    fn the_row_and_its_menu_are_one_card_with_the_band_under_one_item() {
        let mut app = typed("3jmj");
        app.set_shades(&van_helsing_shades());
        let hover = app.shades().on(Ground::Hover, Color::Reset).unwrap().bg;
        let items = saturate(app.menu().unwrap().items().len());

        let terminal = render_sized(&mut app, 34, 24);

        // The header and a blank row come before the tree, whose fourth row the menu is for.
        let (row, picked) = (5, 7);
        assert_eq!(band_rows(&terminal, 0), [picked]);
        let buffer = terminal.backend().buffer();
        let card: Vec<u16> = (0..24)
            .filter(|&y| y == picked || Some(buffer[(0, y)].bg) == hover)
            .collect();
        assert_eq!(card, Vec::from_iter(row..=row + items));
    }

    #[test]
    fn a_menu_too_tall_for_the_pane_points_at_the_items_it_hides() {
        let screen = |keys| {
            let mut app = app_with_config(test_fs::fixture(), "");
            app.set_os(Os::MacOs);
            press(&mut app, &format!("Gm{keys}"));
            render_sized(&mut app, 28, 8).backend().to_string()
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
