//! Loading a session family's earlier tool calls and its root's earlier replies and turn ends, and
//! folding the calls before live events.

use std::cmp::Reverse;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use agent_filetree_core::{Activity, Phase, Replied};
use anyhow::Context as _;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use tokio::task::spawn_blocking;

use super::text::Reply;
use super::{Adapter, Client, TurnEnd};
use crate::follow::REFERENCE_CAP;
use crate::tool_paths::{Unresolved, resolve_on_disk};

pub use crate::follow::BACKFILL_CAP;

/// The most messages the service returns per page.
const PAGE_SIZE: usize = 200;

/// Bounds each request from connect to the end of its body, so a hung service can't hold the
/// gate's live events forever.
pub(super) const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// A session family's earlier tool calls, mapped to Activity, the lines its root's replies named,
/// and where its root's turns ended.
#[derive(Debug, Default)]
pub struct Backfill {
    /// The family's root: the session asked for, or its topmost ancestor.
    root: String,
    /// Envelopes that teach the live Adapter the family's sessions and its still-running calls;
    /// they carry no `created`, so they never move the Adapter's Gap clock.
    seed: Vec<Value>,
    /// The kept calls' Activity, oldest first, `at` as recorded.
    activity: Vec<Activity>,
    /// The lines the root session's replies named, newest reply first.
    replies: Vec<Replied>,
    /// The root session's newest turn ends.
    turn_ends: Vec<TurnEnd>,
    /// Whether older calls were left out.
    truncated: bool,
}

/// A body whose payload sits under `data`.
#[derive(Deserialize)]
struct Body<T> {
    data: T,
}

/// One page of a listing.
#[derive(Deserialize)]
struct Page<T> {
    data: Vec<T>,
    #[serde(default)]
    cursor: Cursor,
}

#[derive(Default, Deserialize)]
struct Cursor {
    next: Option<String>,
}

/// A session's Info.
#[derive(Deserialize)]
struct Info {
    id: String,
    #[serde(rename = "parentID")]
    parent: Option<String>,
    location: Location,
}

#[derive(Deserialize)]
struct Location {
    directory: String,
}

#[derive(Deserialize)]
struct Message {
    content: Vec<Value>,
    /// Undecoded, so one of another shape doesn't fail the page and lose its calls.
    #[serde(default)]
    time: Value,
}

impl Message {
    /// Its text parts as replies in `session`, last first.
    fn replies(&self, session: &str) -> impl Iterator<Item = Reply> {
        let at = self.time["created"].as_u64().unwrap_or_default();

        self.content
            .iter()
            .rev()
            .filter(|content| content["type"] == "text")
            .filter_map(move |content| {
                Some(Reply {
                    session: session.to_owned(),
                    at,
                    text: content["text"].as_str()?.to_owned().into(),
                })
            })
    }
}

/// A message's `tool` part.
#[derive(Deserialize)]
struct ToolPart {
    id: String,
    name: String,
    state: State,
    time: Times,
}

#[derive(Deserialize)]
struct Times {
    created: u64,
    ran: Option<u64>,
    completed: Option<u64>,
}

#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "lowercase")]
enum State {
    Streaming,
    Running {
        input: Value,
    },
    Completed {
        input: Value,
        content: Value,
        #[serde(default)]
        metadata: Value,
    },
    Error {
        input: Value,
        error: Value,
    },
    #[serde(other)]
    Unknown,
}

/// A tool part and the index of the session it came from.
struct Part {
    session: usize,
    part: ToolPart,
}

/// The family's newest tool parts and its root's replies, as they are collected, session by
/// session.
#[derive(Default)]
struct Collected {
    parts: Vec<Part>,
    /// The root session's, newest first.
    replies: Vec<Reply>,
    /// Tool parts that didn't decode.
    skipped: usize,
    /// Whether older parts were dropped or left unread.
    truncated: bool,
}

