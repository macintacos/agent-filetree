//! Maps `PreToolUse` to started, `PostToolUse` to succeeded and `PostToolUseFailure` to failed,
//! each carrying `tool_use_id` as its call id.

use std::path::PathBuf;

use agent_filetree_core::{Activity, Agent, Kind, Phase, WriteKind};

use super::{Handler, Payload, Place};
use crate::shell::{self, Finish, SubCommand};
use crate::tool_paths::{Unresolved, capped, shell_call, shell_success, unknown_tool};

pub(super) const HANDLERS: &[Handler] = &[
    Handler {
        event: "PreToolUse",
        map: started,
    },
    Handler {
        event: "PostToolUse",
        map: succeeded,
    },
    Handler {
        event: "PostToolUseFailure",
        map: failed,
    },
];

/// A Claude Code tool the hook maps; any other name is `Other` and becomes an `other` Activity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tool {
    Read,
    Edit,
    Write,
    NotebookEdit,
    Glob,
    Grep,
    Bash,
    /// Its text names files the agent isn't touching, so it lights none.
    Quiet,
    Other,
}

impl Tool {
    fn parse(name: &str) -> Self {
        match name {
            "Read" => Self::Read,
            "Edit" => Self::Edit,
            "Write" => Self::Write,
            "NotebookEdit" => Self::NotebookEdit,
            "Glob" => Self::Glob,
            "Grep" => Self::Grep,
            "Bash" => Self::Bash,
            "Agent" | "Task" | "SubagentHandback" | "SendMessage" | "TodoWrite" | "TaskCreate"
            | "TaskUpdate" | "TaskGet" | "TaskList" | "TaskOutput" | "BashOutput"
            | "AskUserQuestion" | "ExitPlanMode" => Self::Quiet,
            _ => Self::Other,
        }
    }
}

/// One tool call as a payload describes it.
#[derive(Debug)]
struct Call<'a> {
    payload: &'a Payload,
    place: &'a Place<'a>,
    id: &'a str,
    tool_name: &'a str,
    tool: Tool,
    subs: Vec<SubCommand>,
}

impl<'a> Call<'a> {
    /// `None` without a tool name, a tool-use id, or an absolute `cwd`.
    fn new(payload: &'a Payload, place: &'a Place) -> Option<Self> {
        let id = payload.tool_use_id.as_deref()?;
        let tool_name = payload.tool_name.as_deref()?;
        if !payload.cwd.is_absolute() {
            return None;
        }
        let tool = Tool::parse(tool_name);

        let subs = payload.tool_input["command"]
            .as_str()
            .filter(|_| tool == Tool::Bash)
            .map_or_default(|command| shell::parse(command, place.started_in));

        Some(Self {
            payload,
            place,
            id,
            tool_name,
            tool,
            subs,
        })
    }

    fn activity(&self, phase: Phase, paths: Vec<PathBuf>, at: u64) -> Activity {
        let payload = self.payload;
        let root = payload.session_id.as_str();
        let session_id = payload
            .agent_id
            .as_ref()
            .map_or_else(|| root.to_owned(), |agent| format!("{root}/{agent}"));

        Activity {
            agent: Agent::ClaudeCode,
            session_id,
            root_session_id: root.to_owned(),
            parent_session_id: None,
            agent_id: payload.agent_id.clone(),
            agent_type: payload.agent_type.clone(),
            call_id: self.id.to_owned(),
            tool: self.tool_name.to_owned(),
            kind: self.kind(),
            write_kind: None,
            git_action: None,
            commit: None,
            paths,
            location: payload.cwd.clone(),
            commands: self.subs.iter().map(|sub| sub.text.clone()).collect(),
            phase,
            reason: None,
            error: None,
            truncated: None,
            at,
        }
    }

    fn kind(&self) -> Kind {
        match self.tool {
            Tool::Read => Kind::Read,
            Tool::Edit | Tool::Write | Tool::NotebookEdit => Kind::Write,
            Tool::Glob | Tool::Grep => Kind::Search,
            Tool::Bash if self.subs.iter().any(|sub| sub.runs_git) => Kind::Git,
            Tool::Bash => Kind::Shell,
            Tool::Quiet | Tool::Other => Kind::Other,
        }
    }

    fn input_paths(&self) -> Vec<PathBuf> {
        let input = &self.payload.tool_input;
        match self.tool {
            Tool::Read | Tool::Edit | Tool::Write | Tool::NotebookEdit => input["file_path"]
                .as_str()
                .or_else(|| input["notebook_path"].as_str())
                .map(|path| shell::join_normalized(&self.payload.cwd, path))
                .into_iter()
                .collect(),
            Tool::Glob | Tool::Grep => vec![self.search_root()],
            Tool::Bash | Tool::Quiet | Tool::Other => Vec::new(),
        }
    }

