//! The footer's pointer to the agent's file while its row is off the user's screen.

use std::ffi::OsStr;
use std::time::SystemTime;

use agent_filetree::theme::{self, Ink};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};

use crate::app::{App, Direction, GO_TO_AGENT_FILE, Target};
use crate::ui::jump::cut_end;
use crate::ui::printable;

/// Draws `<arrow> <badge> <name>  <key>` at the right of `area`, for a click to do what the key
/// does, and returns whether there was anything to point at.
pub(super) fn draw(frame: &mut Frame, app: &mut App, area: Rect, now: SystemTime) -> bool {
    let Some(line) = line(app, usize::from(area.width), now) else {
        return false;
    };

    let width = u16::try_from(line.width())
        .unwrap_or(area.width)
        .min(area.width);
    let cells = Rect {
        x: area.right() - width,
        width,
        ..area
    };
    frame.render_widget(line, cells);
    app.place_target(cells, Target::Key(&GO_TO_AGENT_FILE));

    true
}

fn line(app: &App, width: usize, now: SystemTime) -> Option<Line<'static>> {
    let pointer = app.agent_pointer(now)?;
    let glyphs = app.glyphs();
    let arrow = match pointer.direction {
        Direction::Up => glyphs.above,
        Direction::Down => glyphs.below,
    };
    let lead = format!("{arrow} {} ", glyphs.badge(pointer.badge));
    let key = app
        .keymap()
        .keys(&GO_TO_AGENT_FILE)
        .first()
        .map_or_default(|key| format!("  {key}"));

    let room = width.saturating_sub(Span::raw(&lead).width() + Span::raw(&key).width());
    let name = cut_end(&printable(OsStr::new(&pointer.name)), room, glyphs.ellipsis);

    Some(Line::from(vec![
        Span::styled(lead + &name, theme::ACCENT),
        Span::styled(key, app.shades().ink(Ink::Quiet)),
    ]))
}

#[cfg(test)]
mod tests {
    use agent_filetree::theme::GlyphSet;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use crate::app::App;
    use crate::app::hands::tests::working_below;
    use crate::app::mouse::tests::click_at;
    use crate::test_fs;
    use crate::ui;

    const HEIGHT: u16 = 12;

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
    fn the_footer_points_at_the_agents_file_and_cuts_a_long_name() {
        let mut app = working_below("README.md", GlyphSet::Text);
        assert_eq!(footer(&mut app, 34), "?                 v E README.md  f");

        let mut app = working_below("a-file-name-longer-than-thirty-cells.txt", GlyphSet::Text);
        assert_eq!(footer(&mut app, 28), "?  v E a-file-name-longe~  f");
    }

    #[test]
    fn a_click_on_the_pointer_goes_there() {
        let mut app = working_below("README.md", GlyphSet::Text);
        footer(&mut app, 34);

        click_at(&mut app, (30, HEIGHT - 1), 0);
        app.advance(test_fs::now(), &test_fs::fixture_fs());

        assert_eq!(footer(&mut app, 34).trim_end(), "?");
    }

    #[test]
    fn a_pane_of_any_size_draws() {
        for width in 1..=20 {
            footer(&mut working_below("README.md", GlyphSet::Nerd), width);
        }
    }
}
