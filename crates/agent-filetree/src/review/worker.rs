//! The review worker: one thread that reads what a branch changed, plain first and then in syntax
//! colours, a file at a time, and writes the review's notes.

use std::collections::{HashMap, VecDeque};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

use super::base::{Base, ask, find_base};
use super::notes::{Notes, NotesFile, fnv1a};
use super::section::Section;
use crate::git_diff::{self, Body, Change, ChangedFile, DiffLine, FileDiff};
use crate::git_status::GitRunner;
use crate::preview::{Colours, Highlighter, LineKind, Patch};
use crate::tree::CancelToken;
use crate::worker::Worker;

/// Whose review it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewOf {
    /// The top of the work tree.
    pub root: PathBuf,
    /// `None` on a detached HEAD.
    pub branch: Option<String>,
}

/// What a branch changed since its base, committed or not.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub of: ReviewOf,
    pub base: Base,
    /// By section, then by path.
    pub files: Vec<ReviewFile>,
    /// What was kept of the review, when its reader held another's notes or none.
    pub notes: Option<Notes>,
}

/// One changed file.
#[derive(Debug, Clone, PartialEq)]
pub struct ReviewFile {
    /// Repo-relative; a rename's new path. What isn't UTF-8 in it is replaced.
    pub path: String,
    pub change: Change,
    pub section: Section,
    pub added: usize,
    pub removed: usize,
    /// The same for as long as the file's diff is.
    pub digest: u64,
    /// In syntax colours once they have been worked out.
    pub patch: Arc<Patch>,
}

/// Why there is nothing to review.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewError {
    NotARepo,
    NoCommits,
    /// Git failed, or the review's notes could not be read.
    Unread,
}

/// What the worker answers.
#[derive(Debug, Clone, PartialEq)]
pub enum ReviewNews {
    Read(Snapshot),
    /// The patch of the last [`Snapshot`]'s file at `path`, whose diff has this `digest`, in syntax
    /// colours.
    Coloured {
        path: String,
        digest: u64,
        patch: Arc<Patch>,
    },
    Failed(ReviewError),
    /// The notes could not be written.
    NotKept,
}

#[derive(Debug)]
enum Job {
    /// `held` is the review whose notes the reader already has.
    Read {
        dir: PathBuf,
        held: Option<ReviewOf>,
    },
    Keep {
        of: ReviewOf,
        notes: Notes,
    },
}

/// The review worker's job queue.
#[derive(Debug)]
pub struct Reviewer {
    worker: Worker<Job>,
}

impl Reviewer {
    /// Starts the worker, which runs `git` and keeps the notes under `notes_dir`, and returns the
    /// receiver of its answers. Dropping it writes the notes still queued, then joins the thread.
    #[must_use]
    pub fn spawn(git: GitRunner, notes_dir: PathBuf) -> (Reviewer, Receiver<ReviewNews>) {
        let (news, heard) = mpsc::channel();

        let worker = Worker::spawn(move |queue, shutdown| {
            let mut reader = Reader {
                git,
                notes_dir,
                shutdown,
                highlighter: None,
                coloured: HashMap::new(),
                plain: VecDeque::new(),
            };
            reader.run(&queue, &news);
        });

        (Reviewer { worker }, heard)
    }

    /// Reads the review of the work tree that has `dir`, with its notes unless it is `held`, the
    /// one whose notes the caller already has. A later read takes the place of one that has not
    /// begun.
    pub fn read(&self, dir: PathBuf, held: Option<ReviewOf>) {
        self.worker.submit(Job::Read { dir, held });
    }

    /// Writes the `notes` of the review `of` names.
    pub fn keep(&self, of: ReviewOf, notes: Notes) {
        self.worker.submit(Job::Keep { of, notes });
    }
}

struct Reader {
    git: GitRunner,
    notes_dir: PathBuf,
    shutdown: CancelToken,
    /// Loaded for the first file to colour.
    highlighter: Option<Highlighter>,
    /// The coloured patches of the last snapshot's files, with their digests, by path.
    coloured: HashMap<String, (u64, Arc<Patch>)>,
    /// The last snapshot's files that are still to be coloured, with their digests.
    plain: VecDeque<(FileDiff, u64)>,
}

impl Reader {
    /// Works until the queue closes, or no one hears the news. Jobs come before colouring, and
    /// every other job before a read, which only the latest of them needs.
    fn run(&mut self, queue: &Receiver<Job>, news: &Sender<ReviewNews>) {
        let mut wanted = None;

        loop {
            let is_idle = wanted.is_none() && self.plain.is_empty();
            let job = if is_idle {
                queue.recv().map_err(|_| TryRecvError::Disconnected)
            } else {
                queue.try_recv()
            };

            let answer = match job {
                Ok(Job::Read { dir, held }) => {
                    wanted = Some((dir, held));
                    None
                }
                Ok(Job::Keep { of, notes }) => self.keep(&of, &notes),
                Err(TryRecvError::Disconnected) => return,
                Err(TryRecvError::Empty) => match wanted.take() {
                    Some((dir, held)) => self.read(&dir, held.as_ref()),
                    None => self.colour_next(),
                },
            };
            if let Some(answer) = answer
                && news.send(answer).is_err()
            {
                return;
            }
        }
    }

    fn keep(&self, of: &ReviewOf, notes: &Notes) -> Option<ReviewNews> {
        let error = self.notes_file(of).write(notes).err()?;
        tracing::warn!(%error, "review notes not written");

        Some(ReviewNews::NotKept)
    }

