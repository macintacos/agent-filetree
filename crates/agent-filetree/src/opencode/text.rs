//! What the user typed, read from the event stream for the files it names.

use std::path::Path;

use agent_filetree_core::Prompted;
use serde_json::Value;

use crate::mentions::{locate, mentioned, prompt_paths};

/// A prompt the user sent. It has no `Debug`, so its text can't reach a log.
pub(super) struct Prompt {
    pub session: String,
    /// When the user sent it, in epoch milliseconds.
    at: u64,
    text: String,
    /// Each file mention's text less its `@`. `OpenCode`'s own completion leaves a path with
    /// spaces unquoted, so only these show where such a path ends.
    mentions: Vec<String>,
}

impl Prompt {
    /// The prompt `event` carries; `None` for any other event, and for the inbox items the user
    /// didn't type.
    pub fn from_event(event: &Value) -> Option<Self> {
        let item = &event["data"]["item"];
        if event["type"] != "session.inbox.enqueued" || item["type"] != "user" {
            return None;
        }

        let payload = &item["payload"];
        // The rest of a file's entry holds its content, so only the mention is copied.
        let mentions = payload["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|file| file["mention"]["text"].as_str()?.strip_prefix('@'))
            .map(str::to_owned)
            .collect();

        Some(Self {
            session: event["data"]["sessionID"].as_str()?.to_owned(),
            at: event["created"].as_u64()?,
            text: payload["text"].as_str()?.to_owned(),
            mentions,
        })
    }

    /// The files it names, relative ones under `directory`; `None` when `exists` accepts none.
    pub fn prompted(&self, directory: &Path, exists: fn(&Path) -> bool) -> Option<Prompted> {
        let find = |path: &str| locate(path, &[directory], exists);

        let mut paths = Vec::new();
        let mentioned = self
            .mentions
            .iter()
            .filter_map(|mention| mentioned(mention, find));
        for path in mentioned.chain(prompt_paths(&self.text, find)) {
            if !paths.contains(&path) {
                paths.push(path);
            }
        }

        (!paths.is_empty()).then_some(Prompted { at: self.at, paths })
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use serde_json::json;

    use super::*;

    const TOOL_TURN: &str = include_str!("../../../../tests/fixtures/opencode/tool-turn.sse");

    /// The recorded prompt event with `payload` in place of its own.
    fn prompt_event(payload: &Value) -> Value {
        let mut event: Value = TOOL_TURN
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .map(|data| serde_json::from_str(data).unwrap())
            .find(|event: &Value| event["type"] == "session.inbox.enqueued")
            .unwrap();
        event["data"]["item"]["payload"] = payload.clone();
        event
    }

    /// What `event` names when only `/w/a.rs`, `/w/my notes.md` and `/x/b.rs` exist.
    fn prompted(event: &Value) -> Option<Prompted> {
        Prompt::from_event(event)?.prompted(Path::new("/w"), |path| {
            ["/w/a.rs", "/w/my notes.md", "/x/b.rs"]
                .map(Path::new)
                .contains(&path)
        })
    }

    fn paths(event: &Value) -> Vec<PathBuf> {
        prompted(event).map_or_default(|prompted| prompted.paths)
    }

    #[test]
    fn a_recorded_prompt_names_its_files() {
        let event = prompt_event(&json!({ "text": "read @a.rs and @/x/b.rs", "files": [] }));

        assert_eq!(
            Prompt::from_event(&event).unwrap().session,
            "ses_db225e4beffevm305I0GqXDDD4"
        );
        assert_eq!(
            prompted(&event),
            Some(Prompted {
                at: 1_796_602_469_191,
                paths: vec!["/w/a.rs".into(), "/x/b.rs".into()],
            })
        );
    }

    #[test]
    fn a_file_mention_shows_where_a_path_with_spaces_ends() {
        let event = prompt_event(&json!({
            "text": "read @a.rs and @my notes.md please",
            "files": [
                { "data": "c2VjcmV0", "mention": { "start": 15, "end": 27, "text": "@my notes.md" } },
                { "data": "c2VjcmV0" },
            ],
        }));

        assert_eq!(
            paths(&event),
            ["/w/my notes.md", "/w/a.rs"].map(PathBuf::from)
        );
    }

    #[test]
    fn a_file_both_mentioned_and_typed_counts_once() {
        let event = prompt_event(&json!({
            "text": "read @a.rs",
            "files": [{ "mention": { "text": "@a.rs" } }],
        }));

        assert_eq!(paths(&event), [PathBuf::from("/w/a.rs")]);
    }

    #[test]
    fn a_prompt_without_files_still_counts() {
        let event = prompt_event(&json!({ "text": "read @a.rs" }));

        assert_eq!(paths(&event), [PathBuf::from("/w/a.rs")]);
    }

    #[test]
    fn a_prompt_that_names_no_file_yields_nothing() {
        let event = prompt_event(&json!({ "text": "ask @someone", "files": [] }));

        assert_eq!(prompted(&event), None);
    }

    #[test]
    fn only_what_the_user_sent_is_a_prompt() {
        let user = prompt_event(&json!({ "text": "@a.rs" }));
        for item in ["synthetic", "compaction", "move"] {
            let mut event = user.clone();
            event["data"]["item"]["type"] = json!(item);
            assert!(Prompt::from_event(&event).is_none(), "{item}");
        }

        let mut other = user;
        other["type"] = json!("session.inbox.removed");
        assert!(Prompt::from_event(&other).is_none());
    }
}
