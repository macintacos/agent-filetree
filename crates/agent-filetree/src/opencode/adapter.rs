//! Maps `OpenCode`'s event stream to [`Activity`].
//!
//! A call joins its events on `data.id` and starts at `session.tool.called`, once its input is
//! known. A session first seen mid-stream is its own root until a [`Backfill`](super::Backfill)
//! seeds its `session.created`. Unknown tool ids map to `other` and unmapped event types to
//! nothing, each logged once. A `patch` success gives one write per file, with moves read from
//! the patch text. A `shell` success gives one per write or git action it can determine.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use agent_filetree_core::{Activity, Agent, Gap, GitAction, Kind, Phase, WriteKind};
use serde_json::Value;

use crate::shell::{self, Effect, SubCommand};

/// Joins `OpenCode`'s tool events into [`Activity`] and ties each session to its root.
///
/// Feed it every [`Update::Event`](super::Update::Event) in order, and call
/// [`Adapter::connected`] on each [`ConnectionState::Connected`](crate::follow::ConnectionState::Connected).
/// It does no I/O.
#[derive(Debug, Default)]
pub struct Adapter {
    /// Every session seen, keyed by session id.
    sessions: HashMap<String, Session>,
    /// Calls between `session.tool.input.started` and their end, keyed by `data.id`.
    calls: HashMap<String, Call>,
    /// Event types and tool ids already logged as unmapped.
    logged_unmapped: HashSet<String>,
    /// When the last event was created or the stream last connected, whichever came last
    /// (epoch ms); `None` until the stream first connects.
    last_seen: Option<u64>,
}

#[derive(Debug, Clone)]
struct Session {
    /// `None` until an event names the directory; the session's calls map to nothing until then.
    dir: Option<PathBuf>,
    /// The id of the session at the top of this one's subagent tree.
    root: String,
    /// The id of the session that spawned this one.
    parent: Option<String>,
}

/// A tool id the adapter maps; any other id is `Other` and becomes an `other` activity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tool {
    Read,
    Write,
    Edit,
    Patch,
    Shell,
    Grep,
    Glob,
    Subagent,
    Todowrite,
    Other,
}

impl Tool {
    fn parse(name: &str) -> Self {
        match name {
            "read" => Self::Read,
            "write" => Self::Write,
            "edit" => Self::Edit,
            "patch" => Self::Patch,
            "shell" => Self::Shell,
            "grep" => Self::Grep,
            "glob" => Self::Glob,
            "subagent" => Self::Subagent,
            "todowrite" => Self::Todowrite,
            _ => Self::Other,
        }
    }
}

#[derive(Debug)]
struct Call {
    session: String,
    /// The tool id as sent, for [`Activity::tool`].
    name: String,
    tool: Tool,
    input: Value,
}

/// One tool event, with the call and session it belongs to.
#[derive(Debug)]
struct CallEvent<'a> {
    id: &'a str,
    call: &'a Call,
    session: &'a Session,
    dir: &'a Path,
    at: u64,
}

impl Adapter {
    /// Notes that the stream connected at `now` (epoch ms). The first connection gives `None`;
    /// each later one follows an outage and gives the [`Gap`] since the last event seen.
    pub fn connected(&mut self, now: u64) -> Option<Gap> {
        let gap = self.last_seen.map(|from| Gap {
            agent: Agent::Opencode,
            from,
            to: now,
        });
        self.last_seen = Some(now);

        gap
    }

    /// The [`Activity`] `event` starts or ends; most events map to none. Also tracks each
    /// session's directory and root, and the time the next [`Gap`] starts from.
    pub fn event(&mut self, event: &Value) -> Vec<Activity> {
        let created = event["created"].as_u64();
        // An event without `created` must leave `last_seen` alone: Backfill seeds rely on it.
        if let Some(last_seen) = self.last_seen.as_mut()
            && let Some(created) = created
        {
            *last_seen = created;
        }
        let at = created.unwrap_or(0);

        let Some(data) = event.get("data").filter(|data| data.is_object()) else {
            return Vec::new();
        };
        let event_type = event["type"].as_str().unwrap_or_default();
        let envelope_dir = event["location"]["directory"].as_str();

        // A session first seen mid-stream, its session.created missed, is its own root until a
        // Backfill seeds its session.created.
        if let Some(session_id) = data["sessionID"].as_str()
            && let Some(dir) = envelope_dir
        {
            self.sessions
                .entry(session_id.to_owned())
                .or_insert_with(|| own_root(session_id, Some(dir.into())));
        }

        match event_type {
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
            "session.tool.success" => self.tool_ended(data, at, succeeded),
            "session.tool.failed" => self.tool_ended(data, at, failed),
            _ => {
                if self.first_report(event_type) {
                    tracing::info!(event_type, "unmapped OpenCode event type");
                }
                Vec::new()
            }
        }
    }

