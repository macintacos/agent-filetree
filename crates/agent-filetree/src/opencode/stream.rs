//! Following the service's event stream across restarts.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use tokio::sync::mpsc::{self, error::SendError};
use tokio::time::{sleep, timeout};

use super::sse::Frames;
use super::{Client, ServiceFile};

/// Whether the companion hears the `OpenCode` service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectionState {
    /// Subscribed to a service running this `OpenCode` version.
    Connected { version: String },
    /// The service file names a service, but its stream is down; retrying.
    Reconnecting,
    /// No readable service file; retrying.
    NoService,
}

/// What [`follow`] sends.
#[derive(Debug, PartialEq)]
pub enum Update {
    /// The connection state changed.
    State(ConnectionState),
    /// One event from the stream, in the order the service sent it.
    Event(Value),
}

/// How [`follow`] paces itself.
#[derive(Clone, Copy, Debug)]
pub struct StreamLimits {
    /// The wait after an attempt fails or a stream ends; each further failure in a row
    /// doubles it.
    pub backoff_min: Duration,
    /// The longest wait between attempts.
    pub backoff_max: Duration,
    /// How long the stream may stay silent before it counts as dead. Keep it above the
    /// service's 15 s heartbeat. Also bounds how long subscribing may take.
    pub idle: Duration,
}

impl StreamLimits {
    /// 0.5 s to 5 s between attempts; 30 s of silence ends a stream.
    pub const DEFAULT: Self = Self {
        backoff_min: Duration::from_millis(500),
        backoff_max: Duration::from_secs(5),
        idle: Duration::from_secs(30),
    };
}

/// Follows the service `service_file` names until `updates` closes. Every attempt reads the
/// file again, since a restarted service has a new port and password, then subscribes to
/// `GET /api/event` and sends each event. Sends the connection state whenever it changes.
pub async fn follow(service_file: PathBuf, limits: StreamLimits, updates: mpsc::Sender<Update>) {
    // Returns promptly once the receiver is gone, even mid-wait; that is how a caller stops it.
    let _ = follow_until_closed(&service_file, limits, &updates).await;
}

async fn follow_until_closed(
    service_file: &Path,
    limits: StreamLimits,
    updates: &mpsc::Sender<Update>,
) -> Result<(), SendError<Update>> {
    let mut last_sent = None;
    let mut retries = 0;
    loop {
        let state = match read_service_file(service_file).await {
            None => ConnectionState::NoService,
            Some(service) => match subscribe(&service, limits.idle).await {
                Ok(response) => {
                    retries = 0;
                    let connected = ConnectionState::Connected {
                        version: service.version,
                    };
                    report(updates, &mut last_sent, connected).await?;
                    forward_events(response, limits.idle, updates).await?;
                    ConnectionState::Reconnecting
                }
                Err(error) => {
                    tracing::debug!(
                        error = format!("{error:#}"),
                        "subscribing to OpenCode failed"
                    );
                    ConnectionState::Reconnecting
                }
            },
        };
        report(updates, &mut last_sent, state).await?;
        tokio::select! {
            () = sleep(backoff(limits, retries)) => {}
            () = updates.closed() => return Ok(()),
        }
        retries = retries.saturating_add(1);
    }
}

/// Sends `state` unless it is the state sent last.
async fn report(
    updates: &mpsc::Sender<Update>,
    last_sent: &mut Option<ConnectionState>,
    state: ConnectionState,
) -> Result<(), SendError<Update>> {
    if last_sent.as_ref() == Some(&state) {
        return Ok(());
    }
    *last_sent = Some(state.clone());
    updates.send(Update::State(state)).await
}

/// The service file's contents, or `None` when it is missing or unreadable.
pub(super) async fn read_service_file(path: &Path) -> Option<ServiceFile> {
    let json = tokio::fs::read(path).await.ok()?;
    ServiceFile::parse(&json)
        .inspect_err(|error| {
            tracing::debug!(%error, path = %path.display(), "malformed OpenCode service file");
        })
        .ok()
}

/// Opens the service's event stream, giving up after `idle`.
async fn subscribe(service: &ServiceFile, idle: Duration) -> anyhow::Result<reqwest::Response> {
    let request = Client::new(service)?
        .request(reqwest::Method::GET, "/api/event")
        .send();
    let response = timeout(idle, request).await??;
    Ok(response.error_for_status()?)
}

/// Sends every event `response` carries until the stream ends, fails, or stays silent for
/// `idle`. Heartbeat comments count as activity, so a healthy idle stream never times out.
async fn forward_events(
    mut response: reqwest::Response,
    idle: Duration,
    updates: &mpsc::Sender<Update>,
) -> Result<(), SendError<Update>> {
    let mut frames = Frames::default();
    loop {
        let read = tokio::select! {
            read = timeout(idle, response.chunk()) => read,
            () = updates.closed() => return Ok(()),
        };
        let chunk = match read {
            Ok(Ok(Some(chunk))) => chunk,
            Ok(Ok(None)) => {
                tracing::info!("OpenCode closed its event stream");
                return Ok(());
            }
            Ok(Err(error)) => {
                tracing::info!(%error, "reading OpenCode's event stream failed");
                return Ok(());
            }
            Err(_) => {
                tracing::info!(?idle, "OpenCode's event stream went silent");
                return Ok(());
            }
        };
        for data in frames.push(&chunk) {
            match serde_json::from_slice(&data) {
                Ok(event) => updates.send(Update::Event(event)).await?,
                Err(error) => {
                    tracing::debug!(%error, "skipping an OpenCode event that is not JSON");
                }
            }
        }
    }
}

/// The wait before the next attempt after `retries` retries in a row: `backoff_min` doubled
/// per retry, capped at `backoff_max`.
fn backoff(limits: StreamLimits, retries: u32) -> Duration {
    limits
        .backoff_min
        .saturating_mul(2_u32.saturating_pow(retries))
        .min(limits.backoff_max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_from_half_a_second_to_five() {
        let ms = Duration::from_millis;
        let waits: Vec<_> = (0..6)
            .map(|retries| backoff(StreamLimits::DEFAULT, retries))
            .collect();

        assert_eq!(
            waits,
            [ms(500), ms(1000), ms(2000), ms(4000), ms(5000), ms(5000)]
        );
        assert_eq!(backoff(StreamLimits::DEFAULT, u32::MAX), ms(5000));
    }
}
