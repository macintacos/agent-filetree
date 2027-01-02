//! What a review keeps between runs of the companion: its comments, the files viewed, and the
//! comments that left it last, in one file for each branch of a work tree.

use std::collections::BTreeMap;
use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::comment::{Anchor, Comment, Remark, Stage};

/// How many times over a review can bring back the comments that left it.
const MAX_SET_ASIDE: usize = 10;

/// What a review keeps.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notes {
    /// In the order they were written.
    pub comments: Vec<Comment>,
    /// The digest each viewed file's diff had then, by its repo-relative path.
    pub viewed: BTreeMap<String, u64>,
    /// The comments submitted together or deleted, the latest last.
    pub set_aside: Vec<Vec<Comment>>,
}

impl Notes {
    /// Adds a comment on the lines of `anchor` in the file at `path`, and returns the ID it gets.
    pub fn add(
        &mut self,
        path: String,
        anchor: Option<Anchor>,
        remark: Remark,
        stage: Stage,
    ) -> u64 {
        let id = self.next_id();
        self.comments.push(Comment {
            id,
            path,
            anchor,
            remark,
            stage,
        });

        id
    }

    #[must_use]
    pub fn comment(&self, id: u64) -> Option<&Comment> {
        self.comments.iter().find(|comment| comment.id == id)
    }

    pub fn comment_mut(&mut self, id: u64) -> Option<&mut Comment> {
        self.comments.iter_mut().find(|comment| comment.id == id)
    }

    /// The comments the next submission takes.
    pub fn saved(&self) -> impl Iterator<Item = &Comment> {
        self.comments
            .iter()
            .filter(|comment| comment.stage == Stage::Saved)
    }

    /// Takes the comments with these `ids` out, for [`Notes::restore`] to bring back together.
    pub fn set_aside(&mut self, ids: &[u64]) {
        let comments: Vec<_> = self
            .comments
            .extract_if(.., |comment| ids.contains(&comment.id))
            .collect();
        if comments.is_empty() {
            return;
        }

        self.set_aside.push(comments);
        let surplus = self.set_aside.len().saturating_sub(MAX_SET_ASIDE);
        self.set_aside.drain(..surplus);
    }

    /// Brings back the comments set aside last, and says how many.
    pub fn restore(&mut self) -> usize {
        let restored = self.set_aside.pop().unwrap_or_default();
        let count = restored.len();
        for comment in restored {
            // Another may have taken its ID since.
            let id = self.next_id();
            self.comments.push(Comment { id, ..comment });
        }

        count
    }

    fn next_id(&self) -> u64 {
        let ids = self.comments.iter().map(|comment| comment.id);
        ids.max().map_or(1, |id| id + 1)
    }

    /// Whether the file at `path` was viewed with a diff of this `digest`.
    #[must_use]
    pub fn is_viewed(&self, path: &str, digest: u64) -> bool {
        self.viewed.get(path) == Some(&digest)
    }

    /// Marks the file viewed, or not when it already was.
    pub fn toggle_viewed(&mut self, path: &str, digest: u64) {
        if self.is_viewed(path, digest) {
            self.viewed.remove(path);
        } else {
            self.viewed.insert(path.to_owned(), digest);
        }
    }
}

/// The file that keeps the [`Notes`] of one branch of one work tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotesFile {
    path: PathBuf,
    root: String,
    branch: String,
}

/// What a [`NotesFile`] holds: whose notes they are besides them, because its name is a hash.
#[derive(Debug, Serialize, Deserialize)]
struct Kept {
    root: String,
    branch: String,
    #[serde(flatten)]
    notes: Notes,
}

impl NotesFile {
    /// The file under `dir` for `branch` of the work tree at `root`.
    #[must_use]
    pub fn new(dir: &Path, root: &Path, branch: &str) -> NotesFile {
        let root = root.to_string_lossy().into_owned();
        let key = root.bytes().chain([0]).chain(branch.bytes());

        NotesFile {
            path: dir.join(format!("{:016x}.json", fnv1a(key))),
            root,
            branch: branch.to_owned(),
        }
    }

    /// The notes it holds, none when there is no such file yet. One that can't be understood is
    /// moved aside, so that the next write doesn't lose what it holds.
    ///
    /// # Errors
    ///
    /// When the file can't be read, or can't be moved aside.
    pub fn read(&self) -> io::Result<Notes> {
        let text = match fs::read(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Notes::default()),
            Err(error) => return Err(error),
        };

        match serde_json::from_slice::<Kept>(&text) {
            Ok(kept) if kept.root == self.root && kept.branch == self.branch => Ok(kept.notes),
            Ok(_) => Ok(Notes::default()),
            Err(error) => {
                tracing::warn!(path = %self.path.display(), %error, "review notes not understood");
                fs::rename(&self.path, self.path.with_added_extension("unreadable"))?;
                Ok(Notes::default())
            }
        }
    }

    /// Replaces what the file holds, readable to the user only.
    ///
    /// # Errors
    ///
    /// When the folder can't be made or the file can't be written.
    pub fn write(&self, notes: &Notes) -> io::Result<()> {
        if let Some(dir) = self.path.parent() {
            DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        }
        let kept = Kept {
            root: self.root.clone(),
            branch: self.branch.clone(),
            notes: notes.clone(),
        };

        crate::write_atomic_mode(&self.path, &serde_json::to_vec(&kept)?, 0o600)
    }
}

