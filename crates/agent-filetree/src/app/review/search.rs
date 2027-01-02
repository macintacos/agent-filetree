//! Finding text in a review's diff: among the lines, the files' names and the comments that show.

use agent_filetree::keymap::Keymap;
use agent_filetree::review::Suggestion;
use crossterm::event::KeyEvent;

use super::document::Spot;
use super::{DocRowKind, Review};
use crate::app::prompt::{self, Edit, Prompt, Query};
use crate::app::step::Direction;

#[derive(Debug, Default)]
pub struct Search {
    prompt: Prompt,
    /// What the cursor was on when the prompt opened, and its line of the screen.
    from: Option<(Spot, usize)>,
    /// The first row of each line, name or comment that matches.
    matches: Vec<usize>,
}

impl Search {
    /// Whether the prompt has the keys.
    pub(super) fn is_open(&self) -> bool {
        self.prompt.is_open()
    }
}

impl Review {
    /// The search, its prompt open while it is typed.
    pub fn search_prompt(&self) -> &Prompt {
        &self.search.prompt
    }

    /// Which match the cursor is on, 0 when on none, and how many there are; `None` without a search.
    pub fn match_count(&self) -> Option<(usize, usize)> {
        if !matches!(self.search.prompt.query(), Query::Valid(_)) {
            return None;
        }
        let cursor = self.cursor_rows().start;
        let nth = self.search.matches.iter().position(|row| *row == cursor);

        Some((nth.map_or(0, |nth| nth + 1), self.search.matches.len()))
    }

    pub(super) fn open_search(&mut self) {
        self.search = Search {
            from: self.pin(),
            ..Search::default()
        };
        self.search.prompt.open();
    }

    /// Takes the keys from the prompt, keeping what it found.
    pub(super) fn close_search_prompt(&mut self) {
        self.search.prompt.close();
    }

    /// Ends the search, and says whether there was one.
    pub(super) fn clear_search(&mut self) -> bool {
        let had_search = !matches!(self.search.prompt.query(), Query::Empty);
        self.search = Search::default();

        had_search
    }

    /// Applies `key` to the open prompt. The cursor goes to the first match from where the search
    /// started, and back there when it is given up.
    pub(super) fn type_in_search(&mut self, key: &KeyEvent, keymap: &Keymap) {
        match prompt::edit(&mut self.search.prompt, key, keymap) {
            Edit::Changed => {
                self.find_matches();
                self.go_to_start();
                let start = self.cursor_rows().start;
                let matches = &self.search.matches;
                let next = matches.iter().find(|row| **row >= start);
                if let Some(&row) = next.or_else(|| matches.first()) {
                    self.rest_on(row);
                }
            }
            Edit::Submitted => self.search.prompt.close(),
            Edit::Cleared => {
                self.go_to_start();
                self.clear_search();
            }
            Edit::FolderToggled | Edit::Ignored => {}
        }
    }

    fn go_to_start(&mut self) {
        if let Some((spot, line)) = self.search.from
            && let Some(row) = self.document.row_of(spot)
        {
            let len = self.document.rows().len();
            self.at = spot;
            self.view.move_to(row, len);
            self.view.hold(row, line, len);
        }
    }

    /// Finds the rows of the diff that match the search.
    pub(super) fn find_matches(&mut self) {
        let stops = self.document.stops().iter().copied();
        self.search.matches = match self.search.prompt.query() {
            Query::Valid(matcher) => stops
                .filter(|&row| {
                    let text = self.text_at(row);
                    text.is_some_and(|text| matcher.is_match(&text))
                })
                .collect(),
            Query::Empty | Query::Invalid => Vec::new(),
        };
    }

    /// What a search reads at `row`, the first of a spot.
    fn text_at(&self, row: usize) -> Option<String> {
        let shown = &self.document.rows()[row];
        let file = self.file(shown.file);
        match &shown.kind {
            DocRowKind::Name => Some(file.path.clone()),
            DocRowKind::Line(part) => Some(file.patch.lines.get(part.line)?.text.to_string()),
            DocRowKind::Card { .. } => match self.document.spot_at(row)? {
                Spot::Comment(id) => {
                    let remark = &self.notes.comment(id)?.remark;
                    let code = remark.suggestion.as_ref().and_then(Suggestion::code);
                    Some(format!("{}\n{}", remark.body, code.unwrap_or_default()))
                }
                Spot::Name(_) | Spot::Line { .. } => None,
            },
            DocRowKind::Blank | DocRowKind::Bare => None,
        }
    }

    /// Goes `count` matches on or back, from the last to the first.
    pub(super) fn step_match(&mut self, direction: Direction, count: usize) {
        let matches = &self.search.matches;
        if matches.is_empty() {
            return;
        }

        let cursor = self.cursor_rows().start;
        let len = matches.len();
        let index = match direction {
            Direction::Next => matches.partition_point(|row| *row <= cursor) + count - 1,
            Direction::Prev => matches.partition_point(|row| *row < cursor) + len - (count % len),
        };
        self.rest_on(matches[index % len]);
    }
}
