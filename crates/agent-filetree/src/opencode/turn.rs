//! Where a session's turns end.

use serde_json::Value;

/// The end of one turn of a session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnEnd {
    pub session: String,
    /// In epoch milliseconds.
    pub at: u64,
}

impl TurnEnd {
    /// The end `event` reports, however the turn went; `None` for any other event. A service
    /// shutting down interrupts a turn without ending it: `OpenCode` keeps no `idle` message then.
    #[must_use]
    pub fn from_event(event: &Value) -> Option<Self> {
        let data = &event["data"];
        let is_end = match event["type"].as_str()? {
            "session.execution.succeeded" | "session.execution.failed" => true,
            "session.execution.interrupted" => data["reason"] != "shutdown",
            _ => false,
        };

        is_end.then_some(Self {
            session: data["sessionID"].as_str()?.to_owned(),
            at: event["created"].as_u64()?,
        })
    }

    /// The end `message`, one of `session`'s, marks; `None` unless it is an `idle` message.
    pub(super) fn from_message(session: &str, message: &Value) -> Option<Self> {
        if message["type"] != "idle" {
            return None;
        }

        Some(Self {
            session: session.to_owned(),
            at: message["time"]["created"].as_u64()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const SUCCEEDED: &str = include_str!("../../../../tests/fixtures/opencode/tool-turn.sse");
    const INTERRUPTED: &str =
        include_str!("../../../../tests/fixtures/opencode/control/s5-write-shell.jsonl");

    /// Each turn end in a recording.
    fn ends(recording: &str) -> Vec<TurnEnd> {
        recording
            .lines()
            .map(|line| line.strip_prefix("data: ").unwrap_or(line))
            .filter_map(|event| serde_json::from_str(event).ok())
            .filter_map(|event| TurnEnd::from_event(&event))
            .collect()
    }

    #[test]
    fn a_recorded_turn_ends_once() {
        for (recording, session, at) in [
            (
                SUCCEEDED,
                "ses_db225e4beffevm305I0GqXDDD4",
                1_796_602_472_038,
            ),
            (
                INTERRUPTED,
                "ses_db328cbb8ffe3kPUAr32xnJO0p",
                1_796_585_522_828,
            ),
        ] {
            let end = TurnEnd {
                session: session.to_owned(),
                at,
            };

            assert_eq!(ends(recording), [end]);
        }
    }

    #[test]
    fn a_failed_turn_ends_and_a_service_shutting_down_ends_none() {
        let end = |kind: &str, detail: Value| {
            let mut event = json!({ "created": 7, "type": kind, "data": detail });
            event["data"]["sessionID"] = json!("ses_a");
            TurnEnd::from_event(&event).map(|end| (end.session, end.at))
        };
        let error = json!({ "error": { "type": "unknown", "message": "no" } });

        assert_eq!(
            end("session.execution.failed", error),
            Some(("ses_a".to_owned(), 7))
        );
        assert_eq!(
            end(
                "session.execution.interrupted",
                json!({ "reason": "shutdown" })
            ),
            None
        );
    }
}
