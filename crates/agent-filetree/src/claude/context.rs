//! The file that hands the user's picked files to a Claude Code session: the plugin's mod
//! adds its text to each turn's system prompt while the companion that wrote it runs.

use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;

use tokio::sync::{mpsc, watch};

use super::{SessionId, context_file};
use crate::opencode::{ContextDone, ContextError, ContextJob};

/// Writes the selection to the context file of one session at a time.
#[derive(Debug)]
pub struct ContextFile {
    sessions_dir: PathBuf,
    pid: u32,
    held: Option<Held>,
}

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

    /// Put: writes the selection to its session's file, then removes the file of any other
    /// session holding it. Remove: removes the session's file. Returns the footer's outcomes.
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

    /// Moves the held selection to `session`'s file when it names another session.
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

        let new = context_file(&self.sessions_dir, &session);
        // keep in sync with plugins/claude/context.ts
        let bytes = format!("{}\n{text}", self.pid);
        if let Err(error) = DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.sessions_dir)
            .and_then(|()| crate::write_atomic_mode(&new, bytes.as_bytes(), 0o600))
        {
            tracing::warn!(%error, "context file not written");
            return failed;
        }

        let mut done = Vec::new();
        if let Some(old) = self.held.as_ref().filter(|held| held.session != session) {
            if let Err(error) = remove_file(context_file(&self.sessions_dir, &old.session)) {
                tracing::warn!(%error, "old context file not removed");
                let _ = fs::remove_file(&new);
                return failed;
            }
            done.push(ContextDone::Cleared {
                session: old.session.as_str().to_owned(),
            });
        }

        done.push(ContextDone::Attached {
            session: session.as_str().to_owned(),
            files,
        });
        self.held = Some(Held {
            session,
            text,
            files,
        });

        done
    }

    fn remove(&mut self, session: String) -> Vec<ContextDone> {
        let Ok(session) = SessionId::try_from(session) else {
            return vec![ContextDone::Failed(ContextError::Write)];
        };

        if let Err(error) = remove_file(context_file(&self.sessions_dir, &session)) {
            tracing::warn!(%error, "context file not removed");
            return vec![ContextDone::Failed(ContextError::Write)];
        }
        if self
            .held
            .as_ref()
            .is_some_and(|held| held.session == session)
        {
            self.held = None;
        }

        vec![ContextDone::Cleared {
            session: session.as_str().to_owned(),
        }]
    }
}

fn remove_file(path: PathBuf) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Runs until `jobs` or `shown` closes: applies each job, then moves the held selection to
/// the session `shown` names, sending every outcome on `done`.
pub async fn write_context(
    mut file: ContextFile,
    mut jobs: watch::Receiver<Option<ContextJob>>,
    mut shown: watch::Receiver<Option<String>>,
    done: mpsc::Sender<ContextDone>,
) {
    loop {
        let mut outcomes = tokio::select! {
            changed = jobs.changed() => {
                if changed.is_err() {
                    return;
                }
                let job = jobs.borrow_and_update().clone();
                job.map_or_else(Vec::new, |job| file.apply(job))
            }
            changed = shown.changed() => {
                if changed.is_err() {
                    return;
                }
                Vec::new()
            }
        };

        // ponytail: writes inline on the loop; move to spawn_blocking if a frame stalls on a slow disk.
        let session = shown.borrow_and_update().clone();
        if let Some(session) = session {
            outcomes.extend(file.follow(&session));
        }

        for outcome in outcomes {
            if done.send(outcome).await.is_err() {
                return;
            }
        }
    }
}
