use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use regex::Regex;
use xtask::commands::docs_gate::{USER_DOCS, USER_VISIBLE, glob, report, surface};

use crate::support::git;

const KEY_BINDING: &str = "crates/agent-filetree/src/app/navigate.rs";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn repo_files() -> Vec<String> {
    let output = git(
        &repo_root(),
        &["ls-files", "--cached", "--others", "--exclude-standard"],
    );
    assert!(output.status.success(), "{output:?}");

    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

fn gated_paths() -> Vec<&'static str> {
    USER_VISIBLE
        .iter()
        .flat_map(|surface| surface.globs.iter().copied())
        .chain(USER_DOCS.iter().copied())
        .collect()
}

/// Runs `xtask docs-gate` with `stdin` piped in and `PR_LABELS` set to `labels`, or unset.
fn gate(stdin: &str, labels: Option<&str>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_xtask"));
    command
        .arg("docs-gate")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match labels {
        Some(labels) => command.env("PR_LABELS", labels),
        None => command.env_remove("PR_LABELS"),
    };

    let mut child = command.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn workflow() -> String {
    fs::read_to_string(repo_root().join(".github/workflows/docs-gate.yml")).unwrap()
}

/// The lines of the top-level `key:` block, without blank or comment lines.
fn block<'a>(text: &'a str, key: &str) -> Vec<&'a str> {
    let header = format!("{key}:");
    text.lines()
        .skip_while(|line| *line != header)
        .skip(1)
        .take_while(|line| line.trim().is_empty() || line.starts_with(' ') || line.starts_with('#'))
        .filter(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#'))
        .collect()
}

#[test]
fn fails_a_key_binding_change_with_no_user_doc_change() {
    let got = report(&[KEY_BINDING], &[]).unwrap();

    assert!(
        got.contains("crates/agent-filetree/src/app/navigate.rs (the keymap"),
        "{got}"
    );
    assert!(got.contains("docs-not-needed"), "{got}");
}

#[test]
fn passes_the_same_change_once_docs_not_needed_is_added() {
    assert_eq!(report(&[KEY_BINDING], &["bug", "docs-not-needed"]), None);
}

#[test]
fn passes_once_a_user_doc_changes_too() {
    for doc in USER_DOCS {
        assert_eq!(report(&[KEY_BINDING, doc], &[]), None, "{doc}");
    }
}

#[test]
fn fails_when_the_only_docs_changed_are_agent_or_contributor_docs() {
    let changed = [
        KEY_BINDING,
        "AGENTS.md",
        "docs/DEVELOPMENT.md",
        "docs/agents/tui-rules.md",
    ];

    assert!(report(&changed, &[]).is_some());
}

#[test]
fn passes_a_change_to_tests_only() {
    let changed = [
        "crates/agent-filetree/tests/it/config.rs",
        "crates/agent-filetree/src/ui/snapshots/agent_filetree__ui__help__tests__unfiltered_at_48.snap",
        "plugins/opencode/reporter/companion.test.ts",
        "plugins/claude/focus.test.ts",
    ];

    assert_eq!(report(&changed, &[]), None);
}

#[test]
fn passes_a_change_to_agent_docs_only() {
    let changed = [
        "AGENTS.md",
        "docs/agents/documentation-rules.md",
        "docs/DEVELOPMENT.md",
    ];

    assert_eq!(report(&changed, &[]), None);
}

#[test]
fn passes_a_dependency_only_bump() {
    let changed = [
        "Cargo.toml",
        "Cargo.lock",
        "mise.toml",
        "mise.lock",
        "plugins/opencode/reporter/package.json",
        "plugins/opencode/reporter/bun.lock",
        "plugins/claude/package.json",
        "plugins/claude/bun.lock",
    ];

    assert_eq!(report(&changed, &[]), None);
}

#[test]
fn fails_empty_input_labelled_or_not() {
    for labels in [&[][..], &["docs-not-needed"][..]] {
        let got = report(&[], labels).unwrap();
        assert!(got.contains("no changed paths"), "{got}");
    }
}

