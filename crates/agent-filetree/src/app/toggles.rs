//! The title row's toggles and the key action each runs, and showing and hiding the tree's
//! details: those of its Modified, Lines and Size columns that `[tree] columns` allows.

use agent_filetree::keymap::Action;
use agent_filetree::tree::SortOrder;

use super::feed::TOGGLE_FEED;
use super::folds::{COLLAPSE_ALL, EXPAND_ALL};
use super::preview::TOGGLE_PREVIEW;
use super::shimmer::TOGGLE_AUTO_COLLAPSE;
use super::sort::{SORT_BY_GIT_STATUS, SORT_BY_MODIFIED, SORT_BY_NAME};
use super::{App, Flow};

const TOGGLE_DETAILS: Action = Action {
    name: "toggle_details",
    default_keys: &["I"],
    group: "Tree",
    description: "show or hide details: size, lines, age",
};

/// A toggle in the title row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toggle {
    Sort,
    Folds,
    AutoCollapse,
    Preview,
    Feed,
    Details,
}

impl Toggle {
    /// Left to right.
    pub const ALL: [Toggle; 6] = [
        Toggle::Sort,
        Toggle::Folds,
        Toggle::AutoCollapse,
        Toggle::Preview,
        Toggle::Feed,
        Toggle::Details,
    ];
    /// The cells each takes: its glyph, then a blank one that also takes its clicks.
    pub const CELLS: u16 = 2;

    /// The key action a click runs now.
    pub fn action(self, app: &App) -> &'static Action {
        match self {
            Toggle::Sort => match app.tree.sort() {
                SortOrder::Name => &SORT_BY_GIT_STATUS,
                SortOrder::GitStatus => &SORT_BY_MODIFIED,
                SortOrder::Modified => &SORT_BY_NAME,
            },
            Toggle::Folds if app.tree.has_open_folder() => &COLLAPSE_ALL,
            Toggle::Folds => &EXPAND_ALL,
            Toggle::AutoCollapse => &TOGGLE_AUTO_COLLAPSE,
            Toggle::Preview => &TOGGLE_PREVIEW,
            Toggle::Feed => &TOGGLE_FEED,
            Toggle::Details => &TOGGLE_DETAILS,
        }
    }
}

/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&TOGGLE_DETAILS];

/// Performs `action` when it is this module's: shows the details, or hides them.
pub(super) fn perform(app: &mut App, action: &Action) -> Option<Flow> {
    if action != &TOGGLE_DETAILS {
        return None;
    }
    app.details_shown = !app.details_shown;

    Some(Flow::Redraw)
}
