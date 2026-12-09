//! The file that hands the user's picked files to a Claude Code session: the plugin's mod
//! adds its text to each turn's system prompt while the companion that wrote it runs.

use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;

use tokio::sync::{mpsc, watch};
use tokio::task::spawn_blocking;

use super::{SessionId, context_file};
use crate::opencode::{ContextDone, ContextError, ContextJob};

/// Writes the context to the context file of one session at a time.
#[derive(Debug)]
pub struct ContextFile {
    sessions_dir: PathBuf,
    pid: u32,
    held: Option<Held>,
}

/// The last put, which [`ContextFile::follow`] moves to a new shown session.
#[derive(Debug)]
struct Held {
    session: SessionId,
    text: String,
    files: usize,
}

impl ContextFile {
    /// A writer under `sessions_dir` whose files name `pid` as their owner.
    #[must_use]
    pub fn new(sessions_dir: PathBuf, pid: u32) -> Self {
        Self {
            sessions_dir,
            pid,
            held: None,
        }
    }

    /// Put: writes the context to its session's file, then removes the file of any other
    /// session holding it. Remove: removes the session's file and the held context's, since
    /// a clear drops the held context whichever session it names. Returns the footer's
    /// outcomes. Any failure answers `Failed(Write)` and leaves the files and the held
    /// context as they were.
    pub fn apply(&mut self, job: ContextJob) -> Vec<ContextDone> {
        match job {
            ContextJob::Put {
                session,
                text,
                files,
            } => self.put(session, text, files),
            ContextJob::Remove { session } => self.remove(session),
        }
    }

    /// Moves the held context to `session`'s file when it names another session.
    pub fn follow(&mut self, session: &str) -> Vec<ContextDone> {
        let Some(held) = &self.held else {
            return Vec::new();
        };
        if held.session.as_str() == session {
            return Vec::new();
        }

        let (text, files) = (held.text.clone(), held.files);
        self.put(session.to_owned(), text, files)
    }

    fn put(&mut self, session: String, text: String, files: usize) -> Vec<ContextDone> {
        let failed = vec![ContextDone::Failed(ContextError::Write)];
        let Ok(session) = SessionId::try_from(session) else {
            return failed;
        };

        let path = context_file(&self.sessions_dir, &session);
        // keep in sync with plugins/claude/context.ts;
        // tests/fixtures/contracts/context-files.jsonl pins it
        let bytes = format!("{}\n{text}", self.pid);
        if let Err(error) = DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.sessions_dir)
            .and_then(|()| crate::write_atomic_mode(&path, bytes.as_bytes(), 0o600))
        {
            tracing::warn!(%error, "context file not written");
            return failed;
        }

        let mut outcomes = Vec::new();
        if let Some(old) = self.held.as_ref().filter(|held| held.session != session) {
            if let Err(error) = remove_file(context_file(&self.sessions_dir, &old.session)) {
                tracing::warn!(%error, "old context file not removed");
                let _ = fs::remove_file(&path);
                return failed;
            }
            outcomes.push(ContextDone::Cleared {
                session: old.session.as_str().to_owned(),
            });
        }

        outcomes.push(ContextDone::Attached {
            session: session.as_str().to_owned(),
            files,
        });
        self.held = Some(Held {
            session,
            text,
            files,
        });

        outcomes
    }

    fn remove(&mut self, session: String) -> Vec<ContextDone> {
        let Ok(session) = SessionId::try_from(session) else {
            return vec![ContextDone::Failed(ContextError::Write)];
        };

        let mut sessions = vec![session];
        if let Some(held) = &self.held
            && held.session != sessions[0]
        {
            sessions.push(held.session.clone());
        }

        for session in &sessions {
            if let Err(error) = remove_file(context_file(&self.sessions_dir, session)) {
                tracing::warn!(%error, "context file not removed");
                return vec![ContextDone::Failed(ContextError::Write)];
            }
        }
        self.held = None;

        sessions
            .into_iter()
            .map(|session| ContextDone::Cleared {
                session: session.as_str().to_owned(),
            })
            .collect()
    }

    /// Removes the held context's file and forgets it.
    pub fn release(&mut self) {
        let Some(held) = self.held.take() else {
            return;
        };
        if let Err(error) = remove_file(context_file(&self.sessions_dir, &held.session)) {
            tracing::debug!(%error, "context file not removed on release");
        }
    }
}

/// Releases the writer's held context when the task that owns it ends or is aborted.
struct Releasing(Option<ContextFile>);

impl Drop for Releasing {
    fn drop(&mut self) {
        if let Some(file) = &mut self.0 {
            file.release();
        }
    }
}

fn remove_file(path: PathBuf) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Runs until `jobs` or `shown` closes: applies each job, then moves the held context to
/// the session `shown` names, sending every outcome on `done`. The file I/O runs on the
/// blocking pool, and the held context's file is removed when the task ends or is aborted.
///
/// # Panics
///
/// When the blocking file I/O panics; the panic is resumed here.
pub async fn write_context(
    file: ContextFile,
    mut jobs: watch::Receiver<Option<ContextJob>>,
    mut shown: watch::Receiver<Option<String>>,
    done: mpsc::Sender<ContextDone>,
) {
    let mut guard = Releasing(Some(file));
    loop {
        let job = tokio::select! {
            changed = jobs.changed() => {
                if changed.is_err() {
                    return;
                }
                jobs.borrow_and_update().clone()
            }
            changed = shown.changed() => {
                if changed.is_err() {
                    return;
                }
                None
            }
        };
        let session = shown.borrow_and_update().clone();

        let mut file = guard
            .0
            .take()
            .expect("the writer holds its file between wake-ups");
        let (file, outcomes) = match spawn_blocking(move || {
            let mut outcomes = job.map_or_else(Vec::new, |job| file.apply(job));
            if let Some(session) = session {
                outcomes.extend(file.follow(&session));
            }
            (file, outcomes)
        })
        .await
        {
            Ok(file_and_outcomes) => file_and_outcomes,
            Err(error) => std::panic::resume_unwind(error.into_panic()),
        };
        guard.0 = Some(file);

        for outcome in outcomes {
            if done.send(outcome).await.is_err() {
                return;
            }
        }
    }
}