#[test]
fn each_surface_claims_its_paths() {
    let cases = [
        ("crates/agent-filetree/src/cli.rs", "CLI flags"),
        ("crates/agent-filetree/src/config.rs", "config keys"),
        ("crates/agent-filetree/src/tree/filter.rs", "config keys"),
        ("plugins/opencode/reporter/tui.ts", "the OpenCode plugins"),
        (
            "plugins/opencode/guards/guard-file.ts",
            "the OpenCode plugins",
        ),
        ("crates/core/src/guard.rs", "the OpenCode plugins"),
        ("plugins/claude/hooks/hooks.json", "the Claude Code plugin"),
        (".claude-plugin/marketplace.json", "the Claude Code plugin"),
        ("crates/agent-filetree/src/setup.rs", "the installer"),
        ("crates/agent-filetree/src/setup/claude.rs", "the installer"),
        ("crates/agent-filetree/src/ui/tree_view.rs", "the badges"),
        ("crates/agent-filetree/src/ui/feed.rs", "the feed"),
        ("crates/agent-filetree/src/ui/look.rs", "the look"),
        ("crates/agent-filetree/src/ui/ground.rs", "the cursor row"),
        ("crates/agent-filetree/src/ui.rs", "the footer"),
        ("crates/agent-filetree/src/ui/header.rs", "the header"),
        ("crates/agent-filetree/src/ui/pointer.rs", "its corner"),
        ("crates/agent-filetree/src/ui/search.rs", "the footer"),
        ("crates/agent-filetree/src/ui/help.rs", "the palettes"),
        ("crates/agent-filetree/src/ui/excerpt.rs", "the palettes"),
        ("crates/agent-filetree/src/ui/grep.rs", "the palettes"),
        ("crates/agent-filetree/src/ui/jump.rs", "the palettes"),
        ("crates/agent-filetree/src/ui/menu.rs", "the row's menu"),
        ("crates/agent-filetree/src/ui/palette.rs", "the palettes"),
        (
            "crates/agent-filetree/src/ui/toggles.rs",
            "the header's toggles",
        ),
        ("crates/agent-filetree/src/keymap.rs", "the keymap"),
        (
            "crates/agent-filetree/src/preview/pager.rs",
            "a file's peek and page",
        ),
        (
            "crates/agent-filetree/src/preview/ansi.rs",
            "a file's peek and page",
        ),
        (
            "crates/agent-filetree/src/preview/diff.rs",
            "a file's peek and page",
        ),
        (
            "crates/agent-filetree/src/preview/patch.rs",
            "a file's peek and page",
        ),
        (
            "crates/agent-filetree/src/ui/code.rs",
            "a file's peek and page",
        ),
        (
            "crates/agent-filetree/src/ui/page.rs",
            "a file's peek and page",
        ),
        (
            "crates/agent-filetree/src/ui/peek.rs",
            "a file's peek and page",
        ),
        (
            "crates/agent-filetree/src/ui/trail.rs",
            "a file's peek and page",
        ),
        (
            "crates/agent-filetree/src/git_diff.rs",
            "a file's peek and page",
        ),
    ];

    for (path, want) in cases {
        let got = surface(path);
        assert!(got.is_some_and(|got| got.contains(want)), "{path}: {got:?}");
    }
}

#[test]
fn every_glob_and_user_doc_names_a_file_in_the_repo() {
    let files = repo_files();

    for path in gated_paths() {
        let matcher = glob(path);
        assert!(files.iter().any(|file| matcher.is_match(file)), "{path}");
    }
}

#[test]
fn documentation_rules_lists_every_glob_and_user_doc() {
    let rules = fs::read_to_string(repo_root().join("docs/agents/documentation-rules.md")).unwrap();
    let after_heading = rules.split_once("## The docs gate").unwrap().1;
    let section = after_heading.split("\n## ").next().unwrap();

    for path in gated_paths() {
        assert!(section.contains(&format!("`{path}`")), "{path}");
    }
}

