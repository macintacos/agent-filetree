use std::fs;
use std::path::Path;

use agent_filetree::claude::hook::{Payload, Place, activities};
use agent_filetree::tool_paths::resolve_on_disk;
use serde_json::json;

use crate::support::git;

#[test]
fn a_folder_in_another_worktree_counts_as_the_project_and_an_unrelated_one_does_not() {
    let temp = tempfile::tempdir().unwrap();
    let dir = fs::canonicalize(temp.path()).unwrap();
    let [main, linked, unrelated] = ["main", "linked", "unrelated"].map(|name| dir.join(name));
    fs::create_dir(&main).unwrap();
    for args in [
        &["init", "-q"][..],
        &["commit", "-q", "--allow-empty", "-m", "base"],
        &["worktree", "add", "-q", linked.to_str().unwrap()],
    ] {
        assert!(git(&main, args).status.success(), "git {args:?}");
    }
    for folder in [&main, &linked, &unrelated] {
        fs::create_dir_all(folder.join("src")).unwrap();
    }
    for file in [
        linked.join("src/a.rs"),
        linked.join("b.rs"),
        unrelated.join("src/a.rs"),
        main.join("c.rs"),
    ] {
        fs::write(file, "").unwrap();
    }

    let lit_from = |location: &Path| {
        let cwd = location.join("src");
        let payload: Payload = serde_json::from_value(json!({
            "hook_event_name": "PreToolUse",
            "session_id": "s1",
            "cwd": cwd,
            "tool_name": "mcp__probe__text_tool",
            "tool_use_id": "t1",
            "tool_input": { "text": "a.rs b.rs c.rs src" },
        }))
        .unwrap();
        let place = Place {
            home: &main.join("src"),
            started_in: &cwd,
        };

        resolve_on_disk(activities(&payload, &place, 1))
            .remove(0)
            .paths
    };

    assert_eq!(
        lit_from(&linked),
        [
            linked.join("src/a.rs"),
            linked.join("b.rs"),
            main.join("c.rs")
        ]
    );
    assert_eq!(lit_from(&unrelated), [main.join("c.rs")]);
}
