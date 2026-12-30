//! The prompt line shared by the footer's `/` and the palettes' filter lines, and the name
//! search's status.

use std::ffi::OsStr;
use std::path::Path;

use agent_filetree::keymap::Action;
use agent_filetree::search::Syntax;
use agent_filetree::theme::{self, Ink};
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;

use crate::app::{App, Prompt, Query, SEARCH_FOLDER, SEARCH_REGEX, Target};
use crate::ui::{cut_end, printable, saturate};

/// The blank columns between two parts of a prompt line's status.
const PART_GAP: u16 = 2;

/// The fewest cells a kept search's query is cut to, its sigil and the ellipsis included.
const LEAST_QUERY: usize = 6;

/// The name search's sigil.
pub(super) const SIGIL: &str = "/";

/// A prompt's sigil and text on the left; its status parts right-aligned. Too narrow a line drops
/// the offers of options that are off first, then the other parts from the left.
#[derive(Debug)]
pub(super) struct PromptLine<'a> {
    pub sigil: &'static str,
    /// Shows after the sigil until the user types.
    pub hint: Span<'static>,
    pub prompt: &'a Prompt,
    pub status: Vec<Part>,
}

/// A part of a prompt line's status.
#[derive(Debug)]
pub(super) struct Part {
    text: Span<'static>,
    /// What a click on it does.
    action: Option<&'static Action>,
    /// It only offers an option that is off, so it gives way before the other parts.
    is_offer: bool,
}

impl From<Span<'static>> for Part {
    fn from(text: Span<'static>) -> Self {
        Self {
            text,
            action: None,
            is_offer: false,
        }
    }
}

impl PromptLine<'_> {
    /// Where the terminal cursor goes: after the query, while the prompt is open.
    pub fn cursor(&self, area: Rect) -> Option<Position> {
        if !self.prompt.is_open() || area.is_empty() {
            return None;
        }
        let x = area
            .x
            .saturating_add(saturate(Line::from(self.query()).width()))
            .min(area.right() - 1);
        Some(Position::new(x, area.y))
    }

    /// The cells in `area` of each part that a click acts on.
    pub fn targets(&self, area: Rect) -> Vec<(Rect, Target)> {
        self.placed(area)
            .into_iter()
            .filter_map(|(cells, part)| Some((cells, Target::Key(part.action?))))
            .collect()
    }

    fn query(&self) -> String {
        format!(
            "{}{}",
            self.sigil,
            printable(OsStr::new(self.prompt.text()))
        )
    }

    /// The query, or the hint after its sigil while there is none.
    fn text(&self) -> Line<'static> {
        let mut text = Line::from(self.query());
        if self.prompt.text().is_empty() {
            text.push_span(self.hint.clone());
        }
        text
    }

    /// The status parts that fit in `area` beside the text, each with its cells.
    fn placed(&self, area: Rect) -> Vec<(Rect, &Part)> {
        let room = usize::from(area.width).saturating_sub(self.text().width() + 1);
        let mut parts: Vec<&Part> = self.status.iter().collect();
        while !parts.is_empty() && width_apart(&parts) > room {
            let first_to_go = parts.iter().position(|part| part.is_offer).unwrap_or(0);
            parts.remove(first_to_go);
        }

        let mut x = area.right() - saturate(width_apart(&parts));
        parts
            .into_iter()
            .map(|part| {
                let width = saturate(part.text.width());
                let cells = Rect { x, width, ..area };
                x += width + PART_GAP;
                (cells, part)
            })
            .collect()
    }
}

/// The columns `parts` take, [`PART_GAP`] apart.
fn width_apart(parts: &[&Part]) -> usize {
    let gaps = usize::from(PART_GAP) * parts.len().saturating_sub(1);
    let texts: usize = parts.iter().map(|part| part.text.width()).sum();

    texts + gaps
}

/// The options of `prompt`: `regex` and `in <folder>/` while they are on. While the prompt is open
/// an option that is off shows too, and a click turns either on or off.
pub(super) fn options(app: &App, prompt: &Prompt) -> Vec<Part> {
    let dim = app.shades().ink(Ink::Dim);
    let folder = prompt.folder().and_then(Path::file_name);
    let options = [
        (
            &SEARCH_REGEX,
            (prompt.syntax() == Syntax::Regex).then(|| "regex".to_owned()),
            Some(".*"),
        ),
        (
            &SEARCH_FOLDER,
            folder.map(|name| format!("in {}/", printable(name))),
            app.folder_to_search().map(|_| app.glyphs().one_folder),
        ),
    ];

    options
        .into_iter()
        .filter_map(|(action, on, off)| {
            let is_open = prompt.is_open();
            let is_offer = on.is_none();
            let text = match on {
                Some(on) => Span::styled(on, theme::OPTION_ON),
                None => Span::styled(off.filter(|_| is_open)?, dim),
            };

            Some(Part {
                text,
                action: is_open.then_some(action),
                is_offer,
            })
        })
        .collect()
}

