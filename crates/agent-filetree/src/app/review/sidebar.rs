//! The rows of a review's sidebar: the comments, then the changed files by section, each group under
//! a heading that closes it.

use std::collections::BTreeSet;

use agent_filetree::review::{ReviewFile, Section};

/// A heading of the sidebar and what is under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Comments,
    Files(Section),
}

/// One row of the sidebar. All but the blanks hold while the rows change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SideRow {
    Blank,
    Heading(Group),
    /// The comment of this ID.
    Comment(u64),
    /// The file at this index.
    File(usize),
}

impl SideRow {
    /// The group it stands under, or heads.
    pub(super) fn group(self, files: &[ReviewFile]) -> Option<Group> {
        match self {
            SideRow::Blank => None,
            SideRow::Heading(group) => Some(group),
            SideRow::Comment(_) => Some(Group::Comments),
            SideRow::File(index) => files.get(index).map(|file| Group::Files(file.section)),
        }
    }
}

/// The rows for `comments`, in the order given, and for `files`, which come by section. A group with
/// nothing in it has none, and one of the `closed` only its heading.
pub(super) fn rows(
    comments: &[u64],
    files: &[ReviewFile],
    closed: &BTreeSet<Group>,
) -> Vec<SideRow> {
    let comments = comments.iter().copied().map(SideRow::Comment).collect();
    let by_section = Section::ALL.map(|section| {
        let rows = files.iter().enumerate();
        let rows = rows.filter(|(_, file)| file.section == section);
        let rows: Vec<_> = rows.map(|(index, _)| SideRow::File(index)).collect();
        (Group::Files(section), rows)
    });

    let mut all = Vec::new();
    for (group, rows) in [(Group::Comments, comments)].into_iter().chain(by_section) {
        if rows.is_empty() {
            continue;
        }
        if !all.is_empty() {
            all.push(SideRow::Blank);
        }
        all.push(SideRow::Heading(group));
        if !closed.contains(&group) {
            all.extend(rows);
        }
    }

    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::review::tests::file;

    #[test]
    fn comments_lead_and_each_section_has_its_heading() {
        let files = [file("src/a.rs", ""), file("tests/a.rs", "")];

        let rows = rows(&[4, 2], &files, &BTreeSet::new());

        assert_eq!(
            rows,
            [
                SideRow::Heading(Group::Comments),
                SideRow::Comment(4),
                SideRow::Comment(2),
                SideRow::Blank,
                SideRow::Heading(Group::Files(Section::Code)),
                SideRow::File(0),
                SideRow::Blank,
                SideRow::Heading(Group::Files(Section::Tests)),
                SideRow::File(1),
            ]
        );
    }

    #[test]
    fn a_closed_group_has_its_heading_alone() {
        let files = [file("src/a.rs", ""), file("Cargo.lock", "")];
        let closed = BTreeSet::from([Group::Files(Section::Generated)]);

        let rows = rows(&[], &files, &closed);

        assert_eq!(
            rows,
            [
                SideRow::Heading(Group::Files(Section::Code)),
                SideRow::File(0),
                SideRow::Blank,
                SideRow::Heading(Group::Files(Section::Generated)),
            ]
        );
    }
}