    fn session_created(&mut self, data: &Value, envelope_dir: Option<&str>) {
        let Some(session_id) = data["sessionID"].as_str() else {
            return;
        };
        let parent = data["parentID"].as_str().map(str::to_owned);
        let root = parent.as_ref().map_or_else(
            || session_id.to_owned(),
            |parent| {
                self.sessions
                    .get(parent)
                    .map_or_else(|| parent.clone(), |s| s.root.clone())
            },
        );
        let dir = data["location"]["directory"].as_str().or(envelope_dir);

        self.sessions.insert(
            session_id.to_owned(),
            Session {
                dir: dir.map(PathBuf::from),
                root,
                parent,
            },
        );
    }

    fn session_moved(&mut self, data: &Value) {
        let Some(session_id) = data["sessionID"].as_str() else {
            return;
        };
        let dir = data["location"]["directory"].as_str().map(PathBuf::from);

        self.sessions
            .entry(session_id.to_owned())
            .or_insert_with(|| own_root(session_id, None))
            .dir = dir;
    }

    fn input_started(&mut self, data: &Value) {
        let (Some(id), Some(session), Some(name)) = (
            data["id"].as_str(),
            data["sessionID"].as_str(),
            data["name"].as_str(),
        ) else {
            return;
        };
        let tool = Tool::parse(name);
        if tool == Tool::Other && self.first_report(name) {
            tracing::info!(tool = name, "unmapped OpenCode tool");
        }

        self.calls.insert(
            id.to_owned(),
            Call {
                session: session.to_owned(),
                name: name.to_owned(),
                tool,
                input: Value::Null,
            },
        );
    }

    fn tool_called(&mut self, data: &Value, at: u64) -> Option<Activity> {
        let id = data["id"].as_str()?;
        let call = self.calls.get_mut(id)?;
        call.input = data["input"].clone();
        let call = &*call;

        let event = CallEvent::new(id, call, &self.sessions, at)?;
        Some(event.activity(Phase::Started, input_paths(call, event.dir)))
    }

    /// Forgets the call `data` ends and maps the end with `map_end`.
    fn tool_ended(
        &mut self,
        data: &Value,
        at: u64,
        map_end: fn(&CallEvent, &Value) -> Vec<Activity>,
    ) -> Vec<Activity> {
        let Some(id) = data["id"].as_str() else {
            return Vec::new();
        };
        let Some(call) = self.calls.remove(id) else {
            return Vec::new();
        };

        CallEvent::new(id, &call, &self.sessions, at)
            .map_or_else(Vec::new, |event| map_end(&event, data))
    }

    /// The session's directory as the adapter last saw it.
    #[must_use]
    pub fn directory(&self, session_id: &str) -> Option<&Path> {
        self.sessions.get(session_id)?.dir.as_deref()
    }

    /// Whether `name` is reported for the first time.
    fn first_report(&mut self, name: &str) -> bool {
        self.logged_unmapped.insert(name.to_owned())
    }
}

impl<'a> CallEvent<'a> {
    fn new(
        id: &'a str,
        call: &'a Call,
        sessions: &'a HashMap<String, Session>,
        at: u64,
    ) -> Option<Self> {
        let session = sessions.get(&call.session)?;
        let dir = session.dir.as_deref()?;

        Some(Self {
            id,
            call,
            session,
            dir,
            at,
        })
    }

    fn activity(&self, phase: Phase, paths: Vec<PathBuf>) -> Activity {
        self.activity_of(phase, paths, &self.sub_commands())
    }

    /// An Activity whose `kind` and `commands` come from the already-parsed `subs`.
    fn activity_of(&self, phase: Phase, paths: Vec<PathBuf>, subs: &[SubCommand]) -> Activity {
        Activity {
            agent: Agent::Opencode,
            session_id: self.call.session.clone(),
            root_session_id: self.session.root.clone(),
            parent_session_id: self.session.parent.clone(),
            agent_id: None,
            agent_type: None,
            call_id: self.id.to_owned(),
            tool: self.call.name.clone(),
            kind: kind(self.call.tool, subs),
            write_kind: None,
            git_action: None,
            commit: None,
            paths,
            location: self.workdir().to_path_buf(),
            commands: subs.iter().map(|sub| sub.text.clone()).collect(),
            phase,
            reason: None,
            error: None,
            truncated: None,
            at: self.at,
        }
    }

