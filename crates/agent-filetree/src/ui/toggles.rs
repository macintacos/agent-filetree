//! The title row's toggles: a glyph each for the state it is in, and the hovered one's tip.

use agent_filetree::theme::{self, Switch};
use agent_filetree::tree::SortOrder;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Clear;

use super::{draw_cut, saturate};
use crate::app::{App, ColumnChoice, Toggle};

/// Each toggle's glyph, blank-padded to [`Toggle::CELLS`], in the order of [`Toggle::ALL`]; a
/// switch that is off is muted.
pub(super) fn strip(app: &App) -> Line<'static> {
    // Every glyph is one cell wide.
    let gap = " ".repeat(usize::from(Toggle::CELLS) - 1);

    Toggle::ALL
        .into_iter()
        .flat_map(|toggle| [glyph(app, toggle), Span::raw(gap.clone())])
        .collect()
}

fn glyph(app: &App, toggle: Toggle) -> Span<'static> {
    let glyphs = &app.glyphs().toggles;
    match toggle {
        Toggle::Sort => Span::raw(match app.tree().sort() {
            SortOrder::Name => glyphs.sort_name,
            SortOrder::GitStatus => glyphs.sort_git,
            SortOrder::Modified => glyphs.sort_modified,
        }),
        Toggle::Folds if app.tree().has_open_folder() => Span::raw(glyphs.collapse_all),
        Toggle::Folds => Span::raw(glyphs.expand_all),
        Toggle::AutoCollapse => switch(&glyphs.auto_collapse, app.is_auto_collapse_on()),
        Toggle::Preview => switch(&glyphs.preview, app.is_preview_visible()),
        Toggle::Feed => switch(&glyphs.feed, app.is_feed_shown()),
        Toggle::Details => switch(&glyphs.details, app.are_details_shown()),
    }
}

fn switch(glyphs: &Switch, is_on: bool) -> Span<'static> {
    if is_on {
        Span::raw(glyphs.on)
    } else {
        Span::styled(glyphs.off, theme::MUTED)
    }
}

/// Draws the hovered toggle's tip in `row`'s place: from under the toggle, or from as far left of
/// it as the tip needs to fit. A tip wider than the row is cut. Draws nothing while no toggle is
/// hovered.
pub(super) fn draw_tip(frame: &mut Frame, app: &App, row: Rect) {
    let Some((toggle, cells)) = app.hovered_toggle() else {
        return;
    };
    let text = Span::raw(tip(app, toggle));
    let width = saturate(text.width()).min(row.width);
    let area = Rect {
        x: cells.x.min(row.right() - width),
        width,
        ..row
    };

    frame.render_widget(Clear, row);
    draw_cut(frame, text, app.glyphs(), area);
}

