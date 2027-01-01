//! What a review does with git's answers: the changes, their colours, and the comments that follow
//! their lines.

use std::sync::Arc;

use agent_filetree::preview::Patch;
use agent_filetree::review::{Anchor, Place, ReviewFile, Snapshot};

use super::document::Spot;
use super::files::Files;
use super::{Review, Stale, Standing};
use crate::app::Notice;

impl Review {
    /// Takes in what the branch changed, then goes to what the review was opened on; says so when it
    /// is not there.
    pub(super) fn land(&mut self, snapshot: Snapshot) -> Option<Notice> {
        if !self.take_in(snapshot) {
            return None;
        }

        self.arrive()
    }

    /// Takes in what the branch changed, and keeps the cursor, the selection and every comment on
    /// their lines. Says whether it could, which takes the branch's notes.
    fn take_in(&mut self, snapshot: Snapshot) -> bool {
        // Notes of the review held here already may be older than what the user wrote since.
        let is_other_review = self.held.as_ref() != Some(&snapshot.of);
        if is_other_review {
            let Some(notes) = snapshot.notes else {
                // Asked for while its notes were here, and another branch's took their place since.
                self.wants_read = true;
                return false;
            };
            // A comment being typed is one of the branch's that was checked out until now.
            self.leave_editor();
            self.notes = notes;
            self.folds.clear();
            self.selected_from = None;
            self.held = Some(snapshot.of);
        }
        self.standing = Standing::Read;
        self.base = Some(snapshot.base);

        let is_same = !is_other_review
            && self.files().len() == snapshot.files.len()
            && self
                .files()
                .iter()
                .zip(&snapshot.files)
                .all(|(old, new)| (&old.path, old.digest) == (&new.path, new.digest));
        if is_same {
            for (index, file) in snapshot.files.into_iter().enumerate() {
                self.files.recolour(index, file.patch);
            }
            return true;
        }

        let old = std::mem::replace(&mut self.files, Files::new(snapshot.files));
        self.follow_comments();
        self.at = self.moved(old.all(), self.at);
        self.selected_from = self
            .selected_from
            .map(|from| self.moved(old.all(), from))
            .filter(|from| matches!(from, Spot::Line { .. }));
        self.mark_stale(Stale::Files);
        self.settle();

        if is_other_review {
            let first = (0..self.files().len()).find(|&file| !self.is_viewed(file));
            self.land_on(Spot::Name(first.unwrap_or_default()));
        }

        true
    }

    /// Finds the lines of every comment, and of the one being typed, in the files as they are now, and
    /// stands in for each file that has comments and changes no more.
    pub(super) fn follow_comments(&mut self) {
        let before = self.notes.comments.clone();
        self.under.clear();
        for comment in &mut self.notes.comments {
            let file = self.files.index_or_stand_in(&comment.path);
            if let Some(anchor) = &mut comment.anchor {
                let place = anchor.follow(&self.files.all()[file].patch);
                self.under.insert(comment.id, last_line(&place));
            }
        }
        if self.notes.comments != before {
            self.keep_notes();
        }

        if let Some(editor) = &mut self.editor {
            let file = self.files.index_or_stand_in(&editor.path);
            if let Some(anchor) = &mut editor.anchor {
                editor.under = last_line(&anchor.follow(&self.files.all()[file].patch));
            }
        }
    }

    /// Where `spot` of the files as they were in `old` is now.
    fn moved(&self, old: &[ReviewFile], spot: Spot) -> Spot {
        let last = self.files.all().len().saturating_sub(1);
        let index_now = |file: usize| self.files.index_of(&old.get(file)?.path);
        match spot {
            Spot::Comment(_) => spot,
            Spot::Name(file) => Spot::Name(index_now(file).unwrap_or(file.min(last))),
            Spot::Line { file: was, line } => {
                let Some(file) = index_now(was) else {
                    return Spot::Name(was.min(last));
                };
                let anchor = Anchor::new(&old[was].patch, line..line + 1);
                match anchor.map(|anchor| anchor.find(&self.files.all()[file].patch)) {
                    Some(Place::Lines(lines)) => Spot::Line {
                        file,
                        line: lines.start,
                    },
                    Some(Place::Near(line)) => Spot::Line { file, line },
                    Some(Place::Nowhere) | None => Spot::Name(file),
                }
            }
        }
    }

    /// Puts the colours on the file at `path`, and says whether any of it is on screen.
    pub(super) fn colour(&mut self, path: &str, digest: u64, coloured: Arc<Patch>) -> bool {
        let Some(index) = self.files.index_of(path) else {
            return false;
        };
        if self.files.all()[index].digest != digest {
            return false;
        }

        self.files.recolour(index, coloured);
        let shown = self.view.offset()..self.view.offset() + self.view.height().get();
        let rows = self.document.rows_of(index);

        rows.start < shown.end && shown.start < rows.end
    }
}

/// The last line of `place`, which a comment there stands under.
fn last_line(place: &Place) -> Option<usize> {
    match place {
        Place::Lines(lines) => Some(lines.end - 1),
        Place::Near(line) => Some(*line),
        Place::Nowhere => None,
    }
}