/// The name search's options and match status.
pub(super) fn search_status(app: &App) -> Vec<Part> {
    let mut parts = options(app, app.search().prompt());
    let status = match_status(app, |count| match count {
        0 => "no matches".to_owned(),
        1 => "1 match".to_owned(),
        n => format!("{n} matches"),
    });
    parts.extend(status.map(Part::from));

    parts
}

/// Which match of a review's search the cursor is on, and how many there are.
pub(super) fn review_status(app: &App) -> Vec<Part> {
    let review = app.review();
    let quiet = app.shades().ink(Ink::Quiet);
    let status = match (review.match_count(), review.search_prompt().query()) {
        (Some((_, 0)), _) => Span::styled("no matches", quiet),
        (Some((0, 1)), _) => Span::styled("1 match", quiet),
        (Some((0, count)), _) => Span::styled(format!("{count} matches"), quiet),
        (Some((nth, count)), _) => Span::styled(format!("{nth} of {count}"), quiet),
        (None, Query::Invalid) => Span::styled("invalid regex", theme::ERROR),
        (None, _) => return Vec::new(),
    };

    vec![status.into()]
}

/// A review's search that is no longer typed, such as `/lock  2 of 5`.
pub(super) fn kept_in_review(app: &App) -> Option<Line<'static>> {
    let prompt = app.review().search_prompt();
    if prompt.is_open() {
        return None;
    }
    let status = review_status(app).pop()?;
    let query = format!("{SIGIL}{}", printable(OsStr::new(prompt.text())));

    Some(Line::from(vec![query.into(), Span::raw("  "), status.text]))
}

/// The kept search, such as `/ses 4`, its query cut so the whole takes about `width` cells; `None`
/// when there is none or its prompt is open.
pub(super) fn kept(app: &App, width: usize) -> Option<Line<'static>> {
    let prompt = app.search().prompt();
    if prompt.is_open() {
        return None;
    }
    let status = match_status(app, |count| count.to_string())?;

    let query = format!("{SIGIL}{}", printable(OsStr::new(prompt.text())));
    let room = width.saturating_sub(1 + status.width()).max(LEAST_QUERY);
    let query = cut_end(&query, room, app.glyphs().ellipsis);

    Some(Line::from(vec![query.into(), Span::raw(" "), status]))
}

/// How many names match, as `word` says it once every name is checked, or why none can; `None`
/// before a query.
fn match_status(app: &App, word: impl Fn(usize) -> String) -> Option<Span<'static>> {
    let search = app.search();
    let count = search.match_count();
    let text = match search.prompt().query() {
        Query::Empty => return None,
        Query::Invalid => return Some(Span::styled("invalid regex", theme::ERROR)),
        Query::Valid(_) if search.is_done() => word(count),
        Query::Valid(_) => format!("{} {count}", app.glyphs().pending),
    };

    Some(Span::styled(text, app.shades().ink(Ink::Quiet)))
}

impl Widget for PromptLine<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        self.text().render(area, buf);
        for (cells, part) in self.placed(area) {
            (&part.text).render(cells, buf);
        }
    }
}

#[cfg(test)]
mod tests {
    use agent_filetree::search::Found;
    use agent_filetree::theme::Ink;
    use crossterm::event::{Event, KeyCode, KeyEvent};
    use ratatui::backend::Backend;

    use super::PromptLine;
    use crate::app::{App, AppEvent, flow_for_event, flow_for_input};
    use crate::test_fs;
    use crate::ui::tests::{render, render_sized, row_text, typed, van_helsing_shades};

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
    fn an_option_that_is_on_outlasts_the_offer_of_one_that_is_off() {
        let mut app = typed("j/<C-r>co.e");
        found(&mut app, &["crates/core"], true);

        let widths_and_ends = [
            (25, "regex  dir  1 match"),
            (24, "regex  1 match"),
            (19, "1 match"),
        ];

        for (width, end) in widths_and_ends {
            let terminal = render_sized(&mut app, width, 12);
            let line = row_text(&terminal, 11);
            assert_eq!(
                line.trim_start_matches("/co.e").trim_start(),
                end,
                "{width}"
            );
        }
    }

    #[test]
    fn an_option_that_is_off_is_dimmer_than_the_match_count() {
        let mut app = typed("j/co.e");
        app.set_shades(&van_helsing_shades());
        found(&mut app, &["crates/core"], true);

        let terminal = render(&mut app);

        let line = row_text(&terminal, 11);
        for (text, ink) in [(".*", Ink::Dim), ("dir", Ink::Dim), ("1 match", Ink::Quiet)] {
            let x = u16::try_from(line.find(text).unwrap()).unwrap();
            let colour = terminal.backend().buffer()[(x, 11)].fg;
            assert_eq!(colour, app.shades().ink(ink), "{text}");
        }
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
