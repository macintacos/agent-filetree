use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use agent_filetree_core::{Activity, Agent, Gap, Kind, Phase, WriteKind};
use serde_json::Value;

const KNOWN_TOOLS: [&str; 9] = [
    "read",
    "write",
    "edit",
    "patch",
    "shell",
    "grep",
    "glob",
    "subagent",
    "todowrite",
];

/// Joins `OpenCode`'s tool events into Activity and ties each session to its root.
#[derive(Debug, Default)]
pub struct Adapter {
    sessions: HashMap<String, Session>,
    /// Calls between `session.tool.input.started` and their end, keyed by `data.id`.
    calls: HashMap<String, Call>,
    /// Event types and tool ids already logged as unknown.
    reported: HashSet<String>,
    /// When the last event was created, or the stream last connected (epoch ms).
    last_seen: Option<u64>,
}

#[derive(Debug, Clone)]
struct Session {
    dir: Option<PathBuf>,
    root: String,
    parent: Option<String>,
}

#[derive(Debug)]
struct Call {
    session: String,
    tool: String,
    input: Value,
}

/// One tool event, with the call and session it belongs to.
struct Ended<'a> {
    id: &'a str,
    call: &'a Call,
    session: &'a Session,
    dir: &'a Path,
    at: u64,
}

impl Adapter {
    /// Notes that the stream connected at `now` (epoch ms). The first connection gives `None`;
    /// each later one follows an outage and gives the Gap since the last event seen.
    pub fn connected(&mut self, now: u64) -> Option<Gap> {
        let gap = self.last_seen.map(|from| Gap {
            agent: Agent::Opencode,
            from,
            to: now,
        });
        self.last_seen = Some(now);

        gap
    }

    /// The Activity `event` starts or ends; most events map to none.
    pub fn event(&mut self, event: &Value) -> Vec<Activity> {
        if let Some(created) = event["created"].as_u64() {
            self.last_seen = Some(created);
        }

        let Some(data) = event.get("data").filter(|data| data.is_object()) else {
            return Vec::new();
        };
        let kind = event["type"].as_str().unwrap_or_default();
        let at = event["created"].as_u64().unwrap_or(0);
        let envelope_dir = event["location"]["directory"].as_str();

        if let Some(sid) = data["sessionID"].as_str()
            && let Some(dir) = envelope_dir
        {
            self.sessions
                .entry(sid.to_owned())
                .or_insert_with(|| own_root(sid, Some(dir.into())));
        }

        match kind {
            "session.created" => {
                self.session_created(data, envelope_dir);
                Vec::new()
            }
            "session.moved" => {
                self.session_moved(data);
                Vec::new()
            }
            "session.tool.input.started" => {
                self.input_started(data);
                Vec::new()
            }
            "session.tool.called" => self.tool_called(data, at).into_iter().collect(),
            "session.tool.success" | "session.tool.failed" => self.tool_ended(kind, data, at),
            _ => {
                self.report(kind, "unmapped OpenCode event type");
                Vec::new()
            }
        }
    }

    fn session_created(&mut self, data: &Value, envelope_dir: Option<&str>) {
        let Some(sid) = data["sessionID"].as_str() else {
            return;
        };
        let parent = data["parentID"].as_str().map(str::to_owned);
        let root = parent.as_ref().map_or_else(
            || sid.to_owned(),
            |parent| {
                self.sessions
                    .get(parent)
                    .map_or_else(|| parent.clone(), |s| s.root.clone())
            },
        );
        let dir = data["location"]["directory"].as_str().or(envelope_dir);

        self.sessions.insert(
            sid.to_owned(),
            Session {
                dir: dir.map(PathBuf::from),
                root,
                parent,
            },
        );
    }

    fn session_moved(&mut self, data: &Value) {
        let Some(sid) = data["sessionID"].as_str() else {
            return;
        };
        let dir = data["location"]["directory"].as_str().map(PathBuf::from);

        self.sessions
            .entry(sid.to_owned())
            .or_insert_with(|| own_root(sid, None))
            .dir = dir;
    }

    fn input_started(&mut self, data: &Value) {
        let (Some(id), Some(session), Some(tool)) = (
            data["id"].as_str(),
            data["sessionID"].as_str(),
            data["name"].as_str(),
        ) else {
            return;
        };
        if !KNOWN_TOOLS.contains(&tool) {
            self.report(tool, "unknown OpenCode tool");
        }

        self.calls.insert(
            id.to_owned(),
            Call {
                session: session.to_owned(),
                tool: tool.to_owned(),
                input: Value::Null,
            },
        );
    }

    fn tool_called(&mut self, data: &Value, at: u64) -> Option<Activity> {
        let id = data["id"].as_str()?;
        let call = self.calls.get_mut(id)?;
        call.input = data["input"].clone();

        let call = &self.calls[id];
        let session = self.sessions.get(&call.session)?;
        let dir = session.dir.as_deref()?;
        let ended = Ended {
            id,
            call,
            session,
            dir,
            at,
        };

        Some(ended.activity(Phase::Started, input_paths(call, dir)))
    }

    fn tool_ended(&mut self, kind: &str, data: &Value, at: u64) -> Vec<Activity> {
        let Some(id) = data["id"].as_str() else {
            return Vec::new();
        };
        let Some(call) = self.calls.remove(id) else {
            return Vec::new();
        };
        let Some(session) = self.sessions.get(&call.session) else {
            return Vec::new();
        };
        let Some(dir) = session.dir.as_deref() else {
            return Vec::new();
        };
        let ended = Ended {
            id,
            call: &call,
            session,
            dir,
            at,
        };

        if kind == "session.tool.failed" {
            return vec![ended.failed(&data["error"])];
        }
        if call.tool == "patch"
            && let Some(files) = data["metadata"]["files"].as_array()
            && !files.is_empty()
        {
            return patch_writes(&ended, files);
        }
        let paths = found_paths(&call.tool, data).unwrap_or_else(|| input_paths(&call, dir));

        vec![ended.activity(Phase::Succeeded, paths)]
    }

