//! The title row's toggles: a glyph each for the state it is in.

use agent_filetree::theme::{self, Switch};
use agent_filetree::tree::SortOrder;
use ratatui::text::{Line, Span};

use crate::app::{App, Toggle};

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

#[cfg(test)]
mod tests {
    use agent_filetree::theme::{GlyphSet, Toggles};
    use ratatui::style::Color;

    use crate::test_fs;
    use crate::ui::tests::{app_with_glyphs, press, render_sized};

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
                    (t.details.on, false),
                ]
            }),
            ("ogzMzAPFI", |t| {
                [
                    (t.sort_git, false),
                    (t.expand_all, false),
                    (t.auto_collapse.on, false),
                    (t.preview.on, false),
                    (t.feed.off, true),
                    (t.details.off, true),
                ]
            }),
            ("om", |t| {
                [
                    (t.sort_modified, false),
                    (t.collapse_all, false),
                    (t.auto_collapse.off, true),
                    (t.preview.off, true),
                    (t.feed.on, false),
                    (t.details.on, false),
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
