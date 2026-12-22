//! Showing and hiding the tree's details: its Modified, Lines and Size columns.

use agent_filetree::keymap::Action;

use super::{App, Flow};

const TOGGLE_DETAILS: Action = Action {
    name: "toggle_details",
    default_keys: &["I"],
    group: "Tree",
    description: "show or hide details: size, lines, age",
};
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
