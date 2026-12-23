//! Asking the `Previewer` for one path's file or diff, and deciding which of its results to
//! keep.

use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};

use agent_filetree::preview::{
    Content, Outcome, PAGER_MIN_WIDTH, PreviewDone, PreviewJob, PreviewKind, Reading,
};
use agent_filetree::tree::CancelToken;

/// What a [`Loader`] names.
#[derive(Debug)]
enum Target {
    /// Waiting on the worker for `path`, asked for at the 1-based `line`.
    Loading {
        path: PathBuf,
        line: Option<NonZeroUsize>,
        cancel: CancelToken,
        /// The pager still drawing the diff, once it is slow; named until the diff lands.
        drawing: Option<String>,
    },
    /// Loaded; `line` is the 1-based line a caller asked for, `None` when none was.
    Loaded {
        path: PathBuf,
        line: Option<NonZeroUsize>,
        content: Arc<Content>,
    },
}

impl Target {
    fn path(&self) -> &Path {
        match self {
            Self::Loading { path, .. } | Self::Loaded { path, .. } => path,
        }
    }
}

/// Asks the `Previewer` for one path's file or diff, and keeps the newest result.
#[derive(Debug)]
pub(super) struct Loader {
    kind: PreviewKind,
    target: Option<Target>,
    /// The next job for the loop to submit.
    request: Option<PreviewJob>,
    /// The latest diff refresh asked for the loaded target, set until `suspend()` cancels it;
    /// while set, each refresh result for that target is shown, so the newest one wins.
    refreshing: Option<CancelToken>,
    /// A refresh was asked for while the diff was loading; `apply` queues it once the diff lands,
    /// since starting over would starve a pager slower than the asks.
    stale: bool,
    /// The body's width as last drawn, shared with every job so a diff reads it when it is
    /// drawn.
    width: Arc<AtomicU16>,
    /// Whether a frame has drawn the view since the last job was queued.
    is_sized: bool,
}

/// What a result did to a [`Loader`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Applied {
    /// Stale, or for another path or kind.
    Dropped,
    /// Named the slow pager still drawing.
    Drawing,
    /// Loaded what the loader waited on.
    Opened,
    /// Replaced the diff on screen with a newer one.
    Refreshed,
}

impl Loader {
    pub(super) fn new(kind: PreviewKind, width: Arc<AtomicU16>) -> Self {
        Self {
            kind,
            target: None,
            request: None,
            refreshing: None,
            stale: false,
            width,
            is_sized: false,
        }
    }

    pub(super) fn kind(&self) -> PreviewKind {
        self.kind
    }

    pub(super) fn path(&self) -> Option<&Path> {
        self.target.as_ref().map(Target::path)
    }

    /// The 1-based line the target was asked for at.
    pub(super) fn line(&self) -> Option<NonZeroUsize> {
        match &self.target {
            Some(Target::Loading { line, .. } | Target::Loaded { line, .. }) => *line,
            None => None,
        }
    }

    pub(super) fn content(&self) -> Option<&Content> {
        match &self.target {
            Some(Target::Loaded { content, .. }) => Some(content),
            _ => None,
        }
    }

    pub(super) fn shared_content(&self) -> Option<Arc<Content>> {
        match &self.target {
            Some(Target::Loaded { content, .. }) => Some(Arc::clone(content)),
            _ => None,
        }
    }

    pub(super) fn is_loading(&self) -> bool {
        matches!(self.target, Some(Target::Loading { .. }))
    }

    /// The pager still drawing the diff the loader waits on, once it is slow.
    pub(super) fn drawing(&self) -> Option<&str> {
        match &self.target {
            Some(Target::Loading { drawing, .. }) => drawing.as_deref(),
            _ => None,
        }
    }

    /// Whether the queued job is for a diff that may yet get room for the user's pager, which draws
    /// to the width of the view.
    pub(super) fn awaits_width(&self) -> bool {
        self.kind == PreviewKind::Diff
            && !self.is_sized
            && self.width.load(Ordering::Relaxed) < PAGER_MIN_WIDTH
    }

    /// Records the width of the body its content shows in, asking again for a diff that only now has
    /// room for the user's pager.
    pub(super) fn set_width(&mut self, width: u16) {
        self.is_sized = true;
        let before = self.width.swap(width, Ordering::Relaxed);
        let lacks_pager = matches!(
            self.content(),
            Some(Content::Diff { patch, paged: None, pager_failed: None, .. })
                if !patch.lines.is_empty()
        );
        if before >= PAGER_MIN_WIDTH || width < PAGER_MIN_WIDTH {
            return;
        }

        if lacks_pager {
            self.read_again(Reading::Open);
        } else if self.is_loading() && self.request.is_none() {
            self.refresh();
        }
    }

    /// Forgets the target, stops any job in flight, and loads `kind` from here on.
    pub(super) fn clear(&mut self, kind: PreviewKind) {
        self.suspend();
        self.target = None;
        self.kind = kind;
    }

