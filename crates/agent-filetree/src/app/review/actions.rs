//! The keys of a review: its own, and what the tree's keys do there.

use std::num::NonZeroUsize;

use agent_filetree::git_diff::Change;
use agent_filetree::keymap::{Action, Fired};
use agent_filetree::tree::Fs;
use crossterm::event::KeyEvent;

use super::comments::{copy_place, saved_text, submit};
use super::document::Spot;
use super::{Fold, Group, Lines, List, Review, ReviewPart, SideRow, Stale};
use crate::app::changed::{NEXT_CHANGE, NEXT_CHANGED, PREV_CHANGE, PREV_CHANGED};
use crate::app::folds::{COLLAPSE_ALL, EXPAND_ALL, FOLD_CLOSE, FOLD_OPEN, FOLD_TOGGLE};
use crate::app::launch::{EDIT, ToEdit, ToEditKind};
use crate::app::look::{self, GO_TO_AGENT, LOOK};
use crate::app::marks::{CLEAR_MARKS, EXTEND_DOWN, EXTEND_UP, MARK, MARK_RANGE};
use crate::app::navigate::{CLOSE_NODE, DOWN, NEXT_SIBLING, OPEN, OPEN_PAGE, PREV_SIBLING, UP};
use crate::app::preview::SWITCH_REGION;
use crate::app::search::{SEARCH, SEARCH_NEXT, SEARCH_PREV};
use crate::app::step::Direction;
use crate::app::yank::YANK_RELATIVE;
use crate::app::{App, Flow, HELP, Help, Notice, QUIT, dispatch};

/// Opens the review, or leaves it.
pub const REVIEW: Action = Action {
    name: "review",
    default_keys: &["r"],
    description: "review the branch's changes, starting at the file or line you are on, or go back",
};
pub const COMMENT: Action = Action {
    name: "comment",
    default_keys: &["c"],
    description: "comment on the line, the selection or the file, opening the review if it is closed",
};
/// Comments with the code under the cursor, for the user to change into what it should be.
pub const SUGGEST: Action = Action {
    name: "suggest",
    default_keys: &["s"],
    description: "in a review: suggest code for the line or the selection",
};
const COMMENT_ON_FILE: Action = Action {
    name: "comment_on_file",
    default_keys: &["C"],
    description: "in a review: comment on the whole file",
};
pub const DELETE_COMMENT: Action = Action {
    name: "delete_comment",
    default_keys: &["d"],
    description: "in a review: delete the comment",
};
const NEXT_COMMENT: Action = Action {
    name: "next_comment",
    default_keys: &["]r"],
    description: "in a review: next comment",
};
const PREV_COMMENT: Action = Action {
    name: "prev_comment",
    default_keys: &["[r"],
    description: "in a review: previous comment",
};
pub const VIEWED: Action = Action {
    name: "viewed",
    default_keys: &["x"],
    description: "in a review: mark the file viewed and go to the next, or unmark it",
};
pub const SUBMIT: Action = Action {
    name: "submit_review",
    default_keys: &["S"],
    description: "in a review: hand the saved comments to the agent",
};
const RESTORE: Action = Action {
    name: "restore_comments",
    default_keys: &["u"],
    description: "in a review: bring back the comments submitted or deleted last",
};
const COPY_COMMENTS: Action = Action {
    name: "copy_comments",
    default_keys: &["Y"],
    description: "in a review: copy the saved comments",
};

/// The key actions this module performs outside a review.
pub(in crate::app) const ACTIONS: &[&Action] = &[&REVIEW, &COMMENT];
/// The actions of this module that only a review has keys for.
pub const REVIEW_ONLY: &[&Action] = &[
    &SUGGEST,
    &COMMENT_ON_FILE,
    &DELETE_COMMENT,
    &NEXT_COMMENT,
    &PREV_COMMENT,
    &VIEWED,
    &SUBMIT,
    &RESTORE,
    &COPY_COMMENTS,
];

