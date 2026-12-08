//! `xtask docs-gate`: fails a pull request that changes a user-visible path but no user doc.

use anyhow::anyhow;
use globset::{GlobBuilder, GlobMatcher};

/// The PR label that waives the gate when every user doc is still accurate.
pub const SKIP_LABEL: &str = "docs-not-needed";

/// The docs a user reads. Keep in sync with docs/agents/documentation-rules.md § The docs
/// gate and AGENTS.md § The docs gate.
pub const USER_DOCS: &[&str] = &["README.md", "docs/keys.md", "docs/config.md"];

/// A part of what a user sees, and the paths that define it.
#[derive(Debug)]
pub struct Surface {
    pub name: &'static str,
    pub globs: &'static [&'static str],
}

/// What a user sees, and the paths that define it. A path is reported under the first entry
/// it matches. Keep in sync with docs/agents/documentation-rules.md § The docs gate and
/// AGENTS.md § The docs gate.
pub const USER_VISIBLE: &[Surface] = &[
    Surface {
        name: "CLI flags",
        globs: &["crates/agent-filetree/src/cli.rs"],
    },
    Surface {
        name: "config keys and defaults",
        globs: &[
            "crates/agent-filetree/src/config.rs",
            "crates/agent-filetree/src/settings.rs",
            "crates/agent-filetree/src/launch.rs",
            "crates/agent-filetree/src/preview.rs",
        ],
    },
    Surface {
        name: "the OpenCode plugins: /filetree, its keybind, plugin options and the guard file format",
        globs: &["plugins/opencode/*/*.ts", "crates/core/src/guard.rs"],
    },
    Surface {
        name: "what the badges and the feed show",
        globs: &[
            "crates/agent-filetree/src/ui/tree_view.rs",
            "crates/agent-filetree/src/ui/feed.rs",
            "crates/agent-filetree/src/theme.rs",
            "crates/core/src/store.rs",
        ],
    },
    Surface {
        name: "the keymap, the ? overlay, and each feature's keys and config section",
        globs: &[
            "crates/agent-filetree/src/keymap.rs",
            "crates/agent-filetree/src/ui/help.rs",
            "crates/agent-filetree/src/app.rs",
            "crates/agent-filetree/src/app/**",
        ],
    },
];

const TEST_FILE: &str = "**/*.test.ts";

/// A matcher for `pattern` whose `*` stops at `/`.
///
/// # Panics
///
/// Panics when `pattern` is not a valid glob; every caller passes a literal pattern.
#[must_use]
pub fn glob(pattern: &str) -> GlobMatcher {
    GlobBuilder::new(pattern)
        .literal_separator(true)
        .build()
        .expect("a docs-gate glob should be valid")
        .compile_matcher()
}

/// The surface `path` changes, or None for a test file or a path in no entry.
#[must_use]
pub fn surface(path: &str) -> Option<&'static str> {
    if glob(TEST_FILE).is_match(path) {
        return None;
    }

    USER_VISIBLE
        .iter()
        .find(|surface| {
            surface
                .globs
                .iter()
                .any(|pattern| glob(pattern).is_match(path))
        })
        .map(|surface| surface.name)
}

/// The gate's failure message, or None when the pull request passes.
#[must_use]
pub fn report(changed: &[&str], labels: &[&str]) -> Option<String> {
    // Before the label: empty input means the pipe broke, which a label must not mask.
    if changed.is_empty() {
        return Some(
            "read no changed paths; a pull request always changes at least one.".to_owned(),
        );
    }
    if labels.contains(&SKIP_LABEL) {
        return None;
    }

    let visible: Vec<String> = changed
        .iter()
        .filter_map(|path| surface(path).map(|name| format!("{path} ({name})")))
        .collect();
    if visible.is_empty() || changed.iter().any(|path| USER_DOCS.contains(path)) {
        return None;
    }

    Some(format!(
        "{} changed, but no user doc ({}) did. Update the doc that describes it, or add the {SKIP_LABEL} label and say in the PR body why every doc is still accurate.",
        visible.join(", "),
        USER_DOCS.join(", ")
    ))
}

/// The label names in `PR_LABELS`: none when unset.
///
/// # Errors
///
/// Fails unless `raw` is a JSON array of strings.
pub fn labels(raw: Option<&str>) -> anyhow::Result<Vec<String>> {
    let Some(raw) = raw else {
        return Ok(Vec::new());
    };

    serde_json::from_str(raw)
        .map_err(|_| anyhow!("PR_LABELS must be a JSON array of label names, got {raw}"))
}