    /// The folder a Glob or Grep searches: its `path` input against `cwd`, else `cwd`, with `.`
    /// and `..` folded without touching the filesystem.
    fn search_root(&self) -> PathBuf {
        let path = self.payload.tool_input["path"].as_str();
        shell::join_normalized(&self.payload.cwd, path.unwrap_or_default())
    }

    fn found_paths(&self) -> Vec<PathBuf> {
        let response = &self.payload.tool_response;
        let search_root = self.search_root();

        let filenames: Vec<&str> = response["filenames"]
            .as_array()
            .map_or_default(|names| names.iter().filter_map(|name| name.as_str()).collect());
        let found = if filenames.is_empty() && self.tool == Tool::Grep {
            content_files(response["content"].as_str().unwrap_or_default())
        } else {
            filenames
        };

        found
            .into_iter()
            .map(|file| shell::join_normalized(&search_root, file))
            .collect()
    }

    /// The failure as recorded: only its first line for a tool whose error can hold output.
    fn error(&self) -> Option<String> {
        let error = self.payload.error.as_deref()?;
        let recorded = match self.tool {
            Tool::Bash | Tool::Quiet | Tool::Other => error.lines().next().unwrap_or_default(),
            Tool::Read
            | Tool::Edit
            | Tool::Write
            | Tool::NotebookEdit
            | Tool::Glob
            | Tool::Grep => error,
        };

        Some(recorded.to_owned())
    }

    fn settled(&self, activity: Activity) -> Unresolved {
        Unresolved::settled(activity, self.place.home.to_path_buf())
    }

    /// `activity` with what the call's input names, for a phase that has no output.
    fn without_output(&self, activity: Activity) -> Vec<Unresolved> {
        let plain = self.settled(activity);
        if self.tool == Tool::Other {
            return vec![unknown_tool(plain, &[&self.payload.tool_input])];
        }

        shell_call(plain, &self.subs)
    }
}

fn started(payload: &Payload, place: &Place, at: u64) -> Vec<Unresolved> {
    let Some(call) = Call::new(payload, place) else {
        return Vec::new();
    };

    call.without_output(call.activity(Phase::Started, call.input_paths(), at))
}

fn succeeded(payload: &Payload, place: &Place, at: u64) -> Vec<Unresolved> {
    let Some(call) = Call::new(payload, place) else {
        return Vec::new();
    };
    let response = &payload.tool_response;

    match call.tool {
        Tool::Glob | Tool::Grep => {
            let paths = capped(call.found_paths(), call.search_root());
            vec![call.settled(call.activity(Phase::Succeeded, paths, at))]
        }
        Tool::Bash => {
            let finish = Finish {
                // Claude Code reports a non-zero exit as PostToolUseFailure, but a backgrounded
                // call or a non-zero exit it calls success also arrives here.
                exited_cleanly: response["interrupted"] != true
                    && payload.tool_input["run_in_background"] != true
                    && response["returnCodeInterpretation"].is_null(),
                output: response["stdout"]
                    .as_str()
                    .unwrap_or_default()
                    .split('\n')
                    .collect(),
            };
            let plain = call.settled(call.activity(Phase::Succeeded, Vec::new(), at));

            shell_success(plain, &call.subs, &finish)
        }
        Tool::Other => {
            let plain = call.settled(call.activity(Phase::Succeeded, Vec::new(), at));
            vec![unknown_tool(plain, &[&payload.tool_input, response])]
        }
        Tool::Write => {
            let has_created = response["type"] == "create";
            vec![call.settled(Activity {
                write_kind: has_created.then_some(WriteKind::Created),
                ..call.activity(Phase::Succeeded, call.input_paths(), at)
            })]
        }
        Tool::Read | Tool::Edit | Tool::NotebookEdit | Tool::Quiet => {
            vec![call.settled(call.activity(Phase::Succeeded, call.input_paths(), at))]
        }
    }
}

fn failed(payload: &Payload, place: &Place, at: u64) -> Vec<Unresolved> {
    let Some(call) = Call::new(payload, place) else {
        return Vec::new();
    };

    call.without_output(Activity {
        error: call.error(),
        ..call.activity(Phase::Failed, call.input_paths(), at)
    })
}

/// The files Grep's `content` output names, before each line's first `:<line>:`, deduplicated
/// in first-seen order.
fn content_files(content: &str) -> Vec<&str> {
    let mut files: Vec<&str> = Vec::new();
    for file in content.lines().filter_map(match_file) {
        if !files.contains(&file) {
            files.push(file);
        }
    }

    files
}

fn match_file(line: &str) -> Option<&str> {
    line.match_indices(':').find_map(|(colon, _)| {
        let rest = &line[colon + 1..];
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        (digits > 0 && rest[digits..].starts_with(':')).then(|| &line[..colon])
    })
}
