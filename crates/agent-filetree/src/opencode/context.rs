//! Sends the user's picked files to a session as an instructions entry, debounced.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use reqwest::Method;
use tokio::sync::mpsc;
use tokio::time::timeout;

use super::Client;
use super::stream::read_service_file;

/// The instructions-entry key every send replaces and every clear removes.
pub const CONTEXT_KEY: &str = "agent-filetree";

/// A change to a session's entry for [`send_context`] to make.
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
    Attached { session: String, files: usize },
    Cleared { session: String },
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
}

/// The entry text: one sentence, then each path relative to `directory` (absolute when
/// outside it) as a JSON string literal on its own `- ` line, so a name holding quotes or
/// newlines can't break out of its line.
#[must_use]
pub fn context_entry(paths: &[PathBuf], directory: &Path) -> String {
    let mut text = String::from(
        "The user picked these files in agent-filetree, relative to the session directory:",
    );
    for path in paths {
        let path = path.strip_prefix(directory).unwrap_or(path);
        let quoted = serde_json::Value::from(path.to_string_lossy());
        let _ = write!(text, "\n- {quoted}");
    }
    text
}

/// Runs until `jobs` closes: waits for a job, lets newer ones replace it until `debounce`
/// passes with none, then sends the survivor and reports it on `done`.
pub async fn send_context(
    service_file: PathBuf,
    debounce: Duration,
    mut jobs: mpsc::UnboundedReceiver<ContextJob>,
    done: mpsc::Sender<ContextDone>,
) {
    while let Some(job) = settled(&mut jobs, debounce).await {
        let outcome = apply(&service_file, job).await;
        if done.send(outcome).await.is_err() {
            return;
        }
    }
}

/// The latest job once `debounce` passes with no newer one; a closed channel still yields
/// the pending job so a last change goes out.
async fn settled(
    jobs: &mut mpsc::UnboundedReceiver<ContextJob>,
    debounce: Duration,
) -> Option<ContextJob> {
    let mut job = jobs.recv().await?;
    loop {
        match timeout(debounce, jobs.recv()).await {
            Ok(Some(newer)) => job = newer,
            Ok(None) | Err(_) => return Some(job),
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
            tracing::warn!(%error, "context entry not sent");
            ContextDone::Failed(error.status().map_or(ContextError::Unreachable, |status| {
                ContextError::Status(status.as_u16())
            }))
        }
    }
}

async fn request(service: &super::ServiceFile, job: &ContextJob) -> reqwest::Result<()> {
    let client = Client::new(service)?;
    let entry = |session: &str| {
        format!("/api/experimental/session/{session}/instructions/entries/{CONTEXT_KEY}")
    };
    let builder = match job {
        ContextJob::Put { session, text, .. } => client
            .request(Method::PUT, &entry(session))
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(serde_json::json!({ "value": text }).to_string()),
        ContextJob::Remove { session } => client.request(Method::DELETE, &entry(session)),
    };

    builder.send().await?.error_for_status()?;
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