    fn notes_file(&self, of: &ReviewOf) -> NotesFile {
        let branch = of.branch.as_deref().unwrap_or("HEAD");
        NotesFile::new(&self.notes_dir, &of.root, branch)
    }

    /// `None` once the worker stops.
    fn read(&mut self, dir: &Path, held: Option<&ReviewOf>) -> Option<ReviewNews> {
        match self.snapshot(dir, held) {
            Ok(snapshot) => snapshot.map(ReviewNews::Read),
            Err(error) => Some(ReviewNews::Failed(error)),
        }
    }

    fn snapshot(
        &mut self,
        dir: &Path,
        held: Option<&ReviewOf>,
    ) -> Result<Option<Snapshot>, ReviewError> {
        let root = ask(self.git, dir, &["rev-parse", "--show-toplevel"])
            .map(PathBuf::from)
            .ok_or(ReviewError::NotARepo)?;
        let branch = ask(
            self.git,
            &root,
            &["symbolic-ref", "--quiet", "--short", "HEAD"],
        );
        let of = ReviewOf { root, branch };

        let notes = if held == Some(&of) {
            None
        } else {
            let notes = self.notes_file(&of).read().map_err(|error| {
                tracing::warn!(%error, "review notes not read");
                ReviewError::Unread
            })?;
            Some(notes)
        };

        let base =
            find_base(&of.root, of.branch.as_deref(), self.git).ok_or(ReviewError::NoCommits)?;
        let stop = || self.shutdown.is_cancelled();
        let diffs =
            git_diff::read_since(&of.root, &base.commit, self.git, &stop).map_err(|error| {
                tracing::warn!(error = format!("{error:#}"), "review not read");
                ReviewError::Unread
            })?;

        Ok(diffs.map(|diffs| Snapshot {
            of,
            base,
            files: self.take_in(diffs),
            notes,
        }))
    }

    /// Makes a file of each of `changed`, in the colours it had when its diff is the same, and notes
    /// which are still to be coloured.
    fn take_in(&mut self, changed: Vec<ChangedFile>) -> Vec<ReviewFile> {
        let mut coloured = std::mem::take(&mut self.coloured);
        let mut files: Vec<_> = changed
            .into_iter()
            .map(|changed| {
                let digest = digest(&changed);
                let diff = changed.diff;
                let name = diff.path.to_string_lossy().into_owned();
                let known = coloured.remove(&name).filter(|(of, _)| *of == digest);
                let patch = known.as_ref().map_or_else(
                    || {
                        Arc::new(
                            Patch::of_file(&diff, Colours::Plain, &|| false).unwrap_or_default(),
                        )
                    },
                    |(_, patch)| Arc::clone(patch),
                );
                let count = |kind| patch.lines.iter().filter(|line| line.kind == kind).count();

                let file = ReviewFile {
                    section: Section::of(&name),
                    path: name,
                    change: diff.change.clone(),
                    added: count(LineKind::Added),
                    removed: count(LineKind::Removed),
                    digest,
                    patch,
                };
                (file, diff, known)
            })
            .collect();
        files.sort_by(|(a, ..), (b, ..)| (a.section, &a.path).cmp(&(b.section, &b.path)));

        self.plain.clear();
        let mut taken = Vec::with_capacity(files.len());
        for (file, diff, known) in files {
            match known {
                Some(known) => {
                    self.coloured.insert(file.path.clone(), known);
                }
                None => self.plain.push_back((diff, file.digest)),
            }
            taken.push(file);
        }

        taken
    }

    /// The next file still plain, in colour.
    fn colour_next(&mut self) -> Option<ReviewNews> {
        let (diff, digest) = self.plain.pop_front()?;
        let highlighter = self.highlighter.get_or_insert_with(Highlighter::load);
        let stop = || self.shutdown.is_cancelled();
        let patch = Arc::new(Patch::of_file(&diff, Colours::Syntax(highlighter), &stop)?);

        let name = diff.path.to_string_lossy().into_owned();
        self.coloured
            .insert(name.clone(), (digest, Arc::clone(&patch)));

        Some(ReviewNews::Coloured {
            path: name,
            digest,
            patch,
        })
    }
}

/// What tells a file's diff from any other of the same file.
fn digest(ChangedFile { diff, version }: &ChangedFile) -> u64 {
    let (change_kind, from) = match &diff.change {
        Change::Modified => ("modified", None),
        Change::Added | Change::Untracked => ("added", None),
        Change::Deleted => ("deleted", None),
        Change::Renamed { from } => ("renamed", Some(from)),
    };
    let from = from.map_or(&[][..], |from| from.as_os_str().as_bytes());
    let (body_kind, body) = match &diff.body {
        Body::Lines(lines) => ("", lines.as_slice()),
        Body::Binary => ("binary", &[][..]),
        Body::Unreadable(_) => ("unreadable", &[][..]),
        Body::NotAFile => ("not a file", &[][..]),
        Body::NotUtf8 => ("not UTF-8", &[][..]),
    };
    let version = if body_kind.is_empty() { "" } else { version };
    let lines = body.iter().flat_map(|line| {
        let (sign, text) = match line {
            DiffLine::Hunk(text) => (b'@', text),
            DiffLine::Added(text) => (b'+', text),
            DiffLine::Deleted(text) => (b'-', text),
            DiffLine::Context(text) => (b' ', text),
            DiffLine::Note(text) => (b'\\', text),
        };
        [sign].into_iter().chain(text.bytes()).chain(*b"\n")
    });

    let head = [
        change_kind.as_bytes(),
        from,
        body_kind.as_bytes(),
        version.as_bytes(),
    ]
    .join(&0);
    fnv1a(head.into_iter().chain(lines))
}
