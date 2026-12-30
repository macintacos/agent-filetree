//! Where a session's turn ends. Claude Code sends no end record for a call whose permission is
//! refused or that the user interrupts, so a turn's end ends its calls. Claude Code runs its own
//! `Stop` hook on an answer only, and the plugin's mod sends a `Stop` for any other end. The next
//! `UserPromptSubmit` marks the end too, for a turn that ended where the mod didn't run.

use agent_filetree_core::{SessionLine, TurnEnded};

use super::Payload;

const EVENTS: &[&str] = &["Stop", "UserPromptSubmit"];

/// The turn-end line `payload` maps to, stamped `at`: one for a turn event, none otherwise.
pub(super) fn line(payload: &Payload, at: u64) -> Option<SessionLine> {
    EVENTS
        .contains(&payload.hook_event_name.as_str())
        .then_some(SessionLine::TurnEnded(TurnEnded { at }))
}
