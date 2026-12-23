//! The corner's pointer to the agent's file while its row is off the user's screen.

use std::ffi::OsStr;
use std::time::SystemTime;

use agent_filetree::theme::{self, Ink};
use ratatui::text::{Line, Span};

use super::{cut_end, printable};
use crate::app::{App, Direction, GO_TO_AGENT_FILE};

/// The fewest cells of a cut name worth showing.
const LEAST_NAME: usize = 6;

/// `<arrow> <badge> <name>  <key>` in at most `room` cells, where the key goes to the file, without
/// the arrow over a page; `None` when there is nothing to point at or no room to name it.
pub(super) fn line(app: &App, room: usize, now: SystemTime) -> Option<Line<'static>> {
    let pointer = app.agent_pointer(now)?;
    let glyphs = app.glyphs();
    let arrow = pointer
        .direction
        .map_or_default(|direction| match direction {
            Direction::Up => format!("{} ", glyphs.above),
            Direction::Down => format!("{} ", glyphs.below),
        });
    let lead = format!("{arrow}{} ", glyphs.badge(pointer.badge));
    let key = app
        .keymap()
        .keys(&GO_TO_AGENT_FILE)
        .first()
        .map_or_default(|key| format!("  {key}"));

    let name = printable(OsStr::new(&pointer.name));
    let room = room.saturating_sub(Span::raw(&lead).width() + Span::raw(&key).width());
    if room < LEAST_NAME.min(Span::raw(&name).width()) {
        return None;
    }

    Some(Line::from(vec![
        Span::styled(lead + &cut_end(&name, room, glyphs.ellipsis), theme::ACCENT),
        Span::styled(key, app.shades().ink(Ink::Quiet)),
    ]))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use agent_filetree::follow::Followed;
    use agent_filetree::theme::GlyphSet;
    use agent_filetree_core::{Activity, Kind, Phase};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use crate::app::hands::tests::working_below;
    use crate::app::mouse::tests::click_at;
    use crate::app::{App, AppEvent, flow_for_event};
    use crate::test_fs;
    use crate::ui;
    use crate::ui::tests::press;

    const HEIGHT: u16 = 8;

    /// The footer of `app` drawn `width` columns wide.
    fn footer(app: &mut App, width: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, HEIGHT)).unwrap();
        terminal
            .draw(|frame| ui::draw(frame, app, test_fs::now()))
            .unwrap();
        let buffer = terminal.backend().buffer();

        (0..width)
            .map(|x| buffer[(x, HEIGHT - 1)].symbol())
            .collect()
    }

    #[test]
    fn the_corner_points_at_the_agents_file_and_cuts_a_long_name() {
        let long = "a-file-name-longer-than-thirty-cells.txt";
        for (file, width, expected) in [
            ("README.md", 34, "?              v E README.md  f  *"),
            (long, 28, "? v E a-file-name-lon~  f  *"),
            (long, 18, "? v E a-fil~  f  *"),
            (long, 17, "?               *"),
        ] {
            let mut app = working_below(file, GlyphSet::Text);

            assert_eq!(footer(&mut app, width), expected, "{width}");
        }
    }

    #[test]
    fn over_a_page_the_corner_names_the_agents_file_unless_it_is_the_pages() {
        for (keys, width, expected) in [
            ("7j<CR>", 34, "?                E README.md  f  *"),
            ("G<CR>", 34, "?                                *"),
        ] {
            let mut app = working_below("README.md", GlyphSet::Text);
            press(&mut app, keys);
            app.take_preview_request();

            assert_eq!(footer(&mut app, width), expected, "{keys}");
        }
    }

    #[test]
    fn a_click_on_the_words_goes_to_the_file_and_one_on_the_icon_opens_the_activity() {
        for (column, goes_there) in [(16, true), (30, true), (33, false)] {
            let mut app = working_below("README.md", GlyphSet::Text);
            footer(&mut app, 34);

            click_at(&mut app, (column, HEIGHT - 1), 0);
            app.advance(test_fs::now(), &test_fs::fixture_fs());

            let cursor = app.tree().path(app.rows()[app.cursor()].id);
            let is_there = cursor.ends_with("README.md");
            assert_eq!(
                (is_there, app.is_feed_shown()),
                (goes_there, !goes_there),
                "column {column}"
            );
        }
    }

    #[test]
    fn a_double_click_on_the_words_opens_no_activity_in_the_place_they_left() {
        let mut app = working_below("README.md", GlyphSet::Text);
        footer(&mut app, 34);
        let words = (25, HEIGHT - 1);

        click_at(&mut app, words, 0);
        app.advance(test_fs::now(), &test_fs::fixture_fs());
        assert_eq!(footer(&mut app, 34), "?                                *");
        click_at(&mut app, words, 200);
        assert!(!app.is_feed_shown());

        footer(&mut app, 34);
        click_at(&mut app, words, 900);
        assert!(app.is_feed_shown());
    }

    #[test]
    fn a_denied_edit_or_a_failure_has_the_corner_before_the_agents_file() {
        let denied = Activity {
            paths: vec![Path::new(test_fs::ROOT).join("Cargo.lock")],
            reason: Some("Cargo.lock is guarded".into()),
            at: test_fs::NOW_MS,
            ..test_fs::activity("denied", Kind::Write, Phase::Denied)
        };
        let failed = Activity {
            commands: vec!["cargo test".into()],
            error: Some("exit code 101".into()),
            at: test_fs::NOW_MS,
            ..test_fs::activity("failed", Kind::Shell, Phase::Failed)
        };
        for (trouble, expected) in [
            (denied, "?          Cargo.lock - guarded  !"),
            (failed, "?         cargo test - exit 101  x"),
        ] {
            let mut app = working_below("README.md", GlyphSet::Text);

            let heard = AppEvent::Followed(Followed::Activity(vec![trouble]));
            flow_for_event(&mut app, heard, &test_fs::fixture_fs());

            assert_eq!(footer(&mut app, 34), expected);
        }
    }

    #[test]
    fn a_pane_of_any_size_draws() {
        for width in 1..=20 {
            footer(&mut working_below("README.md", GlyphSet::Nerd), width);
        }
    }
}
