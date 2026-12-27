//! Following the focused session's family from the event stream into Activity, its root's prompts
//! and replies into the files they name, and where its root's turns end.

use std::future::pending;
use std::path::{Path, PathBuf};

use agent_filetree_core::{Activity, Focus};
use anyhow::Context as _;
use tokio::sync::mpsc::{self, error::SendError};
use tokio::task::{JoinSet, spawn_blocking};

use super::backfill::latest_root_under;
use super::stream::read_service_file;
use super::text::{Prompt, Reply};
use super::{
    Adapter, Backfill, BackfillGate, Client, StreamLimits, TurnEnd, Update, fetch_backfill,
};
use crate::follow::{self, ConnectionState, Followed, SessionIds, Target};
use crate::tool_paths::{Unresolved, resolve_on_disk};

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

/// Follows the service and the target until `out` closes.
pub async fn follow_session(config: FollowConfig, out: mpsc::Sender<Followed>) {
    let (updates_tx, updates) = mpsc::channel(64);
    let stream = super::follow(config.service_file.clone(), config.limits, updates_tx);
    let follower = Follower {
        config,
        out,
        adapter: Adapter::default(),
        gate: BackfillGate::default(),
        target: None,
        early_prompt: None,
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
    /// The newest prompt to a session other than the followed root. A new session's first prompt
    /// arrives before its Focus does, and the Backfill reads no prompts.
    early_prompt: Option<Prompt>,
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
                focus = next_focus(&mut self.config.follow) => self.focus(focus).await,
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

    async fn focus(&mut self, focus: Focus) -> Sent {
        let exited = focus.ended.then_some(focus.agent);
        self.switch(focus.into()).await?;

        if let Some(agent) = exited {
            self.out.send(Followed::Exited(agent)).await?;
        }

        Ok(())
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
                if let Some(prompt) = Prompt::from_event(&event) {
                    if self.root() == Some(&prompt.session) {
                        self.send_prompt(prompt).await?;
                    } else {
                        self.early_prompt = Some(prompt);
                    }
                }
                // A session's replies from before it became the root come with its Backfill.
                if let Some(reply) = Reply::from_event(&event)
                    && self.root() == Some(&reply.session)
                {
                    self.send_reply(reply).await?;
                }
                // One that arrives while the Backfill loads is released with it.
                if !self.gate.is_holding()
                    && let Some(end) = TurnEnd::from_event(&event)
                {
                    self.send_turn_ends(vec![end]).await?;
                }
                let batch = self.gate.live(&mut self.adapter, event);
                if let Some(target) = self.newly_active_root(&batch) {
                    // The switch's Backfill carries this batch's calls, keeping them in order.
                    return self.switch(target).await;
                }
                self.forward(Vec::new(), batch).await
            }
        }
    }

    /// In a manual run, the root of `batch`'s newest Activity when it isn't followed yet and
    /// its directory is under the manual root.
    // ponytail: switches per batch; debounce if two agents under one root flap.
    fn newly_active_root(&self, batch: &[Unresolved]) -> Option<Target> {
        let Follow::Under(manual_root) = &self.config.follow else {
            return None;
        };
        let root = &batch.last()?.activity.root_session_id;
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
            at: 0,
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
                    at: 0,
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

    async fn switch(&mut self, target: Target) -> Sent {
        let target = follow::canonical(target).await;
        let root = target.session.as_ref().map(|ids| ids.root.as_str());
        let root_changed = self.root() != root;
        let early_prompt = self
            .early_prompt
            .take_if(|prompt| root == Some(prompt.session.as_str()));

        self.target = Some(target.clone());
        self.out.send(Followed::Target(target)).await?;
        if let Some(prompt) = early_prompt {
            self.send_prompt(prompt).await?;
        }

        if root_changed {
            self.reload();
        }

        Ok(())
    }

    /// Sends the files `prompt`, one to the followed root, names, when any exists.
    async fn send_prompt(&self, prompt: Prompt) -> Sent {
        self.send_found(move |directory| {
            let prompts = vec![prompt.prompted(directory, Path::exists)?];
            let root = prompt.session;
            Some(Followed::Prompts { root, prompts })
        })
        .await
    }

    /// Sends the lines `reply`, one in the followed root, names, when any is in a file that
    /// exists.
    async fn send_reply(&self, reply: Reply) -> Sent {
        self.send_found(move |directory| {
            let replies = vec![reply.replied(directory, Path::is_file)?];
            let root = reply.session;
            Some(Followed::Replies { root, replies })
        })
        .await
    }

    /// Sends those of `ends` that are the followed root's, if any: a subagent's turn is part of
    /// its root's.
    async fn send_turn_ends(&self, ends: Vec<TurnEnd>) -> Sent {
        let Some(root) = self.root() else {
            return Ok(());
        };
        let ats: Vec<u64> = ends
            .into_iter()
            .filter(|end| end.session == root)
            .map(|end| end.at)
            .collect();

        if !ats.is_empty() {
            let root = root.to_owned();
            self.out.send(Followed::TurnEnds { root, ats }).await?;
        }

        Ok(())
    }

    /// Sends what `look_up` finds under the target's directory, if anything; runs it off the
    /// loop.
    async fn send_found(
        &self,
        look_up: impl FnOnce(&Path) -> Option<Followed> + Send + 'static,
    ) -> Sent {
        let Some(target) = &self.target else {
            return Ok(());
        };
        let directory = target.directory.clone();

        if let Some(found) = off_loop(move || look_up(&directory)).await {
            self.out.send(found).await?;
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
        let mut backfill = backfill.unwrap_or_else(|error| {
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

        let replies = backfill.take_replies();
        let released = self.gate.release(&mut self.adapter, backfill);
        let truncated = released.truncated;

        self.forward(released.backfill, released.live).await?;
        self.send_turn_ends(released.turn_ends).await?;
        if !replies.is_empty()
            && let Some(root) = self.root().map(str::to_owned)
        {
            self.out.send(Followed::Replies { root, replies }).await?;
        }
        if truncated && let Some(root) = self.root() {
            self.out.send(Followed::Truncated(root.to_owned())).await?;
        }

        Ok(())
    }

    /// Sends the followed family's part of `earlier`, then of `live`, in one batch, with the paths
    /// and commits they name looked up off the loop.
    async fn forward(&self, earlier: Vec<Activity>, mut live: Vec<Unresolved>) -> Sent {
        let Some(root) = self.root() else {
            return Ok(());
        };
        live.retain(|record| record.activity.root_session_id == root);

        let mut batch = earlier;
        if live.iter().any(Unresolved::needs_lookup) {
            batch.extend(off_loop(move || resolve_on_disk(live)).await);
        } else {
            batch.extend(live.into_iter().map(|record| record.activity));
        }

        follow::forward(&self.out, root, batch, self.config.commit_files).await
    }
}

/// Runs `look_up`, which touches the file system, off the loop.
async fn off_loop<T: Send + 'static>(look_up: impl FnOnce() -> T + Send + 'static) -> T {
    match spawn_blocking(look_up).await {
        Ok(found) => found,
        Err(error) => std::panic::resume_unwind(error.into_panic()),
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
