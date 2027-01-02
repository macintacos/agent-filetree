//! Reviewing what a branch changed since the commit it started from: the base it is compared
//! with, its files' diffs, the comments on their lines, and the text those are handed to the
//! agent as. Also the `[review]` config section.

mod base;
mod comment;
mod notes;
mod section;
mod text;
mod worker;

use serde::Deserialize;

pub use base::{Base, find_base};
pub use comment::{
    Anchor, AnchorLine, Comment, CommentKind, Place, Remark, Side, Stage, Suggestion,
};
pub use notes::{Notes, NotesFile};
pub use section::Section;
pub use text::{Folders, Framing, reference, submission};
pub use worker::{ReviewError, ReviewFile, ReviewNews, ReviewOf, Reviewer, Snapshot};

use crate::config;

/// `[review]`: what a submitted review's text opens and closes with.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct ReviewSection {
    pub header: String,
    pub footer: String,
}

impl config::Section for ReviewSection {
    const NAME: &'static str = "review";
}
