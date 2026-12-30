//! The keys the palettes share: moving over the results in all three, and returning to the
//! filter line and closing from the results in `?` and `g/`. Also their `[palette]` section.

use std::num::NonZeroUsize;

use agent_filetree::config::Section;
use agent_filetree::keymap::{Action, Fired, Keymap, Pending};
use agent_filetree::tree::Fs;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde::Deserialize;

use super::jump::Offer;
use super::navigate::{BOTTOM, DOWN, TOP, UP, move_view};
use super::search::SEARCH;
use super::view::{Direction, View};
use super::{App, Flow, HELP, QUIT};

/// `[palette]`: whether a blank row goes above and below a palette's filter line.
#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct PaletteSection {
    pub spacing: bool,
}

impl Section for PaletteSection {
    const NAME: &'static str = "palette";
}

impl App {
    /// The blank rows `[palette] spacing` puts above and below a palette's filter line.
    pub fn palette_gap(&self) -> u16 {
        u16::from(self.sections.palette.spacing)
    }
}

impl App {
    /// Whether a palette or the menu is on screen. The picker that `zi` opens has the keys at once
    /// but shows only when its folders are ranked, so with none to list nothing flashes by.
    pub fn is_palette_shown(&self) -> bool {
        let is_ranking = self
            .jump
            .as_ref()
            .is_some_and(|jump| jump.offer() == &Offer::Ranking);

        self.is_palette_open() && !is_ranking
    }

    /// Whether a palette's list covers the tree. Until its first hits, `g/` draws only its query
    /// line, over the tree.
    pub fn is_list_shown(&self) -> bool {
        let has_hits = self.grep.list().is_some_and(|list| !list.hits().is_empty());

        self.is_palette_shown() && (self.help.is_some() || self.jump.is_some() || has_hits)
    }

    /// For each of the open list's lines from the first one shown, its index when a click runs it.
    pub fn palette_items(&mut self) -> Vec<Option<usize>> {
        let Some(list) = self.open_list() else {
            return Vec::new();
        };
        let items: Vec<_> = (list.view.offset()..list.lines.len())
            .map(|line| list.lines.has_stop(line).then_some(line))
            .collect();

        let can_click = |index: &usize| {
            self.help
                .as_ref()
                .is_none_or(|help| self.can_run_line(&help.lines()[*index]))
        };
        items
            .into_iter()
            .map(|item| item.filter(can_click))
            .collect()
    }

    fn open_list(&mut self) -> Option<List<'_>> {
        if let Some(help) = &mut self.help {
            Some(help.list())
        } else if let Some(jump) = &mut self.jump {
            Some(jump.palette_list())
        } else {
            self.grep.palette_list()
        }
    }

    /// Does what a click on the open list's line at `index` does: what `<CR>` does there.
    pub(super) fn click_item(&mut self, index: usize, fs: &impl Fs) -> Flow {
        if self.menu.is_some() {
            self.run_item(index, fs)
        } else if self.help.is_some() {
            self.run_sheet_row(index, fs)
        } else if self.jump.is_some() {
            self.pick_place(index, fs)
        } else {
            self.open_hit_at(index, fs)
        }
    }

    /// Scrolls the open list, leaving its cursor where it is.
    pub(super) fn wheel_list(&mut self, direction: Direction, rows: usize) -> Flow {
        let Some(list) = self.open_list() else {
            return Flow::Continue;
        };
        let before = list.view.offset();
        list.view.wheel(direction, rows, list.lines.len());

        if list.view.offset() == before {
            Flow::Continue
        } else {
            Flow::Redraw
        }
    }
}

/// The lines of a palette's list that its cursor can be on.
#[derive(Debug, Clone, Copy)]
pub(super) enum Lines<'a> {
    /// Every one of so many.
    All(usize),
    /// Those at these indices, in order, of so many. The rest are headings and blanks.
    At(&'a [usize], usize),
}

