//! Sends the user's picked files to a session as an instructions entry, debounced.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use reqwest::Method;
use tokio::sync::{mpsc, watch};
use tokio::time::timeout;

use super::backfill::REQUEST_TIMEOUT;
use super::stream::read_service_file;
use super::{Client, ServiceFile};
use crate::relative_if_below;

/// The instructions-entry key every send replaces and every clear removes.
pub const CONTEXT_KEY: &str = "agent-filetree";

/// A change to a session's context for its agent's sink to make.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextJob {
    /// Put `text`, which lists `files` paths, as the session's entry.
    Put {
        session: String,
        text: String,
        files: usize,
    },
    /// Remove the session's entry.
    Remove { session: String },
}

/// How a [`ContextJob`] ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextDone {
    /// The session's context now lists `files` paths.
    Attached { session: String, files: usize },
    /// The session holds no context from this companion.
    Cleared { session: String },
    /// Nothing changed; the session keeps whatever entry it had.
    Failed(ContextError),
}

/// Why a put or remove failed; it carries no text, so no password can reach the footer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextError {
    /// The service file is missing or doesn't parse.
    NoService,
    /// The request got no answer: refused, timed out, or the client could not be built.
    Unreachable,
    /// The service answered with this non-2xx status.
    Status(u16),
    /// The Claude Code context file could not be written or removed, or the session id is not a
    /// plain id.
    Write,
}

/// The entry text: one sentence, then each path relative to `directory` (absolute when not
/// below it) as a JSON string literal on its own `- ` line, so a name holding quotes or
/// newlines can't break out of its line.
#[must_use]
pub fn context_entry(paths: &[PathBuf], directory: &Path) -> String {
    let mut text = String::from(
        "The user picked these files in agent-filetree, relative to the session directory:",
    );
    for path in paths {
        let path = relative_if_below(path, directory);
        let quoted = serde_json::Value::from(path.to_string_lossy());
        let _ = write!(text, "\n- {quoted}");
    }
    text
}

/// Runs until `jobs` closes: waits for a job, lets newer ones replace it until `debounce`
/// passes with none, then sends the latest and reports it on `done`, reading
/// `service_file` afresh for each job so a restarted service is found.
pub async fn send_context(
    service_file: PathBuf,
    debounce: Duration,
    mut jobs: watch::Receiver<Option<ContextJob>>,
    done: mpsc::Sender<ContextDone>,
) {
    while jobs.changed().await.is_ok() {
        while let Ok(Ok(())) = timeout(debounce, jobs.changed()).await {}
        let Some(job) = jobs.borrow_and_update().clone() else {
            continue;
        };

        if done.send(apply(&service_file, job).await).await.is_err() {
            return;
        }
    }
}

async fn apply(service_file: &Path, job: ContextJob) -> ContextDone {
    let Some(service) = read_service_file(service_file).await else {
        return ContextDone::Failed(ContextError::NoService);
    };

    match request(&service, &job).await {
        Ok(()) => match job {
            ContextJob::Put { session, files, .. } => ContextDone::Attached { session, files },
            ContextJob::Remove { session } => ContextDone::Cleared { session },
        },
        Err(error) => {
            tracing::warn!(%error, "context entry not updated");
            ContextDone::Failed(error.status().map_or(ContextError::Unreachable, |status| {
                ContextError::Status(status.as_u16())
            }))
        }
    }
}

async fn request(service: &ServiceFile, job: &ContextJob) -> reqwest::Result<()> {
    let client = Client::new(service)?;
    let entry_path = |session: &str| {
        format!("/api/experimental/session/{session}/instructions/entries/{CONTEXT_KEY}")
    };
    let builder = match job {
        ContextJob::Put { session, text, .. } => client
            .request(Method::PUT, &entry_path(session))
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(serde_json::json!({ "value": text }).to_string()),
        ContextJob::Remove { session } => client.request(Method::DELETE, &entry_path(session)),
    };

    builder
        .timeout(REQUEST_TIMEOUT)
        .send()
        .await?
        .error_for_status()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str =
        "The user picked these files in agent-filetree, relative to the session directory:";

    #[test]
    fn lists_paths_relative_to_the_directory() {
        let paths = [PathBuf::from("/repo/src/a.rs"), PathBuf::from("/repo/b.md")];

        assert_eq!(
            context_entry(&paths, Path::new("/repo")),
            format!("{HEADER}\n- \"src/a.rs\"\n- \"b.md\"")
        );
    }

    #[test]
    fn keeps_a_path_outside_the_directory_absolute() {
        let paths = [PathBuf::from("/elsewhere/c.rs")];

        assert_eq!(
            context_entry(&paths, Path::new("/repo")),
            format!("{HEADER}\n- \"/elsewhere/c.rs\"")
        );
    }

    #[test]
    fn lists_the_directory_itself_absolute() {
        let paths = [PathBuf::from("/repo")];

        assert_eq!(
            context_entry(&paths, Path::new("/repo")),
            format!("{HEADER}\n- \"/repo\"")
        );
    }

    #[test]
    fn quotes_quotes_and_newlines_in_a_path() {
        let paths = [
            PathBuf::from("/repo/a \"b\".txt"),
            PathBuf::from("/repo/x\ny.txt"),
        ];

        assert_eq!(
            context_entry(&paths, Path::new("/repo")),
            format!("{HEADER}\n- \"a \\\"b\\\".txt\"\n- \"x\\ny.txt\"")
        );
    }
}