impl Collected {
    fn keep_newest(&mut self, cap: usize) {
        if self.parts.len() > cap {
            self.parts
                .select_nth_unstable_by_key(cap, |p| Reverse(p.part.time.created));
            self.parts.truncate(cap);
            self.truncated = true;
        }
    }
}

/// Fetches the family `session` belongs to, keeping its `cap` newest calls and the lines its
/// root's replies name in files that exist; the Backfill names the family's root, `session`'s
/// topmost ancestor. Makes one request per ancestor, one per session-list page, one for the root's
/// turn ends and up to `cap.div_ceil(200) + 1` message pages per session, one at a time.
///
/// # Errors
///
/// When any request but the one for turn ends fails, times out, gets a non-2xx status, or returns
/// a body that doesn't decode as the route's shape.
pub async fn fetch_backfill(
    client: &Client,
    session: &str,
    cap: usize,
) -> anyhow::Result<Backfill> {
    let Body::<Info> { data: mut info } =
        get(client, &format!("/api/session/{session}"), &[]).await?;
    while let Some(parent) = &info.parent {
        Body { data: info } = get(client, &format!("/api/session/{parent}"), &[]).await?;
    }
    let sessions = family(client, info).await?;
    let turn_ends = turn_ends(client, &sessions[0].id)
        .await
        .unwrap_or_else(|error| {
            tracing::warn!(
                session,
                error = format!("{error:#}"),
                "loading the session's turn ends failed"
            );
            Vec::new()
        });

    // ponytail: trimmed after each session, so at most about 2 × cap parts plus one page are
    // held, each with its tool output; strip outputs the adapter doesn't read if memory matters.
    // The root's reply texts are held too, from every page read and outside the cap, and `replied`
    // looks up as many as 100 paths in each before the Backfill returns; keep only the newest few
    // hundred replies if a slow disk delays the feed.
    let mut collected = Collected::default();
    for (index, session) in sessions.iter().enumerate() {
        session_parts(client, (index, &session.id), cap, &mut collected).await?;
        collected.keep_newest(cap);
    }
    if collected.skipped > 0 {
        tracing::warn!(
            session,
            skipped = collected.skipped,
            "skipped unreadable OpenCode tool parts"
        );
    }

    let truncated = collected.truncated;
    let mut backfill = spawn_blocking(move || Backfill {
        replies: replied(&sessions[0], &collected.replies),
        ..build(&sessions, collected.parts)
    })
    .await?;
    backfill.turn_ends = turn_ends;
    backfill.truncated = truncated;

    Ok(backfill)
}

/// The newest turn ends of session `id`, newest first.
// ponytail: one page, so a session whose newest call came more than 200 turns ago counts as in its
// first turn; follow the cursor if that shows.
async fn turn_ends(client: &Client, id: &str) -> anyhow::Result<Vec<TurnEnd>> {
    let path = format!("/api/session/{id}/message");
    let limit = PAGE_SIZE.to_string();
    let query = [("type", "idle"), ("order", "desc"), ("limit", &limit)];
    let page: Page<Value> = get(client, &path, &query).await?;

    let ends = page
        .data
        .iter()
        .filter_map(|message| TurnEnd::from_message(id, message));
    Ok(ends.collect())
}

/// `root`'s Info followed by every descendant's, breadth-first, so parents precede children.
async fn family(client: &Client, root: Info) -> anyhow::Result<Vec<Info>> {
    let mut sessions = vec![root];
    let mut next_to_list = 0;
    while let Some(session) = sessions.get(next_to_list) {
        let id = session.id.clone();
        next_to_list += 1;

        let mut cursor: Option<String> = None;
        loop {
            let page: Page<Info> = match &cursor {
                None => get(client, "/api/session", &[("parentID", &id)]).await?,
                Some(cursor) => get(client, "/api/session", &[("cursor", cursor)]).await?,
            };
            cursor = page.cursor.next;
            let last_page = page.data.is_empty() || cursor.is_none();
            sessions.extend(page.data);
            if last_page {
                break;
            }
        }
    }

    Ok(sessions)
}

