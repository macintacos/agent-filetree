//! The header's toggles: a glyph each for the state it is in, and what a click on one does. On a
//! touchscreen they are a bar of buttons under the header.

use agent_filetree::theme::{Ground, Ink, Switch};
use agent_filetree::tree::SortOrder;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span, Text};

use super::{cut_end, ground};
use crate::app::{App, ColumnChoice, Target, Toggle};

/// Draws the toggles side by side in `strip`, which a narrow pane clips, the hovered one on its
/// ground, and places a target on each.
pub(super) fn draw(frame: &mut Frame, app: &mut App, strip: Rect) {
    let glyphs: Line = Toggle::ALL
        .into_iter()
        .flat_map(|toggle| [Span::raw(" "), glyph(app, toggle), Span::raw(" ")])
        .collect();
    frame.render_widget(glyphs, strip);
    app.place_toggles(strip);

    if let Some((toggle, cells)) = app.hovered_toggle() {
        let ground = app.control_ground(Target::Toggle(toggle));
        ground::lay_control(frame.buffer_mut(), cells, &app.shades(), ground);
    }
}

/// The rows of the bar of buttons: an icon over its label.
const BAR_ROWS: u16 = 2;
/// The most cells a button's label takes, so that all five fit a pane 26 columns wide.
const LABEL_CELLS: u16 = 4;
/// The fewest rows a pane has for the bar.
const LEAST_WITH_BAR: u16 = 12;

/// The rows the bar takes in a pane `height` rows tall: none on a computer, whose pointer brings the
/// toggles up in the header.
pub(super) fn bar_rows(app: &App, height: u16) -> u16 {
    if app.is_on_touchscreen() && height >= LEAST_WITH_BAR {
        BAR_ROWS
    } else {
        0
    }
}

/// Draws the toggles in `bar` as buttons side by side, each a labelled icon on a ground of its own,
/// and places a target on each that takes the row `below` too, where nothing else has a tap.
pub(super) fn draw_bar(frame: &mut Frame, app: &mut App, bar: Rect, below: Rect) {
    if bar.is_empty() {
        return;
    }
    let buttons: [Rect; Toggle::ALL.len()] =
        Layout::horizontal([Constraint::Fill(1); Toggle::ALL.len()])
            .spacing(1)
            .areas(bar);
    let shades = app.shades();
    let has_labels = buttons.iter().all(|cells| cells.width >= LABEL_CELLS);

    for (toggle, cells) in Toggle::ALL.into_iter().zip(buttons) {
        let height = cells.height + below.height.min(1);
        app.place_target(Rect { height, ..cells }, Target::Toggle(toggle));

        let mut text = Text::from(Line::from(glyph(app, toggle)));
        if has_labels {
            text.push_line(Span::styled(label(app, toggle), label_style(app, toggle)));
        }
        frame.render_widget(text.centered(), cells);

        if app.is_hovered(Target::Toggle(toggle)) {
            ground::light_button(frame.buffer_mut(), cells, &shades);
        } else {
            ground::tint(frame.buffer_mut(), cells, &shades, Ground::Hover);
        }
        ground::round_button(app, cells);
    }
}

/// `toggle`'s label in the bar, at most `LABEL_CELLS` wide.
fn label(app: &App, toggle: Toggle) -> &'static str {
    match toggle {
        Toggle::Sort => "sort",
        Toggle::Folds if app.tree().has_open_folder() => "fold",
        Toggle::Folds => "open",
        Toggle::AutoCollapse => "auto",
        Toggle::Preview => "peek",
        Toggle::Details => "info",
    }
}

/// A switch that is off recedes, as its glyph does.
fn label_style(app: &App, toggle: Toggle) -> Style {
    let is_off = match toggle {
        Toggle::Sort | Toggle::Folds => false,
        Toggle::AutoCollapse => !app.is_auto_collapse_on(),
        Toggle::Preview => !app.keeps_peek(),
        Toggle::Details => !app.are_details_shown(),
    };

    if is_off {
        Style::new().fg(app.shades().ink(Ink::Dim))
    } else {
        Style::new()
    }
}

/// `toggle`'s glyph, one cell wide; a switch that is off is faint.
fn glyph(app: &App, toggle: Toggle) -> Span<'static> {
    let glyphs = &app.glyphs().toggles;
    let switch = |glyphs: &Switch, is_on| {
        if is_on {
            Span::raw(glyphs.on)
        } else {
            let faint = Style::new().fg(app.shades().ink(Ink::Faint));
            Span::styled(glyphs.off, faint)
        }
    };

    match toggle {
        Toggle::Sort => Span::raw(match app.tree().sort() {
            SortOrder::Name => glyphs.sort_name,
            SortOrder::GitStatus => glyphs.sort_git,
            SortOrder::Modified => glyphs.sort_modified,
        }),
        Toggle::Folds if app.tree().has_open_folder() => Span::raw(glyphs.collapse_all),
        Toggle::Folds => Span::raw(glyphs.expand_all),
        Toggle::AutoCollapse => switch(&glyphs.auto_collapse, app.is_auto_collapse_on()),
        Toggle::Preview => switch(&glyphs.preview, app.keeps_peek()),
        Toggle::Details => switch(&glyphs.details, app.are_details_shown()),
    }
}