    /// Where the call ran: a `shell` call's absolute `workdir`, else the session directory.
    fn workdir(&self) -> &Path {
        self.call.input["workdir"]
            .as_str()
            .map(Path::new)
            .filter(|dir| self.call.tool == Tool::Shell && dir.is_absolute())
            .unwrap_or(self.dir)
    }

    /// A `shell` call's sub-commands; empty for every other tool.
    fn sub_commands(&self) -> Vec<SubCommand> {
        self.call.input["command"]
            .as_str()
            .filter(|_| self.call.tool == Tool::Shell)
            .map_or_default(|command| shell::parse(command, self.workdir()))
    }
}

// Free functions rather than methods, so each coerces to `tool_ended`'s higher-ranked fn pointer.
fn succeeded(event: &CallEvent, data: &Value) -> Vec<Activity> {
    match event.call.tool {
        Tool::Shell => return shell_effects(event, data),
        Tool::Patch => {
            let files = data["metadata"]["files"]
                .as_array()
                .map_or(&[][..], Vec::as_slice);
            let writes = patch_writes(event, files);
            if !writes.is_empty() {
                return writes;
            }
        }
        _ => {}
    }
    let paths =
        found_paths(event.call.tool, data).unwrap_or_else(|| input_paths(event.call, event.dir));

    vec![event.activity(Phase::Succeeded, paths)]
}

fn failed(event: &CallEvent, data: &Value) -> Vec<Activity> {
    let error = &data["error"];
    let message = error["message"].as_str().map(str::to_owned);
    let paths = input_paths(event.call, event.dir);

    let activity = if error["type"] == "permission.rejected" {
        Activity {
            reason: message,
            ..event.activity(Phase::Denied, paths)
        }
    } else {
        Activity {
            error: message,
            ..event.activity(Phase::Failed, paths)
        }
    };

    vec![activity]
}

fn own_root(session_id: &str, dir: Option<PathBuf>) -> Session {
    Session {
        dir,
        root: session_id.to_owned(),
        parent: None,
    }
}

fn kind(tool: Tool, subs: &[SubCommand]) -> Kind {
    match tool {
        Tool::Read => Kind::Read,
        Tool::Write | Tool::Edit | Tool::Patch => Kind::Write,
        Tool::Grep | Tool::Glob => Kind::Search,
        Tool::Shell if subs.iter().any(|sub| sub.runs_git) => Kind::Git,
        Tool::Shell => Kind::Shell,
        Tool::Subagent | Tool::Todowrite | Tool::Other => Kind::Other,
    }
}

fn input_paths(call: &Call, dir: &Path) -> Vec<PathBuf> {
    match call.tool {
        Tool::Read | Tool::Write | Tool::Edit => call.input["path"]
            .as_str()
            .map(|path| dir.join(path))
            .into_iter()
            .collect(),
        Tool::Patch => patch_text(&call.input)
            .lines()
            .filter_map(patch_header)
            .map(|(_, path)| dir.join(path))
            .collect(),
        Tool::Shell | Tool::Grep | Tool::Glob | Tool::Subagent | Tool::Todowrite | Tool::Other => {
            Vec::new()
        }
    }
}

