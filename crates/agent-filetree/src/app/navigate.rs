//! Moving the cursor and scrolling the tree view.

use std::num::NonZeroUsize;

use agent_filetree::keymap::Action;

use super::{App, Flow};

pub const DOWN: Action = Action {
    name: "down",
    default_keys: &["j"],
    group: "Move",
    description: "move down",
};
pub const UP: Action = Action {
    name: "up",
    default_keys: &["k"],
    group: "Move",
    description: "move up",
};
pub const TOP: Action = Action {
    name: "top",
    default_keys: &["gg"],
    group: "Move",
    description: "go to the first row",
};
pub const BOTTOM: Action = Action {
    name: "bottom",
    default_keys: &["G"],
    group: "Move",
    description: "go to the last row",
};
pub const HALF_PAGE_DOWN: Action = Action {
    name: "half_page_down",
    default_keys: &["<C-d>"],
    group: "Move",
    description: "half a page down",
};
pub const HALF_PAGE_UP: Action = Action {
    name: "half_page_up",
    default_keys: &["<C-u>"],
    group: "Move",
    description: "half a page up",
};
pub const SCROLL_DOWN: Action = Action {
    name: "scroll_down",
    default_keys: &["<C-e>"],
    group: "Move",
    description: "scroll down",
};
pub const SCROLL_UP: Action = Action {
    name: "scroll_up",
    default_keys: &["<C-y>"],
    group: "Move",
    description: "scroll up",
};
/// The key actions this module performs.
pub const ACTIONS: &[&Action] = &[
    &DOWN,
    &UP,
    &TOP,
    &BOTTOM,
    &HALF_PAGE_DOWN,
    &HALF_PAGE_UP,
    &SCROLL_DOWN,
    &SCROLL_UP,
];

/// Performs `action` when it is one of this module's, with `count` applied as a row count.
pub(super) fn perform(app: &mut App, action: &Action, count: Option<NonZeroUsize>) -> Option<Flow> {
    let n = count.map(NonZeroUsize::get);
    let half_page = n.unwrap_or((app.viewport / 2).max(1));
    match action {
        a if a == &DOWN => app.cursor = app.cursor.saturating_add(n.unwrap_or(1)),
        a if a == &UP => app.cursor = app.cursor.saturating_sub(n.unwrap_or(1)),
        a if a == &TOP => app.cursor = n.map_or(0, |row| row - 1),
        a if a == &BOTTOM => app.cursor = n.map_or(usize::MAX, |row| row - 1),
        a if a == &HALF_PAGE_DOWN => {
            app.offset = app.offset.saturating_add(half_page).min(app.max_offset());
            app.cursor = app.cursor.saturating_add(half_page);
        }
        a if a == &HALF_PAGE_UP => {
            app.offset = app.offset.saturating_sub(half_page);
            app.cursor = app.cursor.saturating_sub(half_page);
        }
        a if a == &SCROLL_DOWN => {
            app.offset = app
                .offset
                .saturating_add(n.unwrap_or(1))
                .min(app.max_offset());
            app.cursor = app.cursor.max(app.offset);
        }
        a if a == &SCROLL_UP => {
            app.offset = app.offset.saturating_sub(n.unwrap_or(1));
            app.cursor = app.cursor.min(app.offset + app.viewport - 1);
        }
        _ => return None,
    }

    app.keep_cursor_in_view();

    Some(Flow::Redraw)
}

impl App {
    /// Records how many rows the tree view shows, scrolling so the cursor stays on screen.
    pub fn set_viewport(&mut self, rows: usize) {
        self.viewport = rows.max(1);
        self.keep_cursor_in_view();
    }

    /// The largest offset that leaves no blank space below the last row.
    fn max_offset(&self) -> usize {
        self.rows.len().saturating_sub(self.viewport)
    }

    /// Clamps the cursor to the rows, then scrolls the least needed to show it.
    fn keep_cursor_in_view(&mut self) {
        self.cursor = self.cursor.min(self.rows.len().saturating_sub(1));
        self.offset = self
            .offset
            .min(self.cursor)
            .max((self.cursor + 1).saturating_sub(self.viewport))
            .min(self.max_offset());
    }
}
