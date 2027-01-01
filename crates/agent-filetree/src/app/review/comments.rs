//! Writing a review's comments: the box each is typed in, deleting them, bringing them back, and
//! handing them to the agent.

use agent_filetree::pane_paste::{PasteError, paste_review};
use agent_filetree::review::{
    Anchor, Comment, CommentKind, Framing, Remark, Stage, reference, submission,
};
use agent_filetree::rex::Request;
use crossterm::event::KeyEvent;

use super::document::Spot;
use super::text_box::{TextBox, Typed};
use super::{EditorKey, Fold, Review, ReviewPart, SideRow, Stale};
use crate::app::step::Direction;
use crate::app::{App, Flow, Notice};

/// The comment being typed.
#[derive(Debug)]
pub struct Editor {
    /// `None` for one that is new.
    pub(super) id: Option<u64>,
    pub(super) path: String,
    pub(super) anchor: Option<Anchor>,
    /// The line of the file's patch it stands under; `None` for the file's name.
    pub(super) under: Option<usize>,
    pub(super) text_box: TextBox,
    pub(super) kind: CommentKind,
}

impl Editor {
    pub fn text(&self) -> &str {
        self.text_box.text()
    }

    /// The lines it is about; `None` for the whole file.
    pub fn anchor(&self) -> Option<&Anchor> {
        self.anchor.as_ref()
    }

    pub fn is_new(&self) -> bool {
        self.id.is_none()
    }

    pub fn kind(&self) -> CommentKind {
        self.kind
    }

    /// What the comment will say.
    fn remark(&self) -> Remark {
        Remark {
            kind: self.kind,
            body: self.text().trim_end().to_owned(),
            suggestion: None,
        }
    }
}

impl Review {
    pub fn editor(&self) -> Option<&Editor> {
        self.editor.as_ref()
    }

    /// The row of the diff the caret is on, and its column in the text.
    pub fn caret(&self) -> Option<(usize, usize)> {
        let rows = self.document.editor_rows()?;
        let (row, column) = self.editor.as_ref()?.text_box.caret_at(self.text_width());

        // Past the title.
        Some((rows.start + 1 + row, column))
    }

    /// Scrolls so that the caret shows, with as much of its box as fits.
    pub(super) fn show_editor(&mut self) {
        let (Some(rows), Some((caret, _))) = (self.document.editor_rows(), self.caret()) else {
            return;
        };
        let len = self.document.rows().len();
        for row in [rows.end - 1, rows.start, caret] {
            self.view.move_to(row, len);
        }
    }

    /// What a key acts on: what is under the cursor of the part that has the keys.
    pub(super) fn subject(&self) -> Option<Spot> {
        self.current_file()?;
        match self.part() {
            ReviewPart::Diff => Some(self.at),
            ReviewPart::Sidebar => match self.sidebar.at {
                SideRow::File(file) => Some(Spot::Name(file)),
                SideRow::Comment(id) => Some(Spot::Comment(id)),
                SideRow::Heading(_) | SideRow::Blank => None,
            },
        }
    }

    /// The file of what a key acts on.
    pub(super) fn subject_file(&self) -> Option<usize> {
        match self.subject()? {
            Spot::Name(file) | Spot::Line { file, .. } => Some(file),
            Spot::Comment(id) => self.file_of(id),
        }
    }

    /// The path and the lines `spot` stands for: every selected one when it is the cursor's line.
    pub(super) fn place_of(&self, spot: Spot) -> Option<(String, Option<Anchor>)> {
        match spot {
            Spot::Name(file) => Some((self.files.all().get(file)?.path.clone(), None)),
            Spot::Line { .. } => {
                let (file, lines) = self.selection()?;
                let file = self.file(file);
                Some((file.path.clone(), Anchor::new(&file.patch, lines)))
            }
            Spot::Comment(id) => {
                let comment = self.notes.comment(id)?;
                Some((comment.path.clone(), comment.anchor.clone()))
            }
        }
    }