fn patch_text(input: &Value) -> &str {
    input["patchText"].as_str().unwrap_or_default()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Header {
    Add,
    Delete,
    Update,
    MoveTo,
}

/// A patch line's file header and the path it names, trimmed as `OpenCode` trims them.
fn patch_header(line: &str) -> Option<(Header, &str)> {
    // Only one leading space is stripped: trimming more would match hunk context lines.
    let rest = line
        .strip_prefix(' ')
        .unwrap_or(line)
        .trim_end()
        .strip_prefix("*** ")?;

    [
        ("Add File: ", Header::Add),
        ("Delete File: ", Header::Delete),
        ("Update File: ", Header::Update),
        ("Move to: ", Header::MoveTo),
    ]
    .into_iter()
    .find_map(|(prefix, header)| Some((header, rest.strip_prefix(prefix)?.trim())))
}

/// One succeeded write per file `OpenCode` reports. A move is reported once, at its destination,
/// as `modified`, so the patch text's `Update File:` / `Move to:` pair recovers its source.
fn patch_writes(event: &CallEvent, files: &[Value]) -> Vec<Activity> {
    let headers: Vec<_> = patch_text(&event.call.input)
        .lines()
        .map(patch_header)
        .collect();
    let moves: Vec<(PathBuf, PathBuf)> = headers
        .array_windows()
        .filter_map(|pair| match pair {
            [Some((Header::Update, from)), Some((Header::MoveTo, to))] => {
                Some((event.dir.join(from), event.dir.join(to)))
            }
            _ => None,
        })
        .collect();

    files
        .iter()
        .filter_map(|entry| {
            let file = event.dir.join(entry["file"].as_str()?);
            let (paths, write_kind) = match moves.iter().find(|(_, to)| *to == file) {
                Some((from, to)) => (vec![from.clone(), to.clone()], Some(WriteKind::Moved)),
                None => (vec![file], write_kind(&entry["status"])),
            };

            Some(Activity {
                write_kind,
                ..event.activity(Phase::Succeeded, paths)
            })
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

/// A succeeded `shell` call's Activities: one per write or git action it is known to have done,
/// after the plain Activity at its workdir whenever none of those sits there, so the workdir is
/// always rescanned. A commit counts when it printed its SHA; anything else only when the call
/// exited `0` and that exit proves its sub-command ran.
fn shell_effects(event: &CallEvent, data: &Value) -> Vec<Activity> {
    let exited_cleanly = data["metadata"]["exit"].as_i64() == Some(0);
    let subs = event.sub_commands();
    let base = event.activity_of(Phase::Succeeded, Vec::new(), &subs);
    let effects: Vec<(Effect, bool)> = subs
        .into_iter()
        .flat_map(|sub| {
            let proven = exited_cleanly && sub.proven_by_exit;
            sub.effects.into_iter().map(move |effect| (effect, proven))
        })
        .collect();

    let commit_count = effects
        .iter()
        .filter(|(effect, _)| {
            matches!(
                effect,
                Effect::Git {
                    action: GitAction::Commit,
                    ..
                }
            )
        })
        .count();
    let shas: Vec<&str> = if commit_count == 0 {
        Vec::new()
    } else {
        output_lines(data).filter_map(shell::commit_sha).collect()
    };
    // Pairing in order is only safe when every commit printed exactly one SHA.
    let mut shas = (shas.len() == commit_count).then(|| shas.into_iter());

    let workdir = event.workdir();
    let produced: Vec<Activity> = effects
        .into_iter()
        .filter_map(|(effect, proven)| match effect {
            Effect::Git {
                action: GitAction::Commit,
                dir,
            } => {
                let sha = shas.as_mut().and_then(Iterator::next);
                (sha.is_some() || proven).then(|| Activity {
                    kind: Kind::Git,
                    git_action: Some(GitAction::Commit),
                    commit: sha.filter(|_| dir.is_some()).map(str::to_owned),
                    location: dir.unwrap_or_else(|| workdir.to_path_buf()),
                    ..base.clone()
                })
            }
            Effect::Git { action, dir } => proven.then(|| Activity {
                kind: Kind::Git,
                git_action: Some(action),
                location: dir.unwrap_or_else(|| workdir.to_path_buf()),
                ..base.clone()
            }),
            Effect::Write { paths, kind } => proven.then(|| Activity {
                kind: Kind::Write,
                write_kind: kind,
                paths,
                ..base.clone()
            }),
        })
        .collect();

    if produced.iter().any(|activity| activity.location == workdir) {
        produced
    } else {
        std::iter::once(base).chain(produced).collect()
    }
}

/// A success's output text, line by line.
fn output_lines(data: &Value) -> impl Iterator<Item = &str> {
    data["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|part| part["text"].as_str())
        .flat_map(|text| text.split('\n'))
}

/// The files a `grep` or `glob` success lists; `None` for every other tool.
fn found_paths(tool: Tool, data: &Value) -> Option<Vec<PathBuf>> {
    let lines = output_lines(data);

    let paths = match tool {
        Tool::Grep => lines
            .filter(|line| line.starts_with(|c: char| !c.is_whitespace()))
            .filter_map(|line| line.strip_suffix(':'))
            .filter(|path| path.starts_with('/'))
            .map(PathBuf::from)
            .collect(),
        Tool::Glob => lines
            .filter(|line| line.starts_with('/'))
            .map(PathBuf::from)
            .collect(),
        Tool::Read
        | Tool::Write
        | Tool::Edit
        | Tool::Patch
        | Tool::Shell
        | Tool::Subagent
        | Tool::Todowrite
        | Tool::Other => return None,
    };

    Some(paths)
}
