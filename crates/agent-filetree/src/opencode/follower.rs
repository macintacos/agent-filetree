//! Following the focused session's family from the event stream into Activity.

use std::future::pending;
use std::path::{Path, PathBuf};

use agent_filetree_core::{Activity, Focus, Gap};
use anyhow::Context as _;
use tokio::sync::mpsc::{self, error::SendError};
use tokio::task::{JoinHandle, spawn_blocking};

use super::backfill::latest_root_under;
use super::stream::read_service_file;
use super::{
    Adapter, BACKFILL_CAP, Backfill, BackfillGate, Client, ConnectionState, StreamLimits, Update,
    fetch_backfill, follow,
};
use crate::commits;

/// Which session to follow.
#[derive(Debug)]
pub enum Follow {
    /// The pane's Focus, from `focus::follow_pane`.
    Pane(mpsc::Receiver<Focus>),
    /// No pane: the most recently active root session under this canonical root.
    Under(PathBuf),
}

/// What [`follow_session`] follows, and the clock and git lookup it uses.
#[derive(Debug)]
pub struct FollowConfig {
    pub service_file: PathBuf,
    pub limits: StreamLimits,
    pub follow: Follow,
    /// Epoch milliseconds now, for the Gap a reconnect opens.
    pub now: fn() -> u64,
    /// `commits::git_commit_files` outside tests.
    pub commit_files: fn(&Path, &str) -> anyhow::Result<Vec<PathBuf>>,
}

/// The session the companion shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub directory: PathBuf,
    /// `None` on the agent's home screen.
    pub session_id: Option<String>,
    pub root_session_id: Option<String>,
}

/// What [`follow_session`] sends.
#[derive(Debug, PartialEq)]
pub enum Followed {
    Connection(ConnectionState),
    Target(Target),
    /// The followed family's Activity, oldest first, commits resolved.
    Activity(Vec<Activity>),
    /// The stream reconnected; events in the Gap may be lost.
    EventsLost(Gap),
    /// A commit's files could not be read.
    GitRescan,
}

/// Follows the service and the target until `out` closes.
pub async fn follow_session(config: FollowConfig, out: mpsc::Sender<Followed>) {
    let (updates_tx, updates) = mpsc::channel(64);
    let stream = follow(config.service_file.clone(), config.limits, updates_tx);
    let follower = Follower {
        config,
        out,
        adapter: Adapter::default(),
        gate: BackfillGate::default(),
        target: None,
        fetch: None,
    };
    // Returning drops `updates`, which stops the stream.
    tokio::join!(stream, follower.run(updates));
}

type Fetch = JoinHandle<anyhow::Result<Backfill>>;

/// The one owner of the live [`Adapter`] and its [`BackfillGate`], as the gate requires.
struct Follower {
    config: FollowConfig,
    out: mpsc::Sender<Followed>,
    adapter: Adapter,
    gate: BackfillGate,
    target: Option<Target>,
    /// The followed root's Backfill while it loads.
    fetch: Option<(String, Fetch)>,
}

type Sent = Result<(), SendError<Followed>>;

impl Follower {
    async fn run(mut self, mut updates: mpsc::Receiver<Update>) {
        // Every branch but the fetch's is cancel-safe; a fetch survives losing the race, since
        // only a mutable borrow of its handle is polled.
        loop {
            let sent = tokio::select! {
                update = updates.recv() => match update {
                    Some(update) => self.update(update).await,
                    None => return,
                },
                focus = next_focus(&mut self.config.follow) => self.switch(Target {
                    directory: focus.directory,
                    session_id: focus.session_id,
                    root_session_id: focus.root_session_id,
                }).await,
                (root, backfill) = fetched(&mut self.fetch) => {
                    self.fetch = None;
                    self.release(&root, backfill).await
                }
                () = self.out.closed() => return,
            };
            if sent.is_err() {
                return;
            }
        }
    }

    fn root(&self) -> Option<&str> {
        self.target.as_ref()?.root_session_id.as_deref()
    }

    async fn update(&mut self, update: Update) -> Sent {
        match update {
            Update::State(state) => {
                if matches!(state, ConnectionState::Connected { .. }) {
                    if let Some(gap) = self.adapter.connected((self.config.now)()) {
                        self.out.send(Followed::EventsLost(gap)).await?;
                    }
                    if let Follow::Under(root) = &self.config.follow {
                        let root = root.clone();
                        self.follow_latest_root(&root).await?;
                    }
                }
                self.out.send(Followed::Connection(state)).await
            }
            Update::Event(event) => {
                // tests/it/lifecycle.rs waits for this line.
                tracing::debug!(event_type = event["type"].as_str(), "OpenCode event");
                let batch = self.gate.live(&mut self.adapter, event);
                if let Some(target) = self.newly_active_root(&batch) {
                    // The switch's Backfill carries this batch's calls, keeping them in order.
                    return self.switch(target).await;
                }
                self.forward(batch).await
            }
        }
    }