impl Lines<'_> {
    fn len(self) -> usize {
        match self {
            Lines::All(len) | Lines::At(_, len) => len,
        }
    }

    /// How many lines the cursor can be on.
    fn stops(self) -> usize {
        match self {
            Lines::All(len) => len,
            Lines::At(stops, _) => stops.len(),
        }
    }

    /// The index of the `nth` line the cursor can be on, or of the last one.
    fn stop(self, nth: usize) -> usize {
        match self {
            Lines::All(len) => nth.min(len.saturating_sub(1)),
            Lines::At(stops, _) => stops.get(nth).or(stops.last()).copied().unwrap_or(0),
        }
    }

    /// How many lines the cursor can be on come before `line`.
    fn stops_before(self, line: usize) -> usize {
        match self {
            Lines::All(_) => line,
            Lines::At(stops, _) => stops.partition_point(|&stop| stop < line),
        }
    }

    fn has_stop(self, line: usize) -> bool {
        self.stop(self.stops_before(line)) == line
    }
}

/// A palette's results: the view over them, and the lines they take.
#[derive(Debug)]
pub(super) struct List<'a> {
    view: &'a mut View,
    lines: Lines<'a>,
}

/// What a key did while the results hold the keys.
#[derive(Debug)]
pub(super) enum Pressed {
    Moved,
    /// The filter line takes the keys.
    Filter,
    Close,
    /// An action the palettes don't share.
    Fired(Fired),
    Ignored,
}

impl<'a> List<'a> {
    pub(super) fn new(view: &'a mut View, lines: Lines<'a>) -> Self {
        Self { view, lines }
    }

    /// Records how many lines show, scrolling so the cursor stays on screen.
    pub(super) fn set_height(&mut self, rows: usize) {
        self.view.set_height(rows, self.lines.len());
        self.show_heading();
    }

    /// Keeps the cursor on its line after more lines came, or on the last when there are fewer.
    pub(super) fn settle(&mut self) {
        let cursor = self.view.cursor();
        if cursor < self.lines.len() && self.lines.has_stop(cursor) {
            self.view.keep(cursor, self.lines.len());
        } else {
            self.move_to_stop(self.lines.stops_before(cursor));
        }
    }

    pub(super) fn move_to_first(&mut self) {
        self.move_to_stop(0);
    }

    pub(super) fn move_to_stop(&mut self, nth: usize) {
        self.view.move_to(self.lines.stop(nth), self.lines.len());
        self.show_heading();
    }

    /// Scrolls to the heading right above the cursor, if one is there.
    fn show_heading(&mut self) {
        if let Some(above) = self.view.cursor().checked_sub(1)
            && !self.lines.has_stop(above)
        {
            self.view.lead_with(above, self.lines.len());
        }
    }

    /// Moves or scrolls when `action` is a Move action, and says whether it was one. A count
    /// counts only lines the cursor can be on.
    pub(super) fn go(&mut self, action: &Action, count: Option<NonZeroUsize>) -> bool {
        let step = count.map_or(1, NonZeroUsize::get);
        let before = self.view.cursor();
        let nth = self.lines.stops_before(before);
        let nth = match action {
            a if a == &DOWN => nth.saturating_add(step),
            a if a == &UP => nth.saturating_sub(step),
            a if a == &TOP => step - 1,
            a if a == &BOTTOM => count.map_or(self.lines.stops(), |_| step - 1),
            _ => {
                if !move_view(self.view, self.lines.len(), action, count) {
                    return false;
                }
                let after = self.view.cursor();
                if self.lines.has_stop(after) {
                    return true;
                }

                let below = self.lines.stops_before(after);
                if after < before {
                    below.saturating_sub(1)
                } else {
                    below
                }
            }
        };
        self.move_to_stop(nth);

        true
    }

    /// Applies `key` through the keymap while the results hold the keys. `<Esc>` is fixed, and
    /// `<Down>`, `<Up>`, `<C-n>` and `<C-p>` move where the keymap has no use for them.
    pub(super) fn press(
        &mut self,
        keymap: &Keymap,
        pending: &mut Pending,
        key: &KeyEvent,
    ) -> Pressed {
        self.press_by(|pending| keymap.press(pending, key), pending, key)
    }

