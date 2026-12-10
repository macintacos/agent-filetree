//! Maps `PreToolUse` to started, `PostToolUse` to succeeded and `PostToolUseFailure` to failed,
//! each carrying `tool_use_id` as its call id.

use std::path::PathBuf;

use agent_filetree_core::{Activity, Agent, Kind, Phase};

use super::{Handler, Payload};
use crate::shell::{self, Finish, SubCommand};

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
pub(super) enum Tool {
    Read,
    Edit,
    Write,
    NotebookEdit,
    Glob,
    Grep,
    Bash,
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
            _ => Self::Other,
        }
    }
}

/// One tool call as a payload describes it.
#[derive(Debug)]
pub(super) struct Call<'a> {
    payload: &'a Payload,
    id: &'a str,
    tool_name: &'a str,
    pub(super) tool: Tool,
    subs: Vec<SubCommand>,
}

impl<'a> Call<'a> {
    /// `None` without a tool name, a tool-use id, or an absolute `cwd`.
    pub(super) fn new(payload: &'a Payload) -> Option<Self> {
        let id = payload.tool_use_id.as_deref()?;
        let tool_name = payload.tool_name.as_deref()?;
        if !payload.cwd.is_absolute() {
            return None;
        }
        let tool = Tool::parse(tool_name);

        let subs = payload.tool_input["command"]
            .as_str()
            .filter(|_| tool == Tool::Bash)
            .map_or_default(|command| shell::parse(command, &payload.cwd));

        Some(Self {
            payload,
            id,
            tool_name,
            tool,
            subs,
        })
    }

    pub(super) fn activity(&self, phase: Phase, paths: Vec<PathBuf>, at: u64) -> Activity {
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
            Tool::Other => Kind::Other,
        }
    }

    pub(super) fn input_paths(&self) -> Vec<PathBuf> {
        let input = &self.payload.tool_input;
        match self.tool {
            Tool::Read | Tool::Edit | Tool::Write | Tool::NotebookEdit => input["file_path"]
                .as_str()
                .or_else(|| input["notebook_path"].as_str())
                .map(|path| self.payload.cwd.join(path))
                .into_iter()
                .collect(),
            Tool::Glob | Tool::Grep => vec![self.search_root()],
            Tool::Bash | Tool::Other => Vec::new(),
        }
    }

    /// The folder a Glob or Grep searches: its `path` input against `cwd`, else `cwd`, with `.`
    /// and `..` folded without touching the filesystem.
    fn search_root(&self) -> PathBuf {
        let cwd = &self.payload.cwd;
        let root = self.payload.tool_input["path"]
            .as_str()
            .map_or_else(|| cwd.clone(), |path| cwd.join(path));

        shell::normalize(&root)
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
            .map(|file| search_root.join(file))
            .collect()
    }
}

fn started(payload: &Payload, at: u64) -> Vec<Activity> {
    let Some(call) = Call::new(payload) else {
        return Vec::new();
    };

    vec![call.activity(Phase::Started, call.input_paths(), at)]
}

fn succeeded(payload: &Payload, at: u64) -> Vec<Activity> {
    let Some(call) = Call::new(payload) else {
        return Vec::new();
    };

    match call.tool {
        Tool::Glob | Tool::Grep => vec![call.activity(Phase::Succeeded, call.found_paths(), at)],
        Tool::Bash => {
            let response = &payload.tool_response;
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
            let base = call.activity(Phase::Succeeded, Vec::new(), at);
            shell::succeeded_activities(base, call.subs, &finish)
        }
        Tool::Read | Tool::Edit | Tool::Write | Tool::NotebookEdit | Tool::Other => {
            vec![call.activity(Phase::Succeeded, call.input_paths(), at)]
        }
    }
}

fn failed(payload: &Payload, at: u64) -> Vec<Activity> {
    let Some(call) = Call::new(payload) else {
        return Vec::new();
    };

    vec![Activity {
        error: payload.error.clone(),
        ..call.activity(Phase::Failed, call.input_paths(), at)
    }]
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