    /// Opens the box on the comment at `spot`, or on the one there is about the same lines, or for a
    /// new one.
    pub(super) fn comment_on(&mut self, spot: Spot) {
        let Some((path, anchor)) = self.place_of(spot) else {
            return;
        };
        let under = match spot {
            Spot::Name(_) => None,
            Spot::Line { .. } => self.selection().map(|(_, lines)| lines.end - 1),
            Spot::Comment(id) => self.line_above(id),
        };
        let same_place = |comment: &&Comment| match spot {
            Spot::Comment(id) => comment.id == id,
            _ => comment.path == path && comment.anchor == anchor,
        };
        let comment = self.notes.comments.iter().find(same_place);
        let (id, remark) = comment.map_or_default(|it| (Some(it.id), it.remark.clone()));

        // A closed file has no room for a box among its lines.
        if under.is_some()
            && let Some(file) = self.files.index_of(&path)
            && !self.is_file_open(file)
        {
            self.fold(file, Fold::Open);
        }

        self.chosen = Some(match self.part() {
            ReviewPart::Sidebar if self.is_split() => ReviewPart::Sidebar,
            _ => ReviewPart::Diff,
        });
        self.editor = Some(Editor {
            id,
            path,
            anchor,
            under,
            text_box: TextBox::new(remark.body),
            kind: remark.kind,
        });
        self.mark_stale(Stale::Rows);
    }

    /// Does what the box's `key` says.
    pub(super) fn press_editor(&mut self, key: EditorKey) {
        let Some(editor) = &mut self.editor else {
            return;
        };

        match key {
            EditorKey::Save => self.finish_editor(Stage::Saved),
            EditorKey::Leave => self.leave_editor(),
            EditorKey::Kind(kind) => editor.kind = kind,
        }
        self.mark_stale(Stale::Rows);
    }

    pub(super) fn type_in_editor(&mut self, key: &KeyEvent) {
        let width = self.text_width();
        let Some(editor) = &mut self.editor else {
            return;
        };

        let pressed = match editor.text_box.press(key, width) {
            Typed::Edited => return self.mark_stale(Stale::Rows),
            Typed::Ignored => return,
            Typed::Pressed(editor_key) => editor_key,
            Typed::StepKind(Direction::Next) => EditorKey::Kind(editor.kind.next()),
            Typed::StepKind(Direction::Prev) => EditorKey::Kind(editor.kind.previous()),
        };
        self.press_editor(pressed);
    }

    /// Closes the box, keeping what was typed as a draft.
    pub(super) fn leave_editor(&mut self) {
        self.finish_editor(Stage::Draft);
    }

    /// Closes the box and keeps what it says at `stage`, with the cursor on the comment. A comment left
    /// as it was keeps its stage, and one without words goes.
    pub(super) fn finish_editor(&mut self, stage: Stage) {
        let Some(editor) = self.editor.take() else {
            return;
        };
        self.selected_from = None;
        self.mark_stale(Stale::Rows);
        let remark = editor.remark();

        let id = match editor.id {
            None if remark.is_empty() => return,
            None => self.notes.add(editor.path, editor.anchor, remark, stage),
            Some(id) if remark.is_empty() => return self.delete(id),
            Some(id) => {
                let Some(comment) = self.notes.comment_mut(id) else {
                    return;
                };
                if stage == Stage::Saved || comment.remark != remark {
                    comment.stage = stage;
                }
                comment.remark = remark;
                id
            }
        };
        self.under.insert(id, editor.under);
        self.at = Spot::Comment(id);
        self.keep_notes();
        self.settle();
        self.show_block();
    }

    /// Takes the comment out.
    pub(super) fn delete(&mut self, id: u64) {
        let Some(file) = self.file_of(id) else {
            return;
        };
        if self.at == Spot::Comment(id) {
            let line = self.line_above(id);
            self.at = line.map_or(Spot::Name(file), |line| Spot::Line { file, line });
        }
        if self.sidebar.at == SideRow::Comment(id) {
            let ids: Vec<_> = self.placed_comments().iter().map(|(_, id)| *id).collect();
            let index = ids.iter().position(|it| *it == id).unwrap_or_default();
            let next = ids
                .get(index + 1)
                .or_else(|| ids.get(index.checked_sub(1)?));
            self.sidebar.at = next.map_or(SideRow::File(file), |id| SideRow::Comment(*id));
        }

        self.set_aside(&[id]);
    }

    /// Takes the comments with these `ids` out, leaving the cursor on the line that one of them stood
    /// under.
    fn set_aside(&mut self, ids: &[u64]) {
        if let Spot::Comment(id) = self.at
            && ids.contains(&id)
            && let Some(file) = self.file_of(id)
        {
            let line = self.line_above(id);
            self.at = line.map_or(Spot::Name(file), |line| Spot::Line { file, line });
        }

        self.notes.set_aside(ids);
        for id in ids {
            self.under.remove(id);
        }
        self.keep_notes();
        self.mark_stale(Stale::Rows);
    }