    /// In a manual run, the root of `batch`'s newest Activity when it isn't followed yet and
    /// its directory is under the manual root.
    // ponytail: switches per batch; debounce if two agents under one root flap.
    fn newly_active_root(&self, batch: &[Activity]) -> Option<Target> {
        let Follow::Under(manual_root) = &self.config.follow else {
            return None;
        };
        let root = &batch.last()?.root_session_id;
        if self.root() == Some(root) {
            return None;
        }
        let directory = self
            .adapter
            .directory(root)
            .filter(|dir| dir.starts_with(manual_root))?;

        Some(Target {
            directory: directory.to_owned(),
            session_id: Some(root.clone()),
            root_session_id: Some(root.clone()),
        })
    }

    async fn follow_latest_root(&mut self, manual_root: &Path) -> Sent {
        let latest = async {
            let service = read_service_file(&self.config.service_file)
                .await
                .context("no OpenCode service file")?;
            latest_root_under(&Client::new(&service)?, manual_root).await
        };
        match latest.await {
            Ok(Some((id, _))) if self.root() == Some(id.as_str()) => Ok(()),
            Ok(Some((id, directory))) => {
                self.switch(Target {
                    directory,
                    session_id: Some(id.clone()),
                    root_session_id: Some(id),
                })
                .await
            }
            Ok(None) => Ok(()),
            Err(error) => {
                tracing::warn!(
                    error = format!("{error:#}"),
                    "listing OpenCode's root sessions failed"
                );
                Ok(())
            }
        }
    }

    async fn switch(&mut self, mut target: Target) -> Sent {
        // `--root` is canonical, and macOS spells /private/var as /var.
        if let Ok(canonical) = tokio::fs::canonicalize(&target.directory).await {
            target.directory = canonical;
        }
        let root_changed = self.root() != target.root_session_id.as_deref();
        self.target = Some(target.clone());
        self.out.send(Followed::Target(target)).await?;

        if root_changed {
            if let Some((_, superseded)) = self.fetch.take() {
                superseded.abort();
            }
            match self.root().map(str::to_owned) {
                Some(root) => {
                    self.gate.hold();
                    let fetch = tokio::spawn(fetch(self.config.service_file.clone(), root.clone()));
                    self.fetch = Some((root, fetch));
                }
                None => {
                    self.gate.release(&mut self.adapter, Backfill::default());
                }
            }
        }

        Ok(())
    }

    async fn release(&mut self, root: &str, backfill: anyhow::Result<Backfill>) -> Sent {
        if self.root() != Some(root) {
            return Ok(());
        }
        let backfill = backfill.unwrap_or_else(|error| {
            tracing::warn!(
                root,
                error = format!("{error:#}"),
                "loading the session's earlier calls failed"
            );
            Backfill::default()
        });

        let released = self.gate.release(&mut self.adapter, backfill);
        let mut batch = released.backfill;
        batch.extend(released.live);

        self.forward(batch).await
    }

    /// Sends the followed family's part of `batch`, commits resolved off the loop.
    async fn forward(&self, mut batch: Vec<Activity>) -> Sent {
        let Some(root) = self.root() else {
            return Ok(());
        };
        batch.retain(|activity| activity.root_session_id == root);
        if batch.is_empty() {
            return Ok(());
        }

        let commit_files = self.config.commit_files;
        let resolved = spawn_blocking(move || {
            let gap = commits::resolve(&mut batch, commit_files);
            (batch, gap)
        })
        .await;
        let (batch, gap) = match resolved {
            Ok(resolved) => resolved,
            Err(error) => std::panic::resume_unwind(error.into_panic()),
        };

        self.out.send(Followed::Activity(batch)).await?;
        if gap.is_some() {
            self.out.send(Followed::GitRescan).await?;
        }

        Ok(())
    }
}

/// The next Focus; never resolves in a manual run or once the Focus sender is gone.
async fn next_focus(follow: &mut Follow) -> Focus {
    if let Follow::Pane(focus) = follow
        && let Some(focus) = focus.recv().await
    {
        return focus;
    }
    pending().await
}

/// The pending fetch's root and result; never resolves while none is pending.
async fn fetched(fetch: &mut Option<(String, Fetch)>) -> (String, anyhow::Result<Backfill>) {
    let Some((root, handle)) = fetch else {
        return pending().await;
    };
    let backfill = match handle.await {
        Ok(backfill) => backfill,
        Err(error) => Err(error.into()),
    };

    (root.clone(), backfill)
}

async fn fetch(service_file: PathBuf, root: String) -> anyhow::Result<Backfill> {
    let service = read_service_file(&service_file)
        .await
        .context("no OpenCode service file")?;

    fetch_backfill(&Client::new(&service)?, &root, BACKFILL_CAP).await
}