/// What a click on `toggle` does now, then its first key, in `width` columns: the key is left out
/// when both do not fit, and then the words are cut.
pub(super) fn hint(app: &App, toggle: Toggle, width: usize) -> Line<'static> {
    let effect = click_effect(app, toggle);
    let key = app
        .keymap()
        .keys(toggle.action(app))
        .first()
        .map(ToString::to_string);

    let quiet = Style::new().fg(app.shades().ink(Ink::Quiet));
    let with_key = key.map(|key| {
        Line::from(vec![
            Span::raw(format!("{effect} ")),
            Span::styled(key, quiet),
        ])
    });

    with_key
        .filter(|hint| hint.width() <= width)
        .unwrap_or_else(|| cut_end(&effect, width, app.glyphs().ellipsis).into())
}

fn click_effect(app: &App, toggle: Toggle) -> String {
    let arrow = app.glyphs().link_arrow;
    match toggle {
        Toggle::Sort => match app.tree().sort() {
            SortOrder::Name => format!("sort: name {arrow} git"),
            SortOrder::GitStatus => format!("sort: git {arrow} modified"),
            SortOrder::Modified => format!("sort: modified {arrow} name"),
        },
        Toggle::Folds if app.tree().has_open_folder() => "collapse every folder".to_owned(),
        Toggle::Folds => "expand every folder".to_owned(),
        Toggle::AutoCollapse if app.is_auto_collapse_on() => {
            "keep folders the agent opened".to_owned()
        }
        Toggle::AutoCollapse => "close folders the agent opened".to_owned(),
        Toggle::Preview if app.keeps_peek() => "stop peeking at files".to_owned(),
        Toggle::Preview => "peek at each file".to_owned(),
        Toggle::Details => details_effect(app),
    }
}

/// What a click on the Details toggle does, naming the details the config allows in the order
/// the tree draws them, or that the config allows none.
fn details_effect(app: &App) -> String {
    let allowed: Vec<&str> = [
        (ColumnChoice::Size, "size"),
        (ColumnChoice::Lines, "lines"),
        (ColumnChoice::Modified, "modified"),
    ]
    .into_iter()
    .filter_map(|(column, name)| app.allows(column).then_some(name))
    .collect();

    let names = match allowed.as_slice() {
        [] => return "tree.columns has no details".to_owned(),
        [only] => (*only).to_owned(),
        [others @ .., last] => format!("{} and {last}", others.join(", ")),
    };

    show_or_hide(&names, app.are_details_shown())
}

fn show_or_hide(what: &str, is_shown: bool) -> String {
    let verb = if is_shown { "hide" } else { "show" };
    format!("{verb} {what}")
}

#[cfg(test)]
mod tests {
    use agent_filetree::theme::{GlyphSet, Toggles};
    use ratatui::style::Color;

    use super::{glyph, hint};
    use crate::app::{App, Toggle};
    use crate::test_fs;
    use crate::ui::tests::{app_with_config, app_with_glyphs, press};

    fn set_details(app: &mut App, shown: bool) {
        if app.are_details_shown() != shown {
            press(app, "I");
        }
    }

    #[test]
    fn the_details_toggle_follows_the_columns_the_config_allows() {
        const ON: Color = Color::Reset;
        const OFF: Color = Color::DarkGray;
        for (columns, is_shown, expected_hint, expected_colour) in [
            (
                r#"["size", "lines", "modified", "git"]"#,
                true,
                "hide size, lines and modified I",
                ON,
            ),
            (
                r#"["size", "lines", "modified", "git"]"#,
                false,
                "show size, lines and modified I",
                OFF,
            ),
            (r#"["lines", "size"]"#, true, "hide size and lines I", ON),
            (r#"["git", "modified"]"#, false, "show modified I", OFF),
            (r#"["git"]"#, false, "tree.columns has no details I", OFF),
        ] {
            let config = format!("[tree]\ncolumns = {columns}\n");
            let mut app = app_with_config(test_fs::fixture(), &config);
            set_details(&mut app, is_shown);

            let colour = glyph(&app, Toggle::Details).style.fg.unwrap_or_default();
            assert_eq!(hint(&app, Toggle::Details, 40).to_string(), expected_hint);
            assert_eq!(colour, expected_colour, "{expected_hint}");
        }
    }

    #[test]
    fn each_state_draws_its_own_glyph_in_every_set() {
        type Expected = fn(&Toggles) -> [&'static str; 5];
        let cases: [(&str, bool, Expected); 3] = [
            ("", true, |t| {
                [
                    t.sort_name,
                    t.collapse_all,
                    t.auto_collapse.off,
                    t.preview.off,
                    t.details.on,
                ]
            }),
            ("ogzMzAP", false, |t| {
                [
                    t.sort_git,
                    t.expand_all,
                    t.auto_collapse.on,
                    t.preview.on,
                    t.details.off,
                ]
            }),
            ("om", true, |t| {
                [
                    t.sort_modified,
                    t.collapse_all,
                    t.auto_collapse.off,
                    t.preview.off,
                    t.details.on,
                ]
            }),
        ];

        for set in [GlyphSet::Nerd, GlyphSet::Plain, GlyphSet::Text] {
            for (keys, details, expected) in cases {
                let mut app = app_with_glyphs(test_fs::fixture(), set, "");
                press(&mut app, keys);
                set_details(&mut app, details);

                let drawn = Toggle::ALL.map(|toggle| glyph(&app, toggle).content.into_owned());

                assert_eq!(
                    drawn,
                    expected(&set.glyphs().toggles),
                    "{set:?} after {keys:?}"
                );
            }
        }
    }
}
