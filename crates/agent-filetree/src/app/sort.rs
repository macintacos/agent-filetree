//! Choosing the order the tree lists each folder in.

use agent_filetree::keymap::Action;
use agent_filetree::tree::SortOrder;

use super::{App, Flow};

pub(super) const SORT_BY_NAME: Action = Action {
    name: "sort_by_name",
    default_keys: &["on"],
    group: "Sort",
    description: "sort by name",
};
pub(super) const SORT_BY_GIT_STATUS: Action = Action {
    name: "sort_by_git_status",
    default_keys: &["og"],
    group: "Sort",
    description: "sort by git status",
};
pub(super) const SORT_BY_MODIFIED: Action = Action {
    name: "sort_by_modified",
    default_keys: &["om"],
    group: "Sort",
    description: "sort by modified",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&SORT_BY_NAME, &SORT_BY_GIT_STATUS, &SORT_BY_MODIFIED];

/// Performs `action` when it is one of this module's.
pub(super) fn perform(app: &mut App, action: &Action) -> Option<Flow> {
    let order = match action {
        a if a == &SORT_BY_NAME => SortOrder::Name,
        a if a == &SORT_BY_GIT_STATUS => SortOrder::GitStatus,
        a if a == &SORT_BY_MODIFIED => SortOrder::Modified,
        _ => return None,
    };

    app.tree.set_sort(order);
    app.refresh_rows(app.cursor_node());

    Some(Flow::Redraw)
}