    /// [`Self::press`] where `fire` reads the key in place of the keymap's keys for the tree.
    pub(super) fn press_by(
        &mut self,
        fire: impl FnOnce(&mut Pending) -> Option<Fired>,
        pending: &mut Pending,
        key: &KeyEvent,
    ) -> Pressed {
        if key.code == KeyCode::Esc && pending.is_empty() {
            return Pressed::Close;
        }

        match fire(pending) {
            Some(Fired { action, .. }) if action == &HELP || action == &QUIT => Pressed::Close,
            Some(Fired { action, .. }) if action == &SEARCH => Pressed::Filter,
            Some(Fired { action, count }) => {
                if self.go(action, count) {
                    Pressed::Moved
                } else {
                    Pressed::Fired(Fired { action, count })
                }
            }
            None if pending.is_empty() && self.step_on_fixed_key(key) => Pressed::Moved,
            None => Pressed::Ignored,
        }
    }

    /// Moves the cursor on a key the focused filter has no use for, and says whether it did: a
    /// single key a Move action binds, then the fixed `<Down>`, `<Up>`, `<C-n>` and `<C-p>`.
    pub(super) fn step(&mut self, keymap: &Keymap, key: &KeyEvent) -> bool {
        keymap
            .press(&mut Pending::default(), key)
            .is_some_and(|fired| self.go(fired.action, None))
            || self.step_on_fixed_key(key)
    }

    /// Moves the cursor a row on `<Down>`, `<C-n>`, `<Up>` or `<C-p>`, and says whether `key`
    /// was one of them.
    fn step_on_fixed_key(&mut self, key: &KeyEvent) -> bool {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let action = match key.code {
            KeyCode::Down => &DOWN,
            KeyCode::Char('n') if ctrl => &DOWN,
            KeyCode::Up => &UP,
            KeyCode::Char('p') if ctrl => &UP,
            _ => return false,
        };

        self.go(action, None)
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use super::*;
    use crate::app::navigate::{HALF_PAGE_DOWN, HALF_PAGE_UP};

    /// Headings at 0 and 5, a blank at 4, and rows at the rest of ten lines.
    const STOPS: &[usize] = &[1, 2, 3, 6, 7, 8, 9];

    /// The cursor and the offset of a list `height` lines tall after each of `moves`.
    fn visits(height: usize, moves: &[(&'static Action, Option<usize>)]) -> Vec<(usize, usize)> {
        let mut view = View::new();
        List::new(&mut view, Lines::At(STOPS, 10)).move_to_first();
        List::new(&mut view, Lines::At(STOPS, 10)).set_height(height);

        moves
            .iter()
            .map(|(action, count)| {
                let count = count.and_then(NonZeroUsize::new);
                assert!(List::new(&mut view, Lines::At(STOPS, 10)).go(action, count));
                (view.cursor(), view.offset())
            })
            .collect()
    }

    #[test]
    fn the_cursor_steps_over_headings_and_blanks() {
        let cursors = |moves: &[_]| -> Vec<usize> {
            visits(10, moves)
                .into_iter()
                .map(|(cursor, _)| cursor)
                .collect()
        };

        assert_eq!(
            cursors(&[(&DOWN, None), (&DOWN, Some(2)), (&UP, None), (&UP, Some(9))]),
            [2, 6, 3, 1]
        );
        assert_eq!(
            cursors(&[(&BOTTOM, None), (&TOP, None), (&BOTTOM, Some(4))]),
            [9, 1, 6]
        );
    }

    #[test]
    fn half_a_page_never_stops_at_a_heading() {
        assert_eq!(
            visits(
                5,
                &[
                    (&HALF_PAGE_DOWN, None),
                    (&HALF_PAGE_DOWN, None),
                    (&HALF_PAGE_UP, None),
                    (&HALF_PAGE_UP, None),
                ]
            )
            .into_iter()
            .map(|(cursor, _)| cursor)
            .collect::<Vec<_>>(),
            [3, 6, 3, 1]
        );
    }

    #[test]
    fn the_heading_over_the_cursor_shows_with_it() {
        assert_eq!(visits(3, &[(&TOP, None)]), [(1, 0)]);
        assert_eq!(
            visits(3, &[(&BOTTOM, None), (&UP, Some(3))]),
            [(9, 7), (6, 5)]
        );
        assert_eq!(
            visits(1, &[(&BOTTOM, None), (&UP, Some(3))]),
            [(9, 9), (6, 6)]
        );
    }
}