    /// Stops the jobs in flight and keeps what is on screen, for [`Self::resume`].
    pub(super) fn suspend(&mut self) {
        if let Some(Target::Loading { cancel, .. }) = &self.target {
            cancel.cancel();
        }
        if let Some(cancel) = self.refreshing.take() {
            cancel.cancel();
        }
        self.request = None;
        self.stale = false;
    }

    /// Asks again for the path still loading, at the line it was asked for, or for the diff on
    /// screen, which stays until the new one lands.
    pub(super) fn resume(&mut self) {
        if let Some(Target::Loading { path, line, .. }) = &self.target {
            self.request(path.clone(), *line);
        } else {
            self.refresh();
        }
    }

    /// Queues a job for `path` and waits on it, asked for at `line`.
    pub(super) fn request(&mut self, path: PathBuf, line: Option<NonZeroUsize>) {
        self.suspend();
        let cancel = self.queue(path.clone(), Reading::Open);
        self.target = Some(Target::Loading {
            path,
            line,
            cancel,
            drawing: None,
        });
    }

    /// Shows `path`'s `content` from earlier, and asks again for a diff, which may have changed.
    pub(super) fn restore(&mut self, path: PathBuf, content: Arc<Content>) {
        self.suspend();
        self.target = Some(Target::Loaded {
            path,
            line: None,
            content,
        });
        self.refresh();
    }

    /// Hands over the queued job, once.
    pub(super) fn take_request(&mut self) -> Option<PreviewJob> {
        self.request.take()
    }

    /// Moves the target to `line`, when given, if it already is `path`, loading or loaded;
    /// says whether it is.
    pub(super) fn set_line(&mut self, path: &Path, line: Option<NonZeroUsize>) -> bool {
        match &mut self.target {
            Some(
                Target::Loading {
                    path: current,
                    line: current_line,
                    ..
                }
                | Target::Loaded {
                    path: current,
                    line: current_line,
                    ..
                },
            ) if current == path => {
                if line.is_some() {
                    *current_line = line;
                }
                true
            }
            _ => false,
        }
    }

    /// Asks again for the loaded diff, which stays until the new one lands, or for one still
    /// loading once it lands; says whether it queued a job.
    pub(super) fn refresh(&mut self) -> bool {
        self.read_again(Reading::Refresh)
    }

    fn read_again(&mut self, reading: Reading) -> bool {
        if self.kind != PreviewKind::Diff {
            return false;
        }
        let path = match &self.target {
            Some(Target::Loaded { path, .. }) => path,
            Some(Target::Loading { .. }) => {
                self.stale = true;
                return false;
            }
            None => return false,
        };

        let cancel = self.queue(path.clone(), reading);
        if let Some(older) = self.refreshing.replace(cancel) {
            older.cancel();
        }

        true
    }

    /// Keeps a result when it is for the path the loader waits on, or refreshes the diff it
    /// holds. A diff's slow pager is named only while nothing is loaded.
    pub(super) fn apply(&mut self, done: PreviewDone) -> Applied {
        if done.kind != self.kind || self.path() != Some(done.path.as_path()) {
            return Applied::Dropped;
        }

        let content = match done.outcome {
            Outcome::Drawing { pager } => {
                let Some(Target::Loading { drawing, .. }) = &mut self.target else {
                    return Applied::Dropped;
                };
                *drawing = Some(pager);
                return Applied::Drawing;
            }
            Outcome::Loaded(content) => content,
        };

        let applied = match &self.target {
            Some(Target::Loading { .. }) => Applied::Opened,
            Some(Target::Loaded { .. }) if self.refreshing.is_some() => Applied::Refreshed,
            _ => return Applied::Dropped,
        };
        self.target = Some(Target::Loaded {
            path: done.path,
            line: self.line(),
            content,
        });
        if std::mem::take(&mut self.stale) {
            self.refresh();
        }

        applied
    }

    /// Queues a job for `path` in place of any not yet taken, and returns its cancel token.
    fn queue(&mut self, path: PathBuf, reading: Reading) -> CancelToken {
        let cancel = CancelToken::new();
        self.is_sized = false;
        self.request = Some(PreviewJob {
            path,
            kind: self.kind,
            width: Arc::clone(&self.width),
            reading,
            cancel: cancel.clone(),
        });

        cancel
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A loader waiting on `a.rs`'s diff, and the job it handed over.
    fn loading() -> (Loader, PreviewJob) {
        let mut loader = Loader::new(PreviewKind::Diff, Arc::default());
        loader.request(PathBuf::from("a.rs"), None);
        let job = loader.take_request().expect("a request");
        (loader, job)
    }

    #[test]
    fn asking_for_another_path_cancels_the_job_in_flight() {
        let (mut loader, job) = loading();

        loader.request(PathBuf::from("b.rs"), None);

        assert!(job.cancel.is_cancelled());
        let next = loader.take_request().expect("a request");
        assert_eq!(next.path, Path::new("b.rs"));
        assert!(!next.cancel.is_cancelled());
    }
}