/// Opens the review when `action` asks for that or for a comment. An open review takes every action
/// through [`perform_open`], so its own do nothing here.
pub(in crate::app) fn perform(app: &mut App, action: &Action) -> Option<Flow> {
    if action == &REVIEW {
        app.review_at_hand();
    } else if action == &COMMENT {
        app.comment_at_hand();
    } else {
        return REVIEW_ONLY.contains(&action).then_some(Flow::Continue);
    }

    Some(Flow::Redraw)
}

/// Takes `key` during a review: the box a comment is typed in, or one on its way, has it first, then
/// the search's prompt, then the keymap.
pub(in crate::app) fn type_key(app: &mut App, key: &KeyEvent, fs: &impl Fs) -> Flow {
    let keymap = &app.sections.keymap;
    let review = &mut app.review;

    if review.type_ahead(key) {
        return Flow::Redraw;
    }
    if review.editor.is_some() {
        review.type_in_editor(key);
        review.settle();
        return Flow::Redraw;
    }
    if review.search.is_open() {
        review.type_in_search(key, keymap);
        return Flow::Redraw;
    }

    let fired = keymap.press_in_review(&mut app.pending, key);

    fired.map_or(Flow::Continue, |fired| dispatch(app, &fired, fs))
}

/// Performs `fired` during a review; an action that means nothing there does nothing.
pub(in crate::app) fn perform_open(app: &mut App, fired: &Fired) -> Flow {
    let (action, count) = (fired.action, fired.count);
    app.review.stay();

    if [&QUIT, &REVIEW].contains(&action) {
        app.close_review();
    } else if action == &HELP {
        app.help = Some(Help::of_review(app));
    } else if [&LOOK, &GO_TO_AGENT].contains(&action) {
        // A look that is opened or closed from here is the review's to close.
        app.review.has_look |= action == &LOOK;
        look::perform(app, action);
    } else if action == &SUBMIT {
        submit(app);
    } else if action == &RESTORE {
        app.notice = Some(match app.review.bring_back() {
            0 => Notice::NothingToRestore,
            count => Notice::Restored(count),
        });
    } else if action == &SUGGEST {
        if !app.review.suggest_code() {
            app.notice = Some(Notice::NothingToReplace);
        }
    } else if action == &COPY_COMMENTS {
        copy_comments(app);
    } else if action == &YANK_RELATIVE {
        if let Some(spot) = app.review.subject() {
            copy_place(app, spot);
        }
    } else if action == &EDIT {
        app.edit();
    } else if !app.review.perform(action, count) {
        return Flow::Continue;
    }
    app.review.settle();

    Flow::Redraw
}

fn copy_comments(app: &mut App) {
    let count = app.review.saved_count();
    if count == 0 {
        app.notice = Some(Notice::NothingToSubmit {
            has_drafts: !app.review.comments().is_empty(),
        });
    } else if let Some(text) = saved_text(app) {
        app.clipboard = Some(text.into_bytes());
        app.notice = Some(Notice::CopiedComments(count));
    }
}

impl App {
    /// The file under the review's cursor, at its line or at the first one its comment is about.
    pub(in crate::app) fn reviewed_to_edit(&self) -> Option<ToEdit> {
        let review = &self.review;
        let index = review.subject_file()?;
        let (line, kind) = match review.subject()? {
            Spot::Comment(id) => {
                let anchor = review.comment(id)?.anchor.as_ref();
                let line = anchor.and_then(|anchor| NonZeroUsize::new(anchor.numbers().0));
                // `edit` there names the key that changes the comment.
                (line, ToEditKind::Other)
            }
            Spot::Name(_) | Spot::Line { .. } => (review.line_number(), ToEditKind::File),
        };
        let is_gone = review.file(index).change == Change::Deleted;

        Some(ToEdit {
            path: self.reviewed_path(index)?,
            line,
            kind: if is_gone { ToEditKind::Gone } else { kind },
        })
    }
}