/// What a click on `toggle` does now, then its keys in parentheses when it has any.
fn tip(app: &App, toggle: Toggle) -> String {
    let arrow = app.glyphs().link_arrow;
    let click_effect = match toggle {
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
        Toggle::Preview => show_or_hide("the preview", app.is_preview_visible()),
        Toggle::Feed => show_or_hide("the feed", app.is_feed_shown()),
        Toggle::Details => details_effect(app),
    };

    let keys: Vec<String> = app
        .keymap()
        .keys(toggle.action(app))
        .iter()
        .map(ToString::to_string)
        .collect();
    if keys.is_empty() {
        click_effect
    } else {
        format!("{click_effect} ({})", keys.join(" "))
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
        [] => return "nothing to show: tree.columns lists no details".to_owned(),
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

    use super::{glyph, tip};
    use crate::app::Toggle;
    use crate::test_fs;
    use crate::ui::tests::{app_with_config, app_with_glyphs, press, render_sized};

    #[test]
    fn a_tip_says_what_a_click_does_now_and_its_keys() {
        for (keys, toggle, expected) in [
            ("", Toggle::Sort, "sort: name → git (og)"),
            ("og", Toggle::Sort, "sort: git → modified (om)"),
            ("om", Toggle::Sort, "sort: modified → name (on)"),
            ("zM", Toggle::Folds, "expand every folder (zR)"),
            ("", Toggle::Folds, "collapse every folder (zM)"),
            (
                "",
                Toggle::AutoCollapse,
                "close folders the agent opened (zA)",
            ),
            (
                "zA",
                Toggle::AutoCollapse,
                "keep folders the agent opened (zA)",
            ),
            ("P", Toggle::Preview, "hide the preview (P)"),
            ("", Toggle::Preview, "show the preview (P)"),
            ("", Toggle::Feed, "hide the feed (F)"),
            ("F", Toggle::Feed, "show the feed (F)"),
            ("", Toggle::Details, "show size, lines and modified (I)"),
            ("I", Toggle::Details, "hide size, lines and modified (I)"),
        ] {
            let mut app = app_with_glyphs(test_fs::fixture(), GlyphSet::Plain, "");
            press(&mut app, keys);

            assert_eq!(tip(&app, toggle), expected, "{toggle:?} after {keys:?}");
        }
    }

    #[test]
    fn a_tip_shows_rebound_keys_and_none_when_unbound() {
        let app = app_with_config(
            test_fs::fixture(),
            "[keymap]\nsort_by_git_status = [\"og\", \"gs\"]\ntoggle_feed = []\n",
        );

        assert_eq!(tip(&app, Toggle::Sort), "sort: name -> git (og gs)");
        assert_eq!(tip(&app, Toggle::Feed), "hide the feed");
    }

    #[test]
    fn the_details_toggle_follows_the_columns_the_config_allows() {
        const NOTHING: &str = "nothing to show: tree.columns lists no details (I)";
        // (columns, each state's tip and glyph colour: at the start, then after `I`)
        let cases = [
            (
                r#"["size", "lines", "modified", "git"]"#,
                [
                    ("show size, lines and modified (I)", Color::DarkGray),
                    ("hide size, lines and modified (I)", Color::Reset),
                ],
            ),
            (
                r#"["lines", "size"]"#,
                [
                    ("show size and lines (I)", Color::DarkGray),
                    ("hide size and lines (I)", Color::Reset),
                ],
            ),
            (
                r#"["git", "modified"]"#,
                [
                    ("show modified (I)", Color::DarkGray),
                    ("hide modified (I)", Color::Reset),
                ],
            ),
            (
                r#"["git"]"#,
                [(NOTHING, Color::DarkGray), (NOTHING, Color::DarkGray)],
            ),
        ];

        for (columns, states) in cases {
            let mut app = app_with_config(
                test_fs::fixture(),
                &format!("[tree]\ncolumns = {columns}\n"),
            );

            for (keys, (expected_tip, expected_colour)) in ["", "I"].into_iter().zip(states) {
                press(&mut app, keys);

                let glyph = glyph(&app, Toggle::Details);
                assert_eq!(
                    (
                        tip(&app, Toggle::Details).as_str(),
                        glyph.style.fg.unwrap_or_default()
                    ),
                    (expected_tip, expected_colour),
                    "{columns} after {keys:?}"
                );
            }
        }
    }

    #[test]
    fn each_state_draws_its_own_glyph_in_every_set() {
        /// Each toggle's glyph, and whether it is muted.
        type Expected = fn(&Toggles) -> [(&'static str, bool); 6];
        let cases: [(&str, Expected); 3] = [
            ("", |t| {
                [
                    (t.sort_name, false),
                    (t.collapse_all, false),
                    (t.auto_collapse.off, true),
                    (t.preview.off, true),
                    (t.feed.on, false),
                    (t.details.off, true),
                ]
            }),
            ("ogzMzAPFI", |t| {
                [
                    (t.sort_git, false),
                    (t.expand_all, false),
                    (t.auto_collapse.on, false),
                    (t.preview.on, false),
                    (t.feed.off, true),
                    (t.details.on, false),
                ]
            }),
            ("om", |t| {
                [
                    (t.sort_modified, false),
                    (t.collapse_all, false),
                    (t.auto_collapse.off, true),
                    (t.preview.off, true),
                    (t.feed.on, false),
                    (t.details.off, true),
                ]
            }),
        ];

        for set in [GlyphSet::Nerd, GlyphSet::Plain, GlyphSet::Text] {
            for (keys, expected_glyphs) in cases {
                let mut app = app_with_glyphs(test_fs::fixture(), set, "");
                press(&mut app, keys);

                let terminal = render_sized(&mut app, 84, 12);

                // The name's 14 cells and 2 blank ones come first.
                let drawn: Vec<(&str, Color)> = terminal.backend().buffer().content()[16..28]
                    .iter()
                    .map(|cell| (cell.symbol(), cell.fg))
                    .collect();
                let expected: Vec<(&str, Color)> = expected_glyphs(&set.glyphs().toggles)
                    .into_iter()
                    .flat_map(|(glyph, is_muted)| {
                        let colour = if is_muted {
                            Color::DarkGray
                        } else {
                            Color::Reset
                        };
                        [(glyph, colour), (" ", Color::Reset)]
                    })
                    .collect();
                assert_eq!(drawn, expected, "{set:?} after {keys:?}");
            }
        }
    }
}
