//! What the agent's pane says it is doing, read from `program_status`, which programs report
//! with OSC 7501.

use anyhow::Context;
use serde::Deserialize;

/// The agent's latest report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentStatus {
    pub state: ReportedState,
    /// The program's name as it reported it, such as `claude-code`.
    pub app: Option<String>,
    /// One line on what it is doing or asking, never blank.
    pub message: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportedState {
    Working,
    /// Waiting for the user's permission.
    NeedsPermission,
    /// Waiting for the user for another reason, such as a question.
    NeedsUser,
    Failed,
    Done,
    Idle,
}

impl ReportedState {
    /// Whether a dialog or a question of the agent's waits for the user.
    #[must_use]
    pub fn waits_for_user(self) -> bool {
        matches!(self, Self::NeedsPermission | Self::NeedsUser)
    }

    /// Whether the agent goes on only once the user answers it.
    #[must_use]
    pub fn needs_answer(self) -> bool {
        self.waits_for_user() || self == Self::Failed
    }
}

/// The status to show from `records`, the JSON `program_status` answers with: the first record
/// that waits for the user, whichever subagent it is, or else the program's own; `None` when
/// nothing has reported.
///
/// # Errors
///
/// When `records` is not that JSON.
pub(super) fn parse(records: &[u8]) -> anyhow::Result<Option<AgentStatus>> {
    let Records { records } = serde_json::from_slice(records).context("reading program_status")?;
    let statuses: Vec<AgentStatus> = records.into_iter().map(AgentStatus::from).collect();
    let waiting = statuses
        .iter()
        .position(|status| status.state.waits_for_user());

    Ok(statuses.into_iter().nth(waiting.unwrap_or(0)))
}

#[derive(Debug, Deserialize)]
struct Records {
    records: Vec<Record>,
}

#[derive(Debug, Deserialize)]
struct Record {
    state: String,
    kind: Option<String>,
    effective_app: Option<String>,
    msg: Option<String>,
}

impl From<Record> for AgentStatus {
    fn from(record: Record) -> Self {
        let state = match (record.state.as_str(), record.kind.as_deref()) {
            ("working", _) => ReportedState::Working,
            ("blocked", Some("permission")) => ReportedState::NeedsPermission,
            ("blocked", _) => ReportedState::NeedsUser,
            ("error", _) => ReportedState::Failed,
            ("done", _) => ReportedState::Done,
            _ => ReportedState::Idle,
        };

        Self {
            state,
            app: record.effective_app,
            message: record.msg.filter(|message| !message.trim().is_empty()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::assert_matches;

    use super::*;

    fn state(record: &str) -> ReportedState {
        let records = format!(r#"{{"records":[{{{record},"updated_at":"now"}}]}}"#);
        parse(records.as_bytes()).unwrap().unwrap().state
    }

    #[test]
    fn reads_the_state_the_program_and_its_message() {
        let records = br#"{"records":[{"state":"working","app":"claude-code",
            "effective_app":"claude-code","msg":"Running the tests","updated_at":"now",
            "owner":{"pid":1,"name":"claude"}}]}"#;

        assert_eq!(
            parse(records).unwrap(),
            Some(AgentStatus {
                state: ReportedState::Working,
                app: Some("claude-code".into()),
                message: Some("Running the tests".into()),
            })
        );
    }

    #[test]
    fn every_state_reads_and_an_unknown_one_is_idle() {
        let cases = [
            (r#""state":"working""#, ReportedState::Working),
            (r#""state":"done""#, ReportedState::Done),
            (r#""state":"error""#, ReportedState::Failed),
            (r#""state":"idle""#, ReportedState::Idle),
            (r#""state":"dreaming""#, ReportedState::Idle),
            (r#""state":"blocked""#, ReportedState::NeedsUser),
            (
                r#""state":"blocked","kind":"question""#,
                ReportedState::NeedsUser,
            ),
            (
                r#""state":"blocked","kind":"permission""#,
                ReportedState::NeedsPermission,
            ),
        ];
        for (record, expected) in cases {
            assert_eq!(state(record), expected, "{record}");
        }
    }

    #[test]
    fn a_waiting_subagent_comes_before_the_program_itself() {
        let records = br#"{"records":[
            {"state":"working","msg":"Reading","updated_at":"now"},
            {"id":"a","state":"error","msg":"Broke","updated_at":"now"},
            {"id":"b","state":"blocked","kind":"permission","msg":"Edit it?","updated_at":"now"}
        ]}"#;

        let status = parse(records).unwrap().unwrap();

        assert_eq!(status.state, ReportedState::NeedsPermission);
        assert_eq!(status.message.as_deref(), Some("Edit it?"));
    }

    #[test]
    fn a_blank_message_is_none() {
        let records = br#"{"records":[{"state":"done","msg":" ","updated_at":"now"}]}"#;

        assert_eq!(parse(records).unwrap().unwrap().message, None);
    }

    #[test]
    fn no_report_is_none_and_other_text_an_error() {
        assert_matches!(parse(br#"{"records":[]}"#), Ok(None));
        assert_matches!(parse(b"rex: no such block"), Err(_));
    }
}
