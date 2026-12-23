//! The prompt line shared by the footer's `/` and the palettes' filter lines, and the name
//! search's status.

use std::ffi::OsStr;

use agent_filetree::search::Syntax;
use agent_filetree::theme::{self, Glyphs};
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;

use crate::app::{Prompt, Query, Search};
use crate::ui::printable;

/// A prompt's sigil and text on the left; its status parts right-aligned, two spaces apart.
#[derive(Debug)]
pub(super) struct PromptLine<'a> {
    pub sigil: &'static str,
    /// Shows after the sigil until the user types.
    pub hint: Span<'static>,
    pub prompt: &'a Prompt,
    pub status: Vec<Span<'static>>,
}

impl PromptLine<'_> {
    /// Where the terminal cursor goes: after the query, while the prompt is open.
    pub fn cursor(&self, area: Rect) -> Option<Position> {
        if !self.prompt.is_open() || area.is_empty() {
            return None;
        }
        let width = u16::try_from(Line::from(self.query()).width()).unwrap_or(u16::MAX);
        let x = area.x.saturating_add(width).min(area.right() - 1);
        Some(Position::new(x, area.y))
    }

    fn query(&self) -> String {
        format!(
            "{}{}",
            self.sigil,
            printable(OsStr::new(self.prompt.text()))
        )
    }
}

/// The prompt's flags: `regex` and `in <folder>/`, muted.
pub(super) fn flags(prompt: &Prompt) -> Vec<Span<'static>> {
    let mut parts = Vec::new();
    if prompt.syntax() == Syntax::Regex {
        parts.push(Span::styled("regex", theme::MUTED));
    }
    if let Some(name) = prompt.folder().and_then(|folder| folder.file_name()) {
        let folder = format!("in {}/", printable(name));
        parts.push(Span::styled(folder, theme::MUTED));
    }
    parts
}

/// The name search's flags and match status.
pub(super) fn search_status(search: &Search, glyphs: &Glyphs) -> Vec<Span<'static>> {
    let mut parts = flags(search.prompt());
    let match_status = match search.prompt().query() {
        Query::Empty => None,
        Query::Invalid => Some(Span::styled("invalid regex", theme::ERROR)),
        Query::Valid(_) => Some(match search.match_count() {
            n if !search.is_done() => Span::styled(format!("{} {n}", glyphs.pending), theme::MUTED),
            0 => Span::styled("no matches", theme::MUTED),
            1 => Span::styled("1 match", theme::MUTED),
            n => Span::styled(format!("{n} matches"), theme::MUTED),
        }),
    };
    parts.extend(match_status);
    parts
}

impl Widget for PromptLine<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let mut query = Line::from(self.query());
        if self.prompt.text().is_empty() {
            query.push_span(self.hint);
        }
        let mut status = Line::default();
        for (i, part) in self.status.into_iter().enumerate() {
            if i > 0 {
                status.push_span("  ");
            }
            status.push_span(part);
        }
        let query_width = query.width();
        query.render(area, buf);

        let status_width = status.width();
        if query_width + 1 + status_width <= usize::from(area.width) {
            status.right_aligned().render(area, buf);
        }
    }
}

#[cfg(test)]
mod tests {
    use agent_filetree::search::Found;
    use crossterm::event::{Event, KeyCode, KeyEvent};
    use ratatui::backend::Backend;

    use super::PromptLine;
    use crate::app::{App, AppEvent, flow_for_event, flow_for_input};
    use crate::test_fs;
    use crate::ui::tests::{render, typed};

    fn found(app: &mut App, relative: &[&str], done: bool) {
        let job = app.take_search_job().unwrap();
        let paths = relative.iter().map(|p| app.root().join(p)).collect();
        let found = Found {
            generation: job.generation,
            paths,
            done,
        };
        flow_for_event(app, AppEvent::Found(found), &test_fs::fixture_fs());
    }

    #[test]
    fn draws_the_open_prompt_while_the_walk_runs() {
        let mut app = typed("/core");
        found(&mut app, &["crates/core", "crates/core/lib.rs"], false);

        let mut terminal = render(&mut app);

        insta::assert_snapshot!(terminal.backend());
        let cursor = terminal.backend_mut().get_cursor_position().unwrap();
        assert_eq!((cursor.x, cursor.y), (5, 11));
    }

    #[test]
    fn the_cursor_follows_a_wide_query() {
        let mut app = typed("/日本");

        let mut terminal = render(&mut app);

        let cursor = terminal.backend_mut().get_cursor_position().unwrap();
        assert_eq!((cursor.x, cursor.y), (5, 11));
    }

    #[test]
    fn draws_the_match_count_and_flags_once_done() {
        let mut app = typed("j/<C-r><C-f>co.e");
        found(&mut app, &["crates/core"], true);

        let terminal = render(&mut app);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn a_control_character_in_the_query_is_inert() {
        let mut app = typed("/a");
        let bell = Event::Key(KeyEvent::from(KeyCode::Char('\u{7}')));
        flow_for_input(&mut app, &bell, &test_fs::fixture_fs());
        assert_eq!(app.search().prompt().text(), "a\u{7}");

        let line = PromptLine {
            sigil: "/",
            hint: ratatui::text::Span::raw(""),
            prompt: app.search().prompt(),
            status: Vec::new(),
        };

        assert_eq!(line.query(), "/a");
    }

    #[test]
    fn draws_an_invalid_regex() {
        let mut app = typed("/<C-r>(");

        let terminal = render(&mut app);

        insta::assert_snapshot!(terminal.backend());
    }
}