impl Review {
    /// Performs an action that changes nothing outside the review, and says whether it was one.
    fn perform(&mut self, action: &Action, count: Option<NonZeroUsize>) -> bool {
        let steps = count.map_or(1, NonZeroUsize::get);
        let next = Direction::Next;
        let prev = Direction::Prev;

        match action {
            a if [&NEXT_CHANGE, &NEXT_SIBLING].contains(&a) => {
                self.in_diff(|it| it.go_to_change(next, steps));
            }
            a if [&PREV_CHANGE, &PREV_SIBLING].contains(&a) => {
                self.in_diff(|it| it.go_to_change(prev, steps));
            }
            a if a == &NEXT_CHANGED => self.in_diff(|it| it.step_file(next, steps)),
            a if a == &PREV_CHANGED => self.in_diff(|it| it.step_file(prev, steps)),
            a if a == &NEXT_COMMENT => self.in_diff(|it| it.step_comment(next, steps)),
            a if a == &PREV_COMMENT => self.in_diff(|it| it.step_comment(prev, steps)),
            a if a == &SEARCH => self.in_diff(Review::open_search),
            a if a == &SEARCH_NEXT => self.in_diff(|it| it.step_match(next, steps)),
            a if a == &SEARCH_PREV => self.in_diff(|it| it.step_match(prev, steps)),

            a if [&MARK, &MARK_RANGE].contains(&a) => self.in_diff(Review::toggle_selection),
            a if a == &EXTEND_DOWN => self.in_diff(|it| it.extend_selection(&DOWN, count)),
            a if a == &EXTEND_UP => self.in_diff(|it| it.extend_selection(&UP, count)),
            a if a == &CLEAR_MARKS => return self.give_up(),

            a if a == &COMMENT => {
                if let Some(spot) = self.subject() {
                    self.comment_on(spot);
                }
            }
            a if a == &COMMENT_ON_FILE => {
                if let Some(file) = self.subject_file() {
                    self.comment_on(Spot::Name(file));
                }
            }
            a if a == &DELETE_COMMENT => match self.subject() {
                Some(Spot::Comment(id)) => self.delete(id),
                _ => return false,
            },
            a if a == &VIEWED => self.toggle_viewed(),

            a if a == &FOLD_OPEN => self.fold_subject(|_| Fold::Open),
            a if a == &FOLD_CLOSE => self.fold_subject(|_| Fold::Closed),
            a if a == &FOLD_TOGGLE => self.fold_subject(Fold::flipped),
            a if a == &EXPAND_ALL => self.fold_all(Fold::Open),
            a if a == &COLLAPSE_ALL => self.fold_all(Fold::Closed),

            a if a == &SWITCH_REGION => self.switch_part(),
            a if a == &OPEN => self.go_in(|_| Fold::Open),
            a if a == &OPEN_PAGE => self.go_in(Fold::flipped),
            a if a == &CLOSE_NODE => self.go_back(),
            _ => {
                return match self.part() {
                    ReviewPart::Diff => self.move_in_diff(action, count),
                    ReviewPart::Sidebar => self.move_in_sidebar(action, count),
                };
            }
        }

        true
    }

    /// Runs `act` with the keys on the diff, which is where what it does shows.
    fn in_diff(&mut self, act: impl FnOnce(&mut Self)) {
        self.chosen = Some(ReviewPart::Diff);
        act(self);
    }

    fn switch_part(&mut self) {
        self.chosen = Some(match self.part() {
            ReviewPart::Sidebar => ReviewPart::Diff,
            ReviewPart::Diff => ReviewPart::Sidebar,
        });
    }

    /// Ends the selection, or else the search, and says whether there was either.
    fn give_up(&mut self) -> bool {
        self.selected_from.take().is_some() || self.clear_search()
    }

    /// Opens what is under the cursor: a group or a file as `fold` says from how it is, the box of a
    /// comment. From the sidebar, goes to the diff at the file or the comment there.
    fn go_in(&mut self, fold: impl FnOnce(Fold) -> Fold) {
        match (self.part(), self.sidebar.at, self.at) {
            (ReviewPart::Sidebar, SideRow::Heading(group), _) => {
                let fold = fold(self.group_fold(group));
                self.fold_group(group, fold);
            }
            (ReviewPart::Sidebar, _, _) => self.chosen = Some(ReviewPart::Diff),
            (ReviewPart::Diff, _, Spot::Name(_)) => self.fold_subject(fold),
            (ReviewPart::Diff, _, spot @ Spot::Comment(_)) => self.comment_on(spot),
            (ReviewPart::Diff, _, Spot::Line { .. }) => {}
        }
    }