    fn report(&mut self, name: &str, message: &'static str) {
        if self.reported.insert(name.to_owned()) {
            tracing::info!(name, message);
        }
    }
}

impl Ended<'_> {
    fn activity(&self, phase: Phase, paths: Vec<PathBuf>) -> Activity {
        let command = (self.call.tool == "shell")
            .then(|| self.call.input["command"].as_str())
            .flatten();

        Activity {
            agent: Agent::Opencode,
            session_id: self.call.session.clone(),
            root_session_id: self.session.root.clone(),
            parent_session_id: self.session.parent.clone(),
            agent_id: None,
            agent_type: None,
            call_id: self.id.to_owned(),
            tool: self.call.tool.clone(),
            kind: kind(&self.call.tool, &self.call.input),
            write_kind: None,
            git_action: None,
            paths,
            location: self.dir.to_path_buf(),
            commands: command.map(str::to_owned).into_iter().collect(),
            phase,
            reason: None,
            error: None,
            truncated: None,
            at: self.at,
        }
    }

    fn failed(&self, error: &Value) -> Activity {
        let message = error["message"].as_str().map(str::to_owned);
        let mut activity = self.activity(Phase::Failed, input_paths(self.call, self.dir));

        if error["type"] == "permission.rejected" {
            activity.phase = Phase::Denied;
            activity.reason = message;
        } else {
            activity.error = message;
        }

        activity
    }
}

fn own_root(sid: &str, dir: Option<PathBuf>) -> Session {
    Session {
        dir,
        root: sid.to_owned(),
        parent: None,
    }
}

fn kind(tool: &str, input: &Value) -> Kind {
    match tool {
        "read" => Kind::Read,
        "write" | "edit" | "patch" => Kind::Write,
        "grep" | "glob" => Kind::Search,
        "shell" => {
            let first = input["command"]
                .as_str()
                .and_then(|command| command.split_whitespace().next());
            if first == Some("git") {
                Kind::Git
            } else {
                Kind::Shell
            }
        }
        _ => Kind::Other,
    }
}

fn input_paths(call: &Call, dir: &Path) -> Vec<PathBuf> {
    match call.tool.as_str() {
        "read" | "write" | "edit" => call.input["path"]
            .as_str()
            .map(|path| dir.join(path))
            .into_iter()
            .collect(),
        "patch" => patch_text(&call.input)
            .lines()
            .filter_map(|line| {
                let line = line.strip_prefix(' ').unwrap_or(line);
                let line = line.strip_suffix(' ').unwrap_or(line);
                patch_header(line)
            })
            .map(|path| dir.join(path))
            .collect(),
        _ => Vec::new(),
    }
}

fn patch_text(input: &Value) -> &str {
    input["patchText"].as_str().unwrap_or_default()
}

/// The path a patch's file header names: `*** Add File:`, `Delete File:`, `Update File:` or
/// `Move to:`.
fn patch_header(line: &str) -> Option<&str> {
    ["Add File: ", "Delete File: ", "Update File: ", "Move to: "]
        .iter()
        .find_map(|header| line.strip_prefix("*** ")?.strip_prefix(header))
}

/// One succeeded write per file `OpenCode` reports. A move is reported once, at its destination,
/// as `modified`, so the patch text's `Update File:` / `Move to:` pair recovers its source.
fn patch_writes(ended: &Ended, files: &[Value]) -> Vec<Activity> {
    let lines: Vec<&str> = patch_text(&ended.call.input).lines().collect();
    let moves: Vec<(PathBuf, PathBuf)> = lines
        .windows(2)
        .filter_map(|pair| {
            let from = pair[0].strip_prefix("*** Update File: ")?;
            let to = pair[1].strip_prefix("*** Move to: ")?;
            Some((ended.dir.join(from), ended.dir.join(to)))
        })
        .collect();

    files
        .iter()
        .filter_map(|entry| {
            let file = ended.dir.join(entry["file"].as_str()?);
            let (paths, write_kind) = match moves.iter().find(|(_, to)| *to == file) {
                Some((from, to)) => (vec![from.clone(), to.clone()], Some(WriteKind::Moved)),
                None => (vec![file], write_kind(&entry["status"])),
            };
            let mut activity = ended.activity(Phase::Succeeded, paths);
            activity.write_kind = write_kind;
            Some(activity)
        })
        .collect()
}

fn write_kind(status: &Value) -> Option<WriteKind> {
    match status.as_str()? {
        "added" => Some(WriteKind::Created),
        "deleted" => Some(WriteKind::Deleted),
        "modified" => Some(WriteKind::Modified),
        _ => None,
    }
}

/// The files a `grep` or `glob` success lists; `None` for every other tool.
fn found_paths(tool: &str, data: &Value) -> Option<Vec<PathBuf>> {
    let text: Vec<&str> = data["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|part| part["text"].as_str())
        .collect();
    let text = text.join("\n");
    let lines = text.split('\n');

    let paths = match tool {
        "grep" => lines
            .filter(|line| line.starts_with(|c: char| !c.is_whitespace()))
            .filter_map(|line| line.strip_suffix(':'))
            .filter(|path| path.starts_with('/'))
            .map(PathBuf::from)
            .collect(),
        "glob" => lines
            .filter(|line| line.starts_with('/'))
            .map(PathBuf::from)
            .collect(),
        _ => return None,
    };

    Some(paths)
}
