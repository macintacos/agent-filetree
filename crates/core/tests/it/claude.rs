use std::collections::HashMap;
use std::path::Path;

use agent_filetree_core::{Activity, Agent, Kind, Phase};

use crate::support::fixture_lines;

#[test]
fn activity_matches_the_recorded_session() {
    let mut counts: HashMap<(Phase, Kind), usize> = HashMap::new();
    for line in fixture_lines("claude/activity.jsonl") {
        let activity: Activity = serde_json::from_str(&line).expect("parses as Activity");

        assert_eq!(activity.agent, Agent::ClaudeCode);
        assert_eq!(activity.location, Path::new("/work/claude/sandbox"));
        for path in &activity.paths {
            assert!(path.is_absolute(), "{}: not absolute", path.display());
            assert!(
                path.starts_with(&activity.location),
                "{}: outside its location",
                path.display()
            );
        }

        *counts.entry((activity.phase, activity.kind)).or_default() += 1;
    }

    let expected = HashMap::from([
        ((Phase::Started, Kind::Read), 8),
        ((Phase::Started, Kind::Write), 7),
        ((Phase::Started, Kind::Search), 4),
        ((Phase::Started, Kind::Git), 2),
        ((Phase::Started, Kind::Other), 4),
        ((Phase::Succeeded, Kind::Read), 8),
        ((Phase::Succeeded, Kind::Write), 6),
        ((Phase::Succeeded, Kind::Search), 4),
        ((Phase::Succeeded, Kind::Git), 2),
        ((Phase::Succeeded, Kind::Other), 4),
        ((Phase::Failed, Kind::Shell), 1),
    ]);
    assert_eq!(counts, expected);
}
