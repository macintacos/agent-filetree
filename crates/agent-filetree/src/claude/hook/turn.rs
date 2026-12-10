//! Where a session's turn ends. Claude Code sends no end record for a call whose permission is
//! refused or that the user interrupts, and `Stop` does not run after an interrupt, so `Stop`
//! and the next `UserPromptSubmit` both mark the end of the turn before them.

use agent_filetree_core::{SessionLine, TurnEnded};

use super::Payload;

const EVENTS: &[&str] = &["Stop", "UserPromptSubmit"];

/// The turn-end line `payload` maps to, stamped `at`: one for a turn event, none otherwise.
pub(super) fn line(payload: &Payload, at: u64) -> Option<SessionLine> {
    EVENTS
        .contains(&payload.hook_event_name.as_str())
        .then_some(SessionLine::TurnEnded(TurnEnded { at }))
}
