//! Following the focused session's family from the event stream into Activity.

use std::future::pending;
use std::path::{Path, PathBuf};

use agent_filetree_core::{Activity, Focus, Gap};
use anyhow::Context as _;
use tokio::sync::mpsc::{self, error::SendError};
use tokio::task::{JoinSet, spawn_blocking};

use super::backfill::latest_root_under;
use super::stream::read_service_file;
use super::{
    Adapter, Backfill, BackfillGate, Client, ConnectionState, StreamLimits, Update, fetch_backfill,
    follow,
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

/// What [`follow_session`] follows, and the clock, git lookup and Backfill cap it uses.
#[derive(Debug)]
pub struct FollowConfig {
    pub service_file: PathBuf,
    pub limits: StreamLimits,
    pub follow: Follow,
    /// Epoch milliseconds now, for the Gap a reconnect opens.
    pub now: fn() -> u64,
    /// `commits::git_commit_files` outside tests.
    pub commit_files: fn(&Path, &str) -> anyhow::Result<Vec<PathBuf>>,
    /// The most earlier calls a family's Backfill keeps; [`super::BACKFILL_CAP`] outside tests.
    pub backfill_cap: usize,
}

/// The session the companion shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub directory: PathBuf,
    /// `None` on the agent's home screen.
    pub session: Option<SessionIds>,
}

/// A session and the root of its family.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionIds {
    pub id: String,
    pub root: String,
}

impl SessionIds {
    fn root(root: String) -> Self {
        Self {
            id: root.clone(),
            root,
        }
    }
}

impl From<Focus> for Target {
    fn from(focus: Focus) -> Self {
        Self {
            directory: focus.directory,
            session: focus
                .session_id
                .zip(focus.root_session_id)
                .map(|(id, root)| SessionIds { id, root }),
        }
    }
}

/// What [`follow_session`] sends.
#[derive(Debug, PartialEq)]
pub enum Followed {
    /// The stream's connection changed.
    Connection(ConnectionState),
    /// The session to show changed, or its directory moved.
    Target(Target),
    /// The followed family's Activity, oldest first, commits resolved.
    Activity(Vec<Activity>),
    /// The stream reconnected; events in the Gap may be lost.
    EventsLost(Gap),
    /// A commit's files could not be read.
    GitRescan,
    /// The followed family's Backfill left its older calls out; holds the root session id.
    Truncated(String),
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
        fetches: JoinSet::new(),
    };
    // Returning drops `updates`, which stops the stream.
    tokio::join!(stream, follower.run(updates));
}

/// The one owner of the live [`Adapter`] and its [`BackfillGate`], as the gate requires.
struct Follower {
    config: FollowConfig,
    out: mpsc::Sender<Followed>,
    adapter: Adapter,
    gate: BackfillGate,
    target: Option<Target>,
    /// The followed root's Backfill while it loads, keyed by the root it was asked for; at most
    /// one, though one aborted too late may still finish.
    fetches: JoinSet<(String, anyhow::Result<Backfill>)>,
}

type Sent = Result<(), SendError<Followed>>;

impl Follower {
    async fn run(mut self, mut updates: mpsc::Receiver<Update>) {
        loop {
            let sent = tokio::select! {
                update = updates.recv() => match update {
                    Some(update) => self.update(update).await,
                    None => return,
                },
                focus = next_focus(&mut self.config.follow) => self.switch(focus.into()).await,
                Some(joined) = self.fetches.join_next() => match joined {
                    Ok((root, backfill)) => self.release(&root, backfill).await,
                    Err(error) if error.is_cancelled() => Ok(()),
                    Err(error) => std::panic::resume_unwind(error.into_panic()),
                },
                () = self.out.closed() => return,
            };
            if sent.is_err() {
                return;
            }
        }
    }

    fn root(&self) -> Option<&str> {
        Some(&self.target.as_ref()?.session.as_ref()?.root)
    }

    async fn update(&mut self, update: Update) -> Sent {
        match update {
            Update::State(state) => {
                let connected = matches!(state, ConnectionState::Connected { .. });
                let gap = connected
                    .then(|| self.adapter.connected((self.config.now)()))
                    .flatten();
                if let Some(gap) = gap {
                    self.out.send(Followed::EventsLost(gap)).await?;
                }
                self.out.send(Followed::Connection(state)).await?;

                // The Backfill brings back the gap's calls and the sessions created in it.
                if gap.is_some() && self.root().is_some() {
                    self.reload();
                }
                if connected && let Follow::Under(root) = &self.config.follow {
                    let root = root.clone();
                    self.follow_latest_root(&root).await?;
                }

                Ok(())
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
            session: Some(SessionIds::root(root.clone())),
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
                    session: Some(SessionIds::root(id)),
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
        let root_changed = self.root() != target.session.as_ref().map(|ids| ids.root.as_str());
        self.target = Some(target.clone());
        self.out.send(Followed::Target(target)).await?;

        if root_changed {
            self.reload();
        }

        Ok(())
    }

    /// Drops any pending fetch and loads the followed family's Backfill, holding live events
    /// until it arrives; on the home screen, releases them instead.
    fn reload(&mut self) {
        self.fetches.abort_all();
        let Some(root) = self.root().map(str::to_owned) else {
            self.gate.release(&mut self.adapter, Backfill::default());
            return;
        };

        self.gate.hold();
        let service_file = self.config.service_file.clone();
        let cap = self.config.backfill_cap;
        self.fetches.spawn(async move {
            let backfill = fetch(&service_file, &root, cap).await;
            (root, backfill)
        });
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

        // A manual run can first see a child, its session.created missed; follow its root.
        if !backfill.root().is_empty()
            && backfill.root() != root
            && let Some(target) = self.target.as_mut()
        {
            target.session = Some(SessionIds::root(backfill.root().to_owned()));
            let target = target.clone();
            self.out.send(Followed::Target(target)).await?;
        }

        let released = self.gate.release(&mut self.adapter, backfill);
        let truncated = released.truncated;
        let mut batch = released.backfill;
        batch.extend(released.live);

        self.forward(batch).await?;
        if truncated && let Some(root) = self.root() {
            self.out.send(Followed::Truncated(root.to_owned())).await?;
        }

        Ok(())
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

async fn fetch(service_file: &Path, root: &str, cap: usize) -> anyhow::Result<Backfill> {
    let service = read_service_file(service_file)
        .await
        .context("no OpenCode service file")?;

    fetch_backfill(&Client::new(&service)?, root, cap).await
}