    /// Takes the comments with these `ids` out, which reached the agent. What was typed over one of
    /// them since stays, as a comment of its own.
    fn take_out_sent(&mut self, ids: &[u64]) {
        if let Some(editor) = &mut self.editor
            && let Some(id) = editor.id
            && ids.contains(&id)
        {
            let remark = editor.remark();
            let sent = self.notes.comment(id);
            if sent.is_some_and(|sent| sent.remark == remark) {
                self.editor = None;
            } else {
                editor.id = None;
            }
        }
        self.set_aside(ids);
        self.settle();
    }

    /// Brings back the comments submitted or deleted last, goes to the first of them, and says how
    /// many there are.
    pub(super) fn bring_back(&mut self) -> usize {
        let count = self.notes.restore();
        if count == 0 {
            return 0;
        }

        let first = self.notes.comments[self.notes.comments.len() - count].id;
        self.follow_comments();
        self.keep_notes();
        self.mark_stale(Stale::Files);
        self.go_to_comment(first);

        count
    }

    /// Puts the cursor on the comment, opening its file when it stands among the file's lines.
    pub(super) fn go_to_comment(&mut self, id: u64) {
        let Some(file) = self.file_of(id) else {
            return;
        };
        if self.line_above(id).is_some() && !self.is_file_open(file) {
            self.fold(file, Fold::Open);
        }
        self.selected_from = None;
        self.settle();
        if let Some(row) = self.document.row_of(Spot::Comment(id)) {
            self.rest_on(row);
        }
    }

    /// Goes `count` comments on or back, from the last to the first.
    pub(super) fn step_comment(&mut self, direction: Direction, count: usize) {
        let comments = self.placed_comments();
        if comments.is_empty() {
            return;
        }

        let len = comments.len();
        let current_index = match self.at {
            Spot::Comment(id) => comments.iter().position(|(_, it)| *it == id),
            Spot::Name(_) | Spot::Line { .. } => None,
        };
        let here = match self.at {
            Spot::Line { file, line } => (file, Some(line)),
            Spot::Name(file) => (file, None),
            Spot::Comment(_) => (0, None),
        };
        // How many comments come before the cursor, and the first at or after it.
        let above = comments.partition_point(|(place, _)| *place < here);
        let index = match (direction, current_index) {
            (Direction::Next, Some(index)) => index + count,
            (Direction::Next, None) => above + count - 1,
            (Direction::Prev, Some(index)) => index + len - count % len,
            (Direction::Prev, None) => above + len - count % len,
        };
        self.go_to_comment(comments[index % len].1);
    }
}

/// Pastes every saved comment into the agent's prompt; [`pasted`] hears what became of that.
pub(super) fn submit(app: &mut App) {
    let review = &app.review;
    if review.sent.is_some() {
        return;
    }
    if review.saved_count() == 0 {
        app.notice = Some(Notice::NothingToSubmit {
            has_drafts: !review.comments().is_empty(),
        });
        return;
    }
    // Its dialog would take the paste for an answer.
    if app
        .agent_status()
        .is_some_and(|status| status.state.waits_for_user())
    {
        app.notice = Some(Notice::AgentIsAsking);
        return;
    }

    if let Some(text) = saved_text(app) {
        app.paste = Some(paste_review(&text));
        let ids = app.review.notes.saved().map(|it| it.id).collect();
        app.review.sent = app.review.held.clone().map(|of| (of, ids));
    }
}

/// The saved comments as the agent gets them.
pub(super) fn saved_text(app: &App) -> Option<String> {
    let review = &app.review;
    let section = &app.sections.review;
    let framing = Framing {
        header: &section.header,
        footer: &section.footer,
    };

    Some(submission(
        &review.held.as_ref()?.root,
        review.notes.saved(),
        framing,
    ))
}

/// Takes the comments that reached the agent out of the review and goes to the agent, or says why
/// they are still here.
pub(in crate::app) fn pasted(app: &mut App, outcome: Result<(), PasteError>) -> Flow {
    let (of, sent) = app.review.sent.take().unzip();
    let sent = sent.unwrap_or_default();
    app.notice = Some(match outcome {
        Err(error) => Notice::NotSubmitted(error),
        Ok(()) => Notice::Submitted(sent.len()),
    });
    if outcome.is_ok() {
        // Another review's comments have the same IDs.
        if of == app.review.held {
            app.review.take_out_sent(&sent);
        }
        app.close_review();
        app.rex_requests.push(Request::GoToAgent);
    }

    Flow::Redraw
}

/// Copies where `spot` is, for the user to paste.
pub(super) fn copy_place(app: &mut App, spot: Spot) {
    if let Some((path, anchor)) = app.review.place_of(spot) {
        app.clipboard = Some(reference(&path, anchor.as_ref()).into_bytes());
        app.notice = Some(Notice::Copied(1));
    }
}
