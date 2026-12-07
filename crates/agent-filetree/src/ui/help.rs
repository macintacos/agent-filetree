//! The `?` overlay: every key action, its keys and what it does, by group.

use agent_filetree::keymap::{Action, Keymap};
use agent_filetree::theme::{self, Glyphs};
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Flex, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Padding, Paragraph, Widget};

/// Fills the keys column of an action with no keys.
const UNBOUND: &str = "unbound";

/// Lists `keymap`'s bindings in a bordered box centred over the area it draws on, sized to
/// its content and clipped to the area.
pub struct Help<'a> {
    pub keymap: &'a Keymap,
    pub glyphs: &'a Glyphs,
}

impl Widget for Help<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let lines = lines(self.keymap);
        let width = lines.iter().map(Line::width).max().unwrap_or_default() + 4;
        let height = lines.len() + 2;

        let [area] = Layout::horizontal([Constraint::Length(saturate(width))])
            .flex(Flex::Center)
            .areas(area);
        let [area] = Layout::vertical([Constraint::Length(saturate(height))])
            .flex(Flex::Center)
            .areas(area);

        let block = Block::bordered()
            .border_set(self.glyphs.border)
            .border_style(theme::MUTED)
            .padding(Padding::horizontal(1))
            .title(" Help ")
            .title_bottom(Line::from(" any key closes ").right_aligned());
        Clear.render(area, buf);
        Paragraph::new(lines).block(block).render(area, buf);
    }
}

fn saturate(n: usize) -> u16 {
    u16::try_from(n).unwrap_or(u16::MAX)
}

/// Each group's heading then its actions, groups in first-registration order, a blank line
/// between groups.
fn lines(keymap: &Keymap) -> Vec<Line<'static>> {
    let bindings: Vec<(&Action, String)> = keymap
        .bindings()
        .map(|(action, keys)| {
            let keys: Vec<String> = keys.iter().map(ToString::to_string).collect();
            (action, keys.join(" "))
        })
        .collect();
    let key_width = bindings
        .iter()
        .map(|(_, keys)| keys.chars().count())
        .chain([UNBOUND.len()])
        .max()
        .unwrap_or_default();

    let mut groups: Vec<&str> = Vec::new();
    for (action, _) in &bindings {
        if !groups.contains(&action.group) {
            groups.push(action.group);
        }
    }

    let mut lines = Vec::new();
    for group in groups {
        if !lines.is_empty() {
            lines.push(Line::default());
        }
        lines.push(Line::styled(group, theme::HELP_HEADING));
        lines.extend(
            bindings
                .iter()
                .filter(|(action, _)| action.group == group)
                .map(|(action, keys)| row(action, keys, key_width)),
        );
    }
    lines
}

/// ` keys  description`, the keys padded to `key_width`.
fn row(action: &Action, keys: &str, key_width: usize) -> Line<'static> {
    let keys = if keys.is_empty() {
        Span::styled(format!("{UNBOUND:<key_width$}"), theme::MUTED)
    } else {
        Span::styled(format!("{keys:<key_width$}"), theme::HELP_KEY)
    };
    Line::from(vec![
        Span::raw(" "),
        keys,
        Span::raw("  "),
        Span::raw(action.description),
    ])
}

#[cfg(test)]
mod tests {
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use crate::app::{App, flow_for_input};
    use crate::test_fs::{self, MemFs};
    use crate::ui::draw;
    use crate::ui::tests::app_with_config;

    /// Draws the whole frame with the overlay open, exactly as tall as the overlay so no
    /// group clips.
    fn render_open(app: &mut App) -> String {
        let question = Event::Key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE));
        flow_for_input(app, &question, &MemFs::default());

        let height = super::saturate(super::lines(app.keymap()).len() + 2);
        let mut terminal = Terminal::new(TestBackend::new(48, height)).unwrap();
        terminal
            .draw(|frame| draw(frame, app, test_fs::now()))
            .unwrap();
        terminal.backend().to_string()
    }

    #[test]
    fn lists_the_default_keymap_by_group() {
        let text = render_open(&mut app_with_config(test_fs::fixture(), ""));

        insta::assert_snapshot!(text);
    }

    #[test]
    fn the_text_glyph_set_draws_the_overlay_in_ascii() {
        let text = render_open(&mut app_with_config(test_fs::fixture(), ""));

        assert!(text.is_ascii(), "{text}");
    }

    #[test]
    fn a_remapped_key_shows_in_the_overlay() {
        let text = render_open(&mut app_with_config(
            test_fs::fixture(),
            "[keymap]\ndown = [\"<C-n>\"]\n",
        ));

        let line = text
            .lines()
            .find(|line| line.contains("move down"))
            .unwrap_or_else(|| panic!("no `move down` line in\n{text}"));
        let row = &line[line.find(" move down").unwrap()..];
        let keys = line[..line.len() - row.len()].rsplit('|').next().unwrap();
        assert!(keys.contains("<C-n>"), "{line}");
        assert!(!keys.contains('j'), "{line}");
    }
}