    /// Goes from the diff to the sidebar, and there from a row to its heading, which it closes next.
    fn go_back(&mut self) {
        if self.part() == ReviewPart::Diff {
            self.chosen = Some(ReviewPart::Sidebar);
            return;
        }

        match (self.sidebar.at, self.sidebar.at.group(self.files.all())) {
            (SideRow::Heading(group), _) => self.fold_group(group, Fold::Closed),
            (_, Some(group)) => self.sidebar.at = SideRow::Heading(group),
            (_, None) => {}
        }
    }

    pub(super) fn group_fold(&self, group: Group) -> Fold {
        Fold::of(self.is_group_open(group))
    }

    pub(super) fn file_fold(&self, index: usize) -> Fold {
        Fold::of(self.is_file_open(index))
    }

    pub(super) fn fold_group(&mut self, group: Group, fold: Fold) {
        match fold {
            Fold::Open => self.sidebar.closed.remove(&group),
            Fold::Closed => self.sidebar.closed.insert(group),
        };
        self.sidebar.at = SideRow::Heading(group);
    }

    /// Opens or closes the file under the cursor, or the group in the sidebar, as `fold` says from how
    /// it is.
    fn fold_subject(&mut self, fold: impl FnOnce(Fold) -> Fold) {
        if self.part() == ReviewPart::Sidebar
            && let SideRow::Heading(group) = self.sidebar.at
        {
            let fold = fold(self.group_fold(group));
            self.fold_group(group, fold);
        } else if let Some(file) = self.subject_file() {
            self.fold(file, fold(self.file_fold(file)));
        }
    }

    /// Marks the file under the cursor viewed, which closes it, and goes to the next file that is not;
    /// or takes the mark off, which opens it.
    fn toggle_viewed(&mut self) {
        let Some(index) = self.subject_file().filter(|&file| self.is_changed(file)) else {
            return;
        };
        let file = &self.files.all()[index];
        self.folds.remove(&file.path);
        self.notes.toggle_viewed(&file.path, file.digest);
        self.keep_notes();
        self.mark_stale(Stale::Rows);
        self.selected_from = None;
        self.at = Spot::Name(index);

        let next = if self.is_viewed(index) {
            let after = index + 1..self.files().len();
            after.chain(0..index).find(|&file| !self.is_viewed(file))
        } else {
            None
        };
        self.settle();
        self.go_to_file(next.unwrap_or(index));
        if self.part() == ReviewPart::Sidebar {
            self.sidebar.at = SideRow::File(next.unwrap_or(index));
        }
    }

    /// Moves the sidebar's cursor when `action` is a Move action, with the diff going to what is there,
    /// and says whether it was one.
    fn move_in_sidebar(&mut self, action: &Action, count: Option<NonZeroUsize>) -> bool {
        let rows = &self.sidebar.rows;
        let stops: Vec<_> = (0..rows.len())
            .filter(|&row| rows[row] != SideRow::Blank)
            .collect();
        let lines = Lines::At(&stops, rows.len());
        if !List::new(&mut self.sidebar.view, lines).go(action, count) {
            return false;
        }

        if let Some(&row) = self.sidebar.rows.get(self.sidebar.view.cursor()) {
            self.point_at(row);
        }

        true
    }

    /// Puts the sidebar's cursor on `row`, with the diff at what it names.
    pub(super) fn point_at(&mut self, row: SideRow) {
        self.sidebar.at = row;
        match row {
            SideRow::File(file) => self.go_to_file(file),
            SideRow::Comment(id) => self.go_to_comment(id),
            SideRow::Heading(_) | SideRow::Blank => {}
        }
    }
}
