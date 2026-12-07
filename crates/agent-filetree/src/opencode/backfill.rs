//! Loading a session family's earlier tool calls, and folding them before live events.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use agent_filetree_core::{Activity, Phase};
use serde_json::{Value, json};
use tokio::task::spawn_blocking;
use tokio::time::timeout;

use super::{Adapter, Client};

/// The newest calls kept per session family.
pub const BACKFILL_CAP: usize = 2_000;

/// The most messages the service returns per page.
const PAGE_SIZE: usize = 200;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// A session family's earlier tool calls, mapped to Activity.
#[derive(Debug, Default)]
pub struct Backfill {
    /// Envelopes that teach the live Adapter the family's sessions and its still-running calls;
    /// they carry no `created`, so they never move the Adapter's Gap clock.
    seed: Vec<Value>,
    /// The kept calls' Activity, oldest first, `at` as recorded.
    activity: Vec<Activity>,
    /// Whether older calls were left out.
    truncated: bool,
}

/// Fetches the family rooted at `root`, keeping its `cap` newest calls.
///
/// # Errors
///
/// When any request fails, times out, gets a non-2xx status, or returns a body that isn't JSON.
pub async fn fetch_backfill(client: &Client, root: &str, cap: usize) -> anyhow::Result<Backfill> {
    let root = get_json(client, &format!("/api/session/{root}"), &[]).await?["data"].take();
    let sessions = family(client, root).await?;

    // ponytail: kept parts hold their tool output until mapped (worst case cap × output size);
    // strip outputs the adapter doesn't read if memory ever matters.
    let mut parts = Vec::new();
    let mut more = false;
    for session in &sessions {
        let id = session["id"].as_str().unwrap_or_default();
        more |= session_parts(client, id, cap, &mut parts).await?;
    }

    Ok(spawn_blocking(move || build(&sessions, parts, more, cap)).await?)
}

/// `root`'s Info followed by every descendant's, breadth-first, so parents precede children.
async fn family(client: &Client, root: Value) -> anyhow::Result<Vec<Value>> {
    let mut sessions = vec![root];
    let mut next = 0;
    while let Some(session) = sessions.get(next) {
        let id = session["id"].as_str().unwrap_or_default().to_owned();
        next += 1;

        let mut cursor: Option<String> = None;
        loop {
            let mut page = match &cursor {
                None => get_json(client, "/api/session", &[("parentID", &id)]).await?,
                Some(cursor) => get_json(client, "/api/session", &[("cursor", cursor)]).await?,
            };
            cursor = next_cursor(&page);
            let children = take_array(&mut page["data"]);
            let done = children.is_empty() || cursor.is_none();
            sessions.extend(children);
            if done {
                break;
            }
        }
    }

    Ok(sessions)
}

/// Pushes `session`'s newest tool parts onto `parts`, stopping once it has `cap` of them or
/// has read `cap / PAGE_SIZE + 1` pages. Returns whether pages remained.
async fn session_parts(
    client: &Client,
    session: &str,
    cap: usize,
    parts: &mut Vec<(String, Value)>,
) -> anyhow::Result<bool> {
    let path = format!("/api/session/{session}/message");
    let limit = PAGE_SIZE.to_string();
    let mut cursor: Option<String> = None;
    let mut found = 0;

    for _ in 0..=cap.div_ceil(PAGE_SIZE) {
        let mut page = match &cursor {
            None => {
                let query = [("type", "assistant"), ("order", "desc"), ("limit", &limit)];
                get_json(client, &path, &query).await?
            }
            Some(cursor) => {
                let query = [("type", "assistant"), ("limit", &limit), ("cursor", cursor)];
                get_json(client, &path, &query).await?
            }
        };
        cursor = next_cursor(&page);

        let messages = take_array(&mut page["data"]);
        let empty = messages.is_empty();
        let tools = messages
            .into_iter()
            .flat_map(|mut message| take_array(&mut message["content"]))
            .filter(|part| part["type"] == "tool");
        for part in tools {
            found += 1;
            parts.push((session.to_owned(), part));
        }

        if found >= cap || empty || cursor.is_none() {
            break;
        }
    }

    Ok(cursor.is_some())
}

async fn get_json(client: &Client, path: &str, query: &[(&str, &str)]) -> anyhow::Result<Value> {
    let response = timeout(REQUEST_TIMEOUT, client.get(path, query)?.send()).await??;
    let body = timeout(REQUEST_TIMEOUT, response.error_for_status()?.bytes()).await??;

    Ok(spawn_blocking(move || serde_json::from_slice(&body)).await??)
}

fn next_cursor(page: &Value) -> Option<String> {
    page["cursor"]["next"].as_str().map(str::to_owned)
}

fn take_array(value: &mut Value) -> Vec<Value> {
    match value.take() {
        Value::Array(items) => items,
        _ => Vec::new(),
    }
}

