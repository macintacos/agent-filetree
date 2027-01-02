//! What a click, a drag and the wheel do in a review.

use std::time::SystemTime;

use agent_filetree::review::CommentKind;

use super::document::Spot;
use super::{Card, DocRowKind, Review, ReviewPart, SideRow};
use crate::app::mouse::DOUBLE_CLICK;

/// What of a review the pointer can press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewTarget {
    /// A part's area, which shows where no row lies over it.
    Part(ReviewPart),
    /// The row of the diff at this index.
    Row(usize),
    /// The row of the sidebar at this index.
    ListRow(usize),
    /// A key of the box a comment is typed in.
    Editor(EditorKey),
}

/// The keys of the box a comment is typed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorKey {
    Save,
    /// Keeps it as a draft.
    Leave,
    /// Puts the lines it is about in it, as code to change.
    Suggest,
    /// Makes it a comment of this type.
    Kind(CommentKind),
}

/// What a click on a line does to the selection there is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum Reach {
    /// Ends it.
    Here,
    /// Takes it on to the line, or starts one at the cursor's.
    OnToHere,
    /// Takes it on to the line, and starts none.
    OnIfSelecting,
}

/// A click on a review.
#[derive(Debug, Clone, Copy)]
pub(in crate::app) struct Clicked {
    pub(in crate::app) target: ReviewTarget,
    /// The column of the target's cells it is at.
    pub(in crate::app) column: usize,
    pub(in crate::app) reach: Reach,
    pub(in crate::app) now: SystemTime,
}

/// The last click on the diff, which a second one within `DOUBLE_CLICK` pairs with.
#[derive(Debug)]
pub(super) struct LastClick {
    on: Spot,
    at: SystemTime,
}

impl Review {
    /// Does what the click does where it is.
    pub(in crate::app) fn click(&mut self, clicked: Clicked) {
        let Clicked {
            target,
            column,
            reach,
            now,
        } = clicked;
        self.stay();
        match target {
            ReviewTarget::Editor(key) => self.press_editor(key),
            ReviewTarget::Part(_) if self.editor.is_some() => {}
            ReviewTarget::Part(part) => self.chosen = Some(part),
            ReviewTarget::Row(row) => {
                if !self.put_caret(row, column) {
                    self.click_row(row, reach, now);
                }
            }
            ReviewTarget::ListRow(row) => {
                if let Some(&row) = self.sidebar.rows.get(row) {
                    self.click_list_row(row);
                }
            }
        }
        self.settle();
    }

    /// Puts the cursor on what is at `row`; the second click on it opens the box of a line or a
    /// comment, or opens or closes a file.
    fn click_row(&mut self, row: usize, reach: Reach, now: SystemTime) {
        let is_in_box = matches!(
            self.rows().get(row).map(|row| &row.kind),
            Some(DocRowKind::Card {
                card: Card::Editor,
                ..
            })
        );
        let Some(spot) = self.document.spot_at(row).filter(|_| !is_in_box) else {
            if self.editor.is_none() {
                self.chosen = Some(ReviewPart::Diff);
            }
            return;
        };
        self.stop_typing();
        self.chosen = Some(ReviewPart::Diff);

        match reach {
            Reach::Here => self.selected_from = None,
            Reach::OnToHere if self.selected_from.is_none() => self.toggle_selection(),
            Reach::OnToHere | Reach::OnIfSelecting => {}
        }
        self.point_diff_at(spot);

        let is_second = self.last_click.take().is_some_and(|last| {
            let gap = now.duration_since(last.at);
            last.on == spot && gap.is_ok_and(|gap| gap <= DOUBLE_CLICK)
        });
        if !is_second {
            self.last_click = Some(LastClick { on: spot, at: now });
            return;
        }
        match spot {
            Spot::Name(file) => self.fold(file, self.file_fold(file).flipped()),
            // The box on its way has the keys, so this one would get none.
            Spot::Line { .. } | Spot::Comment(_) if self.is_box_coming() => {}
            Spot::Line { .. } | Spot::Comment(_) => self.comment_on(spot),
        }
    }

    /// Goes to the file or the comment at `row` of the sidebar, or opens or closes its group.
    fn click_list_row(&mut self, row: SideRow) {
        self.stop_typing();
        match row {
            SideRow::Blank => self.chosen = Some(ReviewPart::Sidebar),
            SideRow::Heading(group) => {
                self.chosen = Some(ReviewPart::Sidebar);
                self.fold_group(group, self.group_fold(group).flipped());
            }
            SideRow::Comment(_) | SideRow::File(_) => {
                self.chosen = Some(ReviewPart::Diff);
                self.point_at(row);
            }
        }
    }

    /// Selects the lines from the one at row `from` of the diff to the one at row `to`, and says
    /// whether they are lines of one file.
    pub(in crate::app) fn select_rows(&mut self, from: usize, to: usize) -> bool {
        let spots = [from, to].map(|row| self.document.spot_at(row));
        let [Some(from), Some(to)] = spots else {
            return false;
        };
        let is_of_one_file = matches!(
            (from, to),
            (Spot::Line { file, .. }, Spot::Line { file: of, .. }) if file == of
        );
        if !is_of_one_file || self.editor.is_some() {
            return false;
        }

        self.stay();
        self.chosen = Some(ReviewPart::Diff);
        self.selected_from = Some(from);
        self.point_diff_at(to);
        self.settle();

        true
    }

    /// Puts the diff's cursor on `spot`, scrolling only when it is off screen.
    fn point_diff_at(&mut self, spot: Spot) {
        if self
            .selected_file()
            .is_some_and(|file| !matches!(spot, Spot::Line { file: of, .. } if of == file))
        {
            self.selected_from = None;
        }
        self.at = spot;
        if let Some(row) = self.document.row_of(spot) {
            self.view.move_to(row, self.document.rows().len());
        }
    }

    /// Keeps a comment being typed as a draft, and a search as it is.
    fn stop_typing(&mut self) {
        self.leave_editor();
        self.close_search_prompt();
        self.settle();
    }
}