/// The most recently updated root session whose directory is under `root`, with that directory.
pub(super) async fn latest_root_under(
    client: &Client,
    root: &Path,
) -> anyhow::Result<Option<(String, PathBuf)>> {
    const ROOTS_PER_PAGE: usize = 100;
    let limit = ROOTS_PER_PAGE.to_string();
    let mut cursor: Option<String> = None;

    // ponytail: 10 pages of 100 roots; raise it if users run more than 1,000 sessions elsewhere.
    for _ in 0..10 {
        let page: Page<Info> = match &cursor {
            None => {
                get(
                    client,
                    "/api/session",
                    &[("parentID", "null"), ("limit", &limit)],
                )
                .await?
            }
            Some(cursor) => get(client, "/api/session", &[("cursor", cursor)]).await?,
        };
        cursor = page.cursor.next;

        let last_page = page.data.len() < ROOTS_PER_PAGE || cursor.is_none();
        let latest = page
            .data
            .into_iter()
            .find(|info| Path::new(&info.location.directory).starts_with(root));
        if let Some(info) = latest {
            return Ok(Some((info.id, info.location.directory.into())));
        }
        if last_page {
            break;
        }
    }

    Ok(None)
}

/// Adds the newest tool parts of session `id`, at `index` in the family, to `collected`,
/// stopping once it has `cap` of them or has read `cap.div_ceil(PAGE_SIZE) + 1` pages. The root
/// session, at 0, adds the replies on those pages too.
async fn session_parts(
    client: &Client,
    (index, id): (usize, &str),
    cap: usize,
    collected: &mut Collected,
) -> anyhow::Result<()> {
    let path = format!("/api/session/{id}/message");
    let limit = PAGE_SIZE.to_string();
    let mut cursor: Option<String> = None;
    let mut parts_found = 0;

    for _ in 0..=cap.div_ceil(PAGE_SIZE) {
        let page: Page<Message> = match &cursor {
            None => {
                let query = [("type", "assistant"), ("order", "desc"), ("limit", &limit)];
                get(client, &path, &query).await?
            }
            Some(cursor) => {
                let query = [("type", "assistant"), ("limit", &limit), ("cursor", cursor)];
                get(client, &path, &query).await?
            }
        };
        cursor = page.cursor.next;

        let empty = page.data.is_empty();
        if index == 0 {
            let replies = page.data.iter().flat_map(|message| message.replies(id));
            collected.replies.extend(replies);
        }
        let tool_contents = page
            .data
            .into_iter()
            .flat_map(|message| message.content)
            .filter(|content| content["type"] == "tool");
        for content in tool_contents {
            match serde_json::from_value(content) {
                Ok(part) => {
                    parts_found += 1;
                    collected.parts.push(Part {
                        session: index,
                        part,
                    });
                }
                Err(_) => collected.skipped += 1,
            }
        }

        if parts_found >= cap || empty || cursor.is_none() {
            break;
        }
    }

    collected.truncated |= cursor.is_some();
    Ok(())
}

async fn get<T: DeserializeOwned + Send + 'static>(
    client: &Client,
    path: &str,
    query: &[(&str, &str)],
) -> anyhow::Result<T> {
    let fetch = async {
        let request = client.get(path, query)?.timeout(REQUEST_TIMEOUT);
        let body = request.send().await?.error_for_status()?.bytes().await?;

        anyhow::Ok(spawn_blocking(move || serde_json::from_slice(&body)).await??)
    };
    fetch.await.with_context(|| format!("GET {path}"))
}

/// The lines `replies`, newest first, name in files under `root`'s directory, stopping once it
/// has [`REFERENCE_CAP`] of them. Blocking: it looks each file up.
fn replied(root: &Info, replies: &[Reply]) -> Vec<Replied> {
    let directory = Path::new(&root.location.directory);
    let directory = directory
        .canonicalize()
        .unwrap_or_else(|_| directory.to_path_buf());

    let mut references_found = 0;
    let mut named = Vec::new();
    for reply in replies {
        if references_found >= REFERENCE_CAP {
            break;
        }
        if let Some(one) = reply.replied(&directory, Path::is_file) {
            references_found += one.references.len();
            named.push(one);
        }
    }

    named
}