/// Keeps the `cap` newest `parts` and maps them through a fresh [`Adapter`] as the live stream
/// would have sent them.
fn build(sessions: &[Value], mut parts: Vec<(String, Value)>, more: bool, cap: usize) -> Backfill {
    parts.sort_by_key(|(_, part)| Reverse(part["time"]["created"].as_u64()));
    let truncated = more || parts.len() > cap;
    parts.truncate(cap);

    let dirs: HashMap<&str, &str> = sessions
        .iter()
        .filter_map(|s| Some((s["id"].as_str()?, s["location"]["directory"].as_str()?)))
        .collect();
    let session_envelopes: Vec<Value> = sessions.iter().map(session_created).collect();

    let mut seed = session_envelopes.clone();
    let mut tool_envelopes = Vec::new();
    for (session, part) in &parts {
        let dir = dirs.get(session.as_str()).copied().unwrap_or_default();
        let envelopes = part_envelopes(session, dir, part);
        match part["state"]["status"].as_str() {
            Some("running") => seed.extend(envelopes.iter().map(without_created)),
            Some("streaming") => {
                seed.extend(envelopes.iter().map(without_created));
                continue;
            }
            _ => {}
        }
        tool_envelopes.extend(envelopes);
    }
    tool_envelopes.sort_by_key(|envelope| envelope["created"].as_u64());

    let mut adapter = Adapter::default();
    for envelope in &session_envelopes {
        adapter.event(envelope);
    }
    let activity = tool_envelopes
        .iter()
        .flat_map(|envelope| adapter.event(envelope))
        .collect();

    Backfill {
        seed,
        activity,
        truncated,
    }
}

fn session_created(info: &Value) -> Value {
    let location = json!({ "directory": info["location"]["directory"] });
    let mut data = json!({ "sessionID": info["id"], "location": location });
    if let Some(parent) = info.get("parentID") {
        data["parentID"] = parent.clone();
    }

    json!({ "type": "session.created", "location": location, "data": data })
}

/// The events the live stream sends for `part`, as far as its state has got.
fn part_envelopes(session: &str, dir: &str, part: &Value) -> Vec<Value> {
    let envelope = |kind: &str, created: &Value, mut data: Value| {
        data["sessionID"] = json!(session);
        data["id"] = part["id"].clone();
        json!({ "type": kind, "created": created, "location": { "directory": dir }, "data": data })
    };
    let time = &part["time"];
    let state = &part["state"];
    let ran = if time["ran"].is_null() {
        &time["created"]
    } else {
        &time["ran"]
    };
    let ended = if time["completed"].is_null() {
        ran
    } else {
        &time["completed"]
    };

    let mut envelopes = vec![envelope(
        "session.tool.input.started",
        &time["created"],
        json!({ "name": part["name"] }),
    )];
    if state["status"] == "streaming" {
        return envelopes;
    }
    envelopes.push(envelope(
        "session.tool.called",
        ran,
        json!({ "input": state["input"] }),
    ));
    match state["status"].as_str() {
        Some("completed") => envelopes.push(envelope(
            "session.tool.success",
            ended,
            json!({ "content": state["content"], "metadata": state["metadata"] }),
        )),
        Some("error") => envelopes.push(envelope(
            "session.tool.failed",
            ended,
            json!({ "error": state["error"] }),
        )),
        _ => {}
    }

    envelopes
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
#[derive(Debug, Default)]
pub struct BackfillGate {
    held: Option<Vec<Value>>,
    seen: HashSet<(String, Phase)>,
}

/// What [`BackfillGate::release`] hands the store.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Released {
    /// History: fold without shimmer; `at` is the recorded time.
    pub backfill: Vec<Activity>,
    /// Live events that arrived while the Backfill loaded, minus phases it already held.
    pub live: Vec<Activity>,
    /// Older calls were left out: the feed shows "older activity not loaded".
    pub truncated: bool,
}

impl BackfillGate {
    /// Holds live events back until `release`. Call on focus, before starting the fetch.
    pub fn hold(&mut self) {
        self.held.get_or_insert_with(Vec::new);
    }

    /// Maps one live event, or holds it while a Backfill loads (then returns `[]`).
    pub fn live(&mut self, adapter: &mut Adapter, event: Value) -> Vec<Activity> {
        if let Some(held) = self.held.as_mut() {
            held.push(event);
            return Vec::new();
        }
        self.map(adapter, &event)
    }

    /// Releases `backfill` (`Backfill::default()` when the fetch failed), then the held events.
    pub fn release(&mut self, adapter: &mut Adapter, backfill: Backfill) -> Released {
        self.seen = backfill
            .activity
            .iter()
            .map(|activity| (activity.call_id.clone(), activity.phase))
            .collect();

        for envelope in &backfill.seed {
            adapter.event(envelope);
        }

        let live = self
            .held
            .take()
            .unwrap_or_default()
            .iter()
            .flat_map(|event| self.map(adapter, event))
            .collect();

        Released {
            backfill: backfill.activity,
            live,
            truncated: backfill.truncated,
        }
    }

    fn map(&self, adapter: &mut Adapter, event: &Value) -> Vec<Activity> {
        let mut activity = adapter.event(event);
        activity.retain(|a| !self.seen.contains(&(a.call_id.clone(), a.phase)));
        activity
    }
}