/// The FNV-1a hash of `bytes`: the same in every build, unlike the standard library's.
pub(super) fn fnv1a(bytes: impl IntoIterator<Item = u8>) -> u64 {
    bytes.into_iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::super::comment::{CommentKind, Suggestion};
    use super::*;

    fn add(notes: &mut Notes, body: &str, stage: Stage) -> u64 {
        let remark = Remark {
            body: body.into(),
            ..Remark::default()
        };
        notes.add("src/a.rs".into(), None, remark, stage)
    }

    fn notes_with(bodies: &[(&str, Stage)]) -> Notes {
        let mut notes = Notes::default();
        for &(body, stage) in bodies {
            add(&mut notes, body, stage);
        }

        notes
    }

    fn bodies(notes: &Notes) -> Vec<&str> {
        let comments = notes.comments.iter();
        comments
            .map(|comment| comment.remark.body.as_str())
            .collect()
    }

    #[test]
    fn each_comment_has_its_own_id() {
        let mut notes = notes_with(&[("a", Stage::Saved), ("b", Stage::Saved)]);
        let last = notes.comments[1].id;
        notes.set_aside(&[notes.comments[0].id]);

        let added = add(&mut notes, "c", Stage::Draft);

        assert_ne!(added, last);
        assert_eq!(notes.comment(added).unwrap().remark.body, "c");
    }

    #[test]
    fn a_comment_kept_without_a_type_is_feedback() {
        let kept = r#"{"id": 1, "path": "a.rs", "anchor": null, "body": "b", "stage": "saved"}"#;

        let comment: Comment = serde_json::from_str(kept).unwrap();

        assert_eq!(comment.remark.kind, CommentKind::Feedback);
        assert_eq!(comment.remark.body, "b");
        assert_eq!(comment.remark.suggestion, None);
    }

    #[test]
    fn setting_the_saved_ones_aside_leaves_the_drafts() {
        let mut notes = notes_with(&[("a", Stage::Saved), ("b", Stage::Draft)]);
        let ids: Vec<_> = notes.saved().map(|comment| comment.id).collect();

        notes.set_aside(&ids);

        assert_eq!(bodies(&notes), ["b"]);
    }

    #[test]
    fn restores_the_comments_set_aside_last_first() {
        let mut notes = notes_with(&[("a", Stage::Saved), ("b", Stage::Saved)]);
        let [first, second] = [notes.comments[0].id, notes.comments[1].id];
        notes.set_aside(&[first]);
        notes.set_aside(&[second]);
        let new = add(&mut notes, "c", Stage::Saved);

        assert_eq!(notes.restore(), 1);
        assert_eq!(bodies(&notes), ["c", "b"]);
        assert_ne!(notes.comments[1].id, new);
        assert_eq!(notes.restore(), 1);
        assert_eq!(notes.restore(), 0);
        assert_eq!(bodies(&notes), ["c", "b", "a"]);
    }

    #[test]
    fn brings_back_only_the_latest() {
        let mut notes = Notes::default();
        for number in 0..=MAX_SET_ASIDE {
            let id = add(&mut notes, &number.to_string(), Stage::Saved);
            notes.set_aside(&[id]);
        }

        assert_eq!(notes.set_aside.len(), MAX_SET_ASIDE);
        assert_eq!(notes.set_aside[0][0].remark.body, "1");
    }

    #[test]
    fn a_viewed_file_whose_diff_changed_is_no_longer_viewed() {
        let mut notes = Notes::default();
        notes.toggle_viewed("a.rs", 1);

        assert!(notes.is_viewed("a.rs", 1));
        assert!(!notes.is_viewed("a.rs", 2));

        notes.toggle_viewed("a.rs", 2);
        assert!(notes.is_viewed("a.rs", 2));
        notes.toggle_viewed("a.rs", 2);
        assert!(!notes.is_viewed("a.rs", 2));
    }

    #[test]
    fn a_branch_gets_back_its_own_notes() {
        let dir = tempfile::tempdir().unwrap();
        let file = |branch| NotesFile::new(dir.path(), Path::new("/work/app"), branch);
        let mut notes = notes_with(&[("a", Stage::Draft)]);
        for suggestion in [Suggestion::Replace(String::new()), Suggestion::Delete] {
            let remark = Remark {
                suggestion: Some(suggestion),
                ..Remark::default()
            };
            notes.add("src/a.rs".into(), None, remark, Stage::Saved);
        }

        file("one").write(&notes).unwrap();

        assert_eq!(file("one").read().unwrap(), notes);
        assert_eq!(file("two").read().unwrap(), Notes::default());
    }

    #[test]
    fn only_the_user_can_read_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("reviews");
        let file = NotesFile::new(&folder, Path::new("/work/app"), "one");

        file.write(&Notes::default()).unwrap();

        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&file.path), 0o600);
        assert_eq!(mode(&folder), 0o700);
    }

    #[test]
    fn a_file_it_cannot_understand_is_kept_aside() {
        let dir = tempfile::tempdir().unwrap();
        let file = NotesFile::new(dir.path(), Path::new("/work/app"), "one");
        file.write(&Notes::default()).unwrap();
        fs::write(&file.path, "{\"comments\": 3").unwrap();

        assert_eq!(file.read().unwrap(), Notes::default());
        file.write(&Notes::default()).unwrap();

        let kept = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap());
        assert!(kept.into_iter().any(|text| text == "{\"comments\": 3"));
    }
}