/// Maps `parts` through a fresh [`Adapter`] as the live stream would have sent them. Blocking: it
/// looks up the paths they name.
fn build(sessions: &[Info], parts: Vec<Part>) -> Backfill {
    let session_envelopes: Vec<Value> = sessions.iter().map(session_created).collect();

    let mut seed = session_envelopes.clone();
    let mut tool_envelopes = Vec::new();
    for Part { session, part } in parts {
        let envelopes = part_envelopes(&sessions[session], part);
        seed.extend(envelopes.seed);
        tool_envelopes.extend(envelopes.mapped);
    }
    tool_envelopes.sort_by_key(|envelope| envelope["created"].as_u64());

    let mut adapter = Adapter::default();
    for envelope in &session_envelopes {
        adapter.event(envelope);
    }
    // By value, so each envelope's output is freed once the record that copies it is made.
    let records = tool_envelopes
        .into_iter()
        .flat_map(|envelope| adapter.event(&envelope))
        .collect();

    Backfill {
        root: sessions[0].id.clone(),
        seed,
        activity: resolve_on_disk(records),
        replies: Vec::new(),
        turn_ends: Vec::new(),
        truncated: false,
    }
}

fn session_created(info: &Info) -> Value {
    let location = json!({ "directory": info.location.directory });
    let mut data = json!({ "sessionID": info.id, "location": location });
    if let Some(parent) = &info.parent {
        data["parentID"] = json!(parent);
    }

    json!({ "type": "session.created", "location": location, "data": data })
}

/// A part's events: those mapped to the Backfill's Activity, and those seeded into the live
/// Adapter.
struct PartEnvelopes {
    mapped: Vec<Value>,
    seed: Vec<Value>,
}

/// The events the live stream sends for `part`, as far as its state has got. A settled call is
/// mapped; a running one is mapped and seeded, so its live end still maps; one whose input is
/// still streaming, or whose status is unknown, is only seeded, so its live `called` starts it.
fn part_envelopes(session: &Info, part: ToolPart) -> PartEnvelopes {
    let ToolPart {
        id,
        name,
        state,
        time,
    } = part;
    let ran = time.ran.unwrap_or(time.created);
    let ended = time.completed.unwrap_or(ran);

    // Payloads are moved in, not `json!`-copied: they hold whole tool outputs.
    let envelope = |kind: &str, created: u64, fields: Vec<(&str, Value)>| {
        let mut data: Map<String, Value> = fields
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect();
        data.insert("sessionID".to_owned(), json!(session.id));
        data.insert("id".to_owned(), json!(id));
        let location = json!({ "directory": session.location.directory });
        json!({ "type": kind, "created": created, "location": location, "data": data })
    };
    let started = envelope(
        "session.tool.input.started",
        time.created,
        vec![("name", name.into())],
    );
    let called = |input| envelope("session.tool.called", ran, vec![("input", input)]);

    match state {
        State::Completed {
            input,
            content,
            metadata,
        } => {
            let success = vec![("content", content), ("metadata", metadata)];
            let success = envelope("session.tool.success", ended, success);
            PartEnvelopes {
                mapped: vec![started, called(input), success],
                seed: Vec::new(),
            }
        }
        State::Error { input, error } => {
            let failed = envelope("session.tool.failed", ended, vec![("error", error)]);
            PartEnvelopes {
                mapped: vec![started, called(input), failed],
                seed: Vec::new(),
            }
        }
        State::Running { input } => {
            let mapped = vec![started, called(input)];
            PartEnvelopes {
                seed: mapped.iter().map(without_created).collect(),
                mapped,
            }
        }
        State::Streaming | State::Unknown => PartEnvelopes {
            mapped: Vec::new(),
            seed: vec![without_created(&started)],
        },
    }
}

