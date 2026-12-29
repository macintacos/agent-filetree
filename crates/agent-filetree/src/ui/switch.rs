//! The switch between every file and only those the agent touched, at the right end of the row under
//! the header.

use agent_filetree::theme::{self, Ink};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::Span;

use super::{cells, ground, keys, saturate};
use crate::app::{App, TOGGLE_TOUCHED, Target};

/// The blank cells before each part, and before the switch.
const GAP: u16 = 2;
/// The fewest cells the switch leaves for the root's path before it shows one side alone.
const LEAST_PATH: u16 = 10;

/// Whether there is something to switch: a touched file, or a tree that shows those alone.
pub(super) fn is_shown(app: &App) -> bool {
    app.is_touched_only() || app.has_touched_files()
}

/// Draws the switch at the right end of `row`, with a target on the side that a click turns to and
/// on the key, and returns what it leaves of the row.
pub(super) fn draw(frame: &mut Frame, app: &mut App, row: Rect) -> Rect {
    if row.is_empty() || !is_shown(app) {
        return row;
    }

    let mut rest = row;
    for (part, is_control) in parts(app, row.width).into_iter().rev() {
        let width = saturate(part.width()).min(rest.width);
        let area = Rect {
            x: rest.right() - width,
            width,
            height: 1,
            ..rest
        };
        frame.render_widget(part, area);
        if is_control {
            let button = ground::raise_control(frame, app, area);
            app.place_target(button, Target::Key(&TOGGLE_TOUCHED));
        }
        rest.width = rest.width.saturating_sub(width + GAP);
    }

    rest
}

/// `all`, `touched 6` and the key, each with whether a click on it switches; only the side in force
/// and the key where both sides leave no room for the root's path.
fn parts(app: &App, width: u16) -> Vec<(Span<'static>, bool)> {
    let is_touched_only = app.is_touched_only();
    let quiet = Style::new().fg(app.shades().ink(Ink::Quiet));
    let on = Style::new().add_modifier(Modifier::BOLD);
    // Not the state the tree starts in, so it takes the accent too.
    let touched_on = on.patch(theme::OPTION_ON);

    let all = Span::styled("all", if is_touched_only { quiet } else { on });
    let touched = Span::styled(
        format!("touched {}", app.touched_files().len()),
        if is_touched_only { touched_on } else { quiet },
    );
    let key = keys::key(app, &TOGGLE_TOUCHED)
        .filter(|_| app.is_key_hint_shown() && !app.is_on_touchscreen());

    let both = [Some(&all), Some(&touched), key.as_ref()];
    let both_width: usize = both
        .iter()
        .flatten()
        .map(|part| cells(&part.content) + usize::from(GAP))
        .sum();
    let has_room = saturate(both_width) + LEAST_PATH <= width;

    let sides = if has_room {
        vec![(all, is_touched_only), (touched, !is_touched_only)]
    } else {
        // A click on it switches, since the other side has no cell to click.
        vec![(if is_touched_only { touched } else { all }, true)]
    };

    sides
        .into_iter()
        .chain(key.map(|key| (key, true)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::{
        LOOK, app_with_an_edit, click_at, press, render_pane, render_sized, row_text, type_in_nvim,
        typed,
    };

    fn switch_row(app: &mut App, width: u16) -> String {
        row_text(&render_sized(app, width, 24), 1)
    }

    #[test]
    fn a_click_on_the_other_side_switches_and_one_on_the_side_in_force_does_not() {
        let mut app = app_with_an_edit("");
        assert_eq!(
            switch_row(&mut app, 34),
            "                 all  touched 1  T"
        );
        for (x, expected) in [(17, false), (22, true), (22, true), (17, false), (33, true)] {
            click_at(&mut app, (x, 1), 0);
            assert_eq!(app.is_touched_only(), expected, "{x}");
            render_sized(&mut app, 34, 24);
        }
    }

    #[test]
    fn a_pane_too_narrow_for_both_sides_shows_the_one_in_force() {
        let mut app = app_with_an_edit("");
        assert_eq!(switch_row(&mut app, 24).trim(), "all  T");

        press(&mut app, "T");

        assert_eq!(switch_row(&mut app, 24).trim(), "touched 1  T");
    }

    #[test]
    fn while_neovim_has_the_keys_the_switch_names_the_one_that_works_there() {
        let mut app = app_with_an_edit("");
        type_in_nvim(&mut app);

        let row = row_text(&render_pane(&mut app, LOOK.0, LOOK.1), 1);

        assert!(row.trim_end().ends_with("touched 1  ^wt"), "{row}");
    }

    #[test]
    fn there_is_no_switch_until_the_agent_touches_a_file() {
        assert_eq!(switch_row(&mut typed(""), 34).trim(), "");
    }
}
