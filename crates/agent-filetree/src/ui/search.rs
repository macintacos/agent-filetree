//! The footer's search line: the `/` prompt and what the search has found.

use std::ffi::OsStr;

use agent_filetree::search::Syntax;
use agent_filetree::theme::{self, Glyphs};
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;

use crate::app::{Query, Search};
use crate::ui::printable;

/// The query on the left; its flags and match count right-aligned and muted.
#[derive(Debug)]
pub struct SearchLine<'a> {
    pub search: &'a Search,
    pub glyphs: &'static Glyphs,
}

impl SearchLine<'_> {
    /// Where the terminal cursor goes: after the query, while the prompt is open.
    pub fn cursor(&self, area: Rect) -> Option<Position> {
        if !self.search.is_open() || area.is_empty() {
            return None;
        }
        let width = u16::try_from(Line::from(self.query()).width()).unwrap_or(u16::MAX);
        let x = area.x.saturating_add(width).min(area.right() - 1);
        Some(Position::new(x, area.y))
    }

    fn query(&self) -> String {
        format!("/{}", printable(OsStr::new(self.search.text())))
    }

    fn status(&self) -> Line<'static> {
        let search = self.search;
        let mut parts = Vec::new();
        if search.syntax() == Syntax::Regex {
            parts.push(Span::styled("regex", theme::MUTED));
        }
        if let Some(name) = search.folder().and_then(|folder| folder.file_name()) {
            let folder = format!("in {}/", printable(name));
            parts.push(Span::styled(folder, theme::MUTED));
        }
        let match_status = match search.query() {
            Query::Empty => None,
            Query::Invalid => Some(Span::styled("invalid regex", theme::ERROR)),
            Query::Valid(_) => Some(match search.match_count() {
                n if !search.is_done() => {
                    Span::styled(format!("{} {n}", self.glyphs.pending), theme::MUTED)
                }
                0 => Span::styled("no matches", theme::MUTED),
                1 => Span::styled("1 match", theme::MUTED),
                n => Span::styled(format!("{n} matches"), theme::MUTED),
            }),
        };
        parts.extend(match_status);

        let mut spans = Vec::new();
        for (i, part) in parts.into_iter().enumerate() {
            if i > 0 {
                spans.push(Span::raw("  "));
            }
            spans.push(part);
        }
        Line::from(spans)
    }
}

impl Widget for SearchLine<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let query = Line::from(self.query());
        let status = self.status();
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
    use agent_filetree::keymap::KeySequence;
    use agent_filetree::search::Found;
    use crossterm::event::Event;
    use ratatui::backend::Backend;

    use crate::app::{App, AppEvent, flow_for_event, flow_for_input};
    use crate::test_fs;
    use crate::ui::tests::{app_with_config, render};

    fn typed(keys: &str) -> App {
        let fs = test_fs::fixture_fs();
        let mut app = app_with_config(test_fs::fixture(), "");
        let sequence: KeySequence = keys.parse().unwrap();
        for key in sequence.events() {
            flow_for_input(&mut app, &Event::Key(key), &fs);
        }
        app
    }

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
    fn draws_an_invalid_regex() {
        let mut app = typed("/<C-r>(");

        let terminal = render(&mut app);

        insta::assert_snapshot!(terminal.backend());
    }
}