#[test]
fn every_config_sections_module_is_gated() {
    let sources = glob("crates/*/src/**/*.rs");
    let section_impl = Regex::new(r"(?m)^impl Section for ").unwrap();

    for file in repo_files().iter().filter(|file| sources.is_match(file)) {
        let text = fs::read_to_string(repo_root().join(file)).unwrap();
        if section_impl.is_match(&text) {
            assert!(surface(file).is_some(), "{file}");
        }
    }
}

#[test]
fn the_binary_fails_with_a_workflow_error_annotation() {
    let output = gate(&format!("{KEY_BINDING}\n"), Some("[]"));

    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("::error::docs gate:"));
}

#[test]
fn the_binary_fails_closed_on_a_blank_line_even_with_the_skip_label() {
    let output = gate("\n", Some(r#"["docs-not-needed"]"#));

    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("no changed paths"));
}

#[test]
fn the_binary_passes_silently_with_the_skip_label() {
    let output = gate(&format!("{KEY_BINDING}\n"), Some(r#"["docs-not-needed"]"#));

    assert!(output.status.success(), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
}

#[test]
fn the_binary_reads_unset_labels_as_none() {
    let output = gate(&format!("{KEY_BINDING}\n"), None);

    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("::error::docs gate:"));
}

#[test]
fn the_binary_fails_closed_on_labels_that_are_not_a_json_array_of_strings() {
    for labels in [r#""docs-not-needed""#, "[1]", "not json"] {
        let output = gate(&format!("{KEY_BINDING}\n"), Some(labels));

        assert_eq!(output.status.code(), Some(1), "{labels}: {output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr)
                .starts_with("xtask: PR_LABELS must be a JSON array of label names"),
            "{labels}: {output:?}"
        );
    }
}

#[test]
fn the_workflow_runs_on_pull_requests_into_any_base() {
    let text = workflow();
    let on_block = block(&text, "on");

    let keys: Vec<_> = on_block
        .iter()
        .filter(|line| line.starts_with("  ") && !line.starts_with("   "))
        .collect();
    assert_eq!(keys, [&"  pull_request:"]);

    let types = on_block
        .iter()
        .find_map(|line| line.trim().strip_prefix("types: ["))
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap();
    let mut types: Vec<_> = types.split(',').map(str::trim).collect();
    types.sort_unstable();
    assert_eq!(
        types,
        ["labeled", "opened", "reopened", "synchronize", "unlabeled"]
    );

    assert!(
        !on_block.iter().any(|line| line.contains("branches")),
        "{on_block:?}"
    );
}

#[test]
fn the_workflow_never_runs_with_a_write_token() {
    let text = workflow();

    assert!(!text.contains("pull_request_target"));
    assert!(!text.contains("secrets."));
    assert_eq!(
        block(&text, "permissions"),
        ["  contents: read", "  pull-requests: read"]
    );
    assert_eq!(
        text.lines()
            .filter(|line| line.trim_start().starts_with("permissions:"))
            .count(),
        1
    );
    let checkouts = text.matches("actions/checkout@").count();
    assert!(checkouts >= 1);
    assert_eq!(
        text.matches("persist-credentials: false").count(),
        checkouts
    );
}

#[test]
fn the_workflow_pins_every_action_to_a_commit_sha() {
    let pinned = Regex::new(r"uses: [^@\s]+@[0-9a-f]{40}(\s|$)").unwrap();

    for line in workflow().lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("uses:") || trimmed.starts_with("- uses:") {
            assert!(pinned.is_match(line), "{line}");
        }
    }
}

#[test]
fn the_workflow_never_cancels_one_of_its_own_runs() {
    assert!(
        !workflow()
            .lines()
            .any(|line| line.starts_with("concurrency:"))
    );
}