fn without_created(envelope: &Value) -> Value {
    let mut envelope = envelope.clone();
    if let Some(fields) = envelope.as_object_mut() {
        fields.remove("created");
    }
    envelope
}

/// Folds a family's Backfill before the live events that arrive while it loads, and drops
/// live phases the Backfill already holds.
///
/// `live` and `release` must be given the same [`Adapter`], the one that maps the live stream.
/// The gate does not remember live Activity mapped before `hold`, because that set would grow
/// without bound, so the store must tolerate a repeated `(callId, phase)`.
#[derive(Debug, Default)]
pub struct BackfillGate {
    /// `Some` while a Backfill loads: the live events to map on release.
    held: Option<Vec<Value>>,
    /// The `(callId, phase)` pairs the last released Backfill holds; replaced on each release,
    /// so it never outgrows the cap.
    seen: HashSet<(String, Phase)>,
}

/// What [`BackfillGate::release`] hands the store.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Released {
    /// Earlier calls, oldest first, each `at` as recorded: fold them before any of the
    /// family's live Activity, so the feed lists them first and their badges fold in time
    /// order: a Backfill is longer than the store's refold window.
    pub backfill: Vec<Activity>,
    /// Live events that arrived while the Backfill loaded, minus phases it already held.
    pub live: Vec<Unresolved>,
    /// The root session's turn ends the Backfill holds, then every session's that arrived while
    /// it loaded: fold the root's after both lists of Activity, because the store drops a turn
    /// end of a family with none.
    pub turn_ends: Vec<TurnEnd>,
    /// Older calls were left out: the feed shows "older activity not loaded".
    pub truncated: bool,
}

impl Backfill {
    /// The family's root session.
    #[must_use]
    pub fn root(&self) -> &str {
        &self.root
    }

    /// Takes the lines the root session's replies named, newest reply first.
    pub fn take_replies(&mut self) -> Vec<Replied> {
        std::mem::take(&mut self.replies)
    }
}

impl BackfillGate {
    /// Holds live events back until `release`. Call on focus, before starting the fetch. When
    /// the followed family changes while a fetch is loading, drop that superseded fetch's result
    /// rather than releasing it.
    pub fn hold(&mut self) {
        self.held.get_or_insert_default();
    }

    /// Whether a Backfill loads, so `release` will hand over what arrives meanwhile.
    #[must_use]
    pub fn is_holding(&self) -> bool {
        self.held.is_some()
    }

    /// Maps one live event, or holds it while a Backfill loads (then returns `[]`).
    pub fn live(&mut self, adapter: &mut Adapter, event: Value) -> Vec<Unresolved> {
        if let Some(held) = self.held.as_mut() {
            held.push(event);
            return Vec::new();
        }
        self.map(adapter, &event)
    }

    /// Releases `backfill` (`Backfill::default()` when the fetch failed), then the held events.
    /// It first seeds `adapter` with the family's sessions and in-flight calls, so a child first
    /// seen live joins its root and a running call's live end still maps. Pass only the Backfill
    /// of the family currently followed, never a superseded fetch's.
    pub fn release(&mut self, adapter: &mut Adapter, backfill: Backfill) -> Released {
        self.seen = backfill
            .activity
            .iter()
            .map(|activity| (activity.call_id.clone(), activity.phase))
            .collect();

        for envelope in &backfill.seed {
            adapter.event(envelope);
        }

        let held = self.held.take().unwrap_or_default();
        let live = held
            .iter()
            .flat_map(|event| self.map(adapter, event))
            .collect();
        let mut turn_ends = backfill.turn_ends;
        turn_ends.extend(held.iter().filter_map(TurnEnd::from_event));

        Released {
            backfill: backfill.activity,
            live,
            turn_ends,
            truncated: backfill.truncated,
        }
    }

    fn map(&self, adapter: &mut Adapter, event: &Value) -> Vec<Unresolved> {
        let mut records = adapter.event(event);
        records.retain(|Unresolved { activity, .. }| {
            !self
                .seen
                .contains(&(activity.call_id.clone(), activity.phase))
        });
        records
    }
}
