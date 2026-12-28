use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use agent_filetree::claude::hook::{Payload, Place, activities};
use agent_filetree::tool_paths::resolve_on_disk;
use agent_filetree_core::WriteKind;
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

/// The source and destination of each move an ended `command` is known to have made, run in a
/// repository that holds `a.rs`, `c.rs` and `docs/guide.md`.
fn moves_of(command: &str) -> Vec<[PathBuf; 2]> {
    let temp = tempfile::tempdir().unwrap();
    let dir = fs::canonicalize(temp.path()).unwrap();
    fs::create_dir(dir.join("docs")).unwrap();
    for file in ["a.rs", "c.rs", "docs/guide.md"] {
        fs::write(dir.join(file), "").unwrap();
    }
    assert!(git(&dir, &["init", "-q"]).status.success());
    assert!(git(&dir, &["add", "."]).status.success());
    Command::new("sh")
        .args(["-c", command])
        .current_dir(&dir)
        .status()
        .unwrap();

    let payload: Payload = serde_json::from_value(json!({
        "hook_event_name": "PostToolUse",
        "session_id": "s1",
        "cwd": dir,
        "tool_name": "Bash",
        "tool_use_id": "t1",
        "tool_input": { "command": command },
        "tool_response": { "stdout": "" },
    }))
    .unwrap();
    let place = Place {
        home: &dir,
        started_in: &dir,
    };

    resolve_on_disk(activities(&payload, &place, 1))
        .into_iter()
        .filter(|activity| activity.write_kind == Some(WriteKind::Moved))
        .map(|activity| {
            let paths = activity.paths.iter();
            let relative = paths.map(|path| path.strip_prefix(&dir).unwrap().to_path_buf());
            relative.collect::<Vec<_>>().try_into().unwrap()
        })
        .collect()
}

#[test]
fn a_move_lands_where_the_disk_says_it_did() {
    let both = [["a.rs", "docs/a.rs"], ["c.rs", "docs/c.rs"]];
    let rows: [(&str, &[[&str; 2]]); 8] = [
        ("mv a.rs b.rs", &[["a.rs", "b.rs"]]),
        ("mv a.rs c.rs", &[["a.rs", "c.rs"]]),
        ("mv a.rs docs", &[["a.rs", "docs/a.rs"]]),
        ("mv a.rs docs/", &[["a.rs", "docs/a.rs"]]),
        ("mv a.rs docs/b.rs", &[["a.rs", "docs/b.rs"]]),
        ("git mv a.rs docs", &[["a.rs", "docs/a.rs"]]),
        ("mv a.rs c.rs docs", &both),
        ("git mv a.rs c.rs docs", &both),
    ];
    assert_moves(&rows);
}

#[test]
fn a_move_the_disk_cannot_settle_is_not_claimed() {
    let rows: [(&str, &[[&str; 2]]); 6] = [
        ("mv -n a.rs c.rs", &[]),
        ("mv a.rs b.rs; mv b.rs elsewhere.rs; touch a.rs", &[]),
        ("mv docs pages", &[]),
        (
            "touch docs/a.rs && git mv -k a.rs c.rs docs",
            &[["c.rs", "docs/c.rs"]],
        ),
        (
            "git mv a.rs c.rs docs && echo stub > a.rs",
            &[["c.rs", "docs/c.rs"]],
        ),
        (
            "mkdir elsewhere && mv docs a.rs elsewhere",
            &[["a.rs", "elsewhere/a.rs"]],
        ),
    ];
    assert_moves(&rows);
}

/// Checks that [`moves_of`] each command gives exactly the moves beside it.
#[track_caller]
fn assert_moves(rows: &[(&str, &[[&str; 2]])]) {
    for (command, expected) in rows {
        let expected: Vec<[PathBuf; 2]> = expected
            .iter()
            .map(|pair| pair.map(PathBuf::from))
            .collect();
        assert_eq!(moves_of(command), expected, "{command}");
    }
}
