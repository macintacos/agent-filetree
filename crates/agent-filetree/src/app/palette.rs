//! The keys the palettes share: moving over the results in all three, and returning to the
//! filter line and closing from the results in `?` and `g/`. Also their `[palette]` section.

use agent_filetree::config::Section;
use agent_filetree::keymap::{Action, Fired, Keymap, Pending};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde::Deserialize;

use super::navigate::{DOWN, UP, move_view};
use super::search::SEARCH;
use super::view::View;
use super::{App, HELP, QUIT};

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

/// A palette's results: the view over them, and how many there are.
#[derive(Debug)]
pub(super) struct List<'a> {
    view: &'a mut View,
    len: usize,
}

/// What a key did while the results hold the keys.
#[derive(Debug)]
pub(super) enum Pressed {
    Moved,
    /// The filter line takes the keys.
    Filter,
    Close,
    /// An action the palettes don't share.
    Fired(&'static Action),
    Ignored,
}

impl<'a> List<'a> {
    pub(super) fn new(view: &'a mut View, len: usize) -> Self {
        Self { view, len }
    }

    /// Records how many rows show, scrolling so the cursor stays on screen.
    pub(super) fn set_height(&mut self, rows: usize) {
        self.view.set_height(rows, self.len);
    }

    pub(super) fn move_to_first(&mut self) {
        self.view.move_to(0, self.len);
    }

    /// Applies `key` through the keymap while the results hold the keys. `<Esc>` is fixed, and
    /// `<Down>`, `<Up>`, `<C-n>` and `<C-p>` move where the keymap has no use for them.
    pub(super) fn press(
        &mut self,
        keymap: &Keymap,
        pending: &mut Pending,
        key: &KeyEvent,
    ) -> Pressed {
        if key.code == KeyCode::Esc && pending.is_empty() {
            return Pressed::Close;
        }

        match keymap.press(pending, key) {
            Some(Fired { action, .. }) if action == &HELP || action == &QUIT => Pressed::Close,
            Some(Fired { action, .. }) if action == &SEARCH => Pressed::Filter,
            Some(Fired { action, count }) => {
                if move_view(self.view, self.len, action, count) {
                    Pressed::Moved
                } else {
                    Pressed::Fired(action)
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
            .is_some_and(|fired| move_view(self.view, self.len, fired.action, None))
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

        move_view(self.view, self.len, action, None)
    }
}
