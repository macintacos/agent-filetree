//! `xtask docs-gate`: fails a pull request that changes a user-visible path but none of the
//! user docs that describe it.

use std::env;
use std::io;
use std::process::ExitCode;

use anyhow::{Context, anyhow};
use globset::{GlobBuilder, GlobMatcher};

/// The PR label that waives the gate when every user doc is still accurate.
const SKIP_LABEL: &str = "docs-not-needed";

/// The docs a user reads. Keep in sync with docs/agents/documentation-rules.md § The docs
/// gate and AGENTS.md § The docs gate.
pub const USER_DOCS: &[&str] = &["README.md", GUIDE, REFERENCE, BEHAVIOUR, CONFIG, INSTALL];

const GUIDE: &str = "docs/guide.md";
const REFERENCE: &str = "docs/reference.md";
const BEHAVIOUR: &str = "docs/behaviour.md";
const CONFIG: &str = "docs/config.md";
const INSTALL: &str = "docs/install.md";

/// A part of what a user sees: the paths that define it, and the user docs that describe it.
#[derive(Debug)]
pub struct Surface {
    pub name: &'static str,
    pub globs: &'static [&'static str],
    pub docs: &'static [&'static str],
}

/// What a user sees. A path is reported under the first entry it matches. Keep in sync with
/// docs/agents/documentation-rules.md § The docs gate and AGENTS.md § The docs gate.
pub const USER_VISIBLE: &[Surface] = &[
    Surface {
        name: "CLI flags and the version",
        globs: &[
            "crates/agent-filetree/src/cli.rs",
            "crates/agent-filetree/src/version.rs",
        ],
        docs: &[REFERENCE],
    },
    Surface {
        name: "config keys and defaults",
        globs: &[
            "crates/agent-filetree/src/config.rs",
            "crates/agent-filetree/src/launch.rs",
            "crates/agent-filetree/src/preview.rs",
            "crates/agent-filetree/src/tree/filter.rs",
        ],
        docs: &[CONFIG],
    },
    Surface {
        name: "the OpenCode plugin: /filetree, its keybind and plugin options",
        globs: &["plugins/opencode/*/*.ts"],
        docs: &[REFERENCE, BEHAVIOUR, CONFIG, INSTALL],
    },
    Surface {
        name: "the Claude Code plugin: /filetree, its options, its hooks, its Focus mod and its marketplace entry",
        globs: &[
            "plugins/claude/*.ts",
            "plugins/claude/hooks/*",
            "plugins/claude/.claude-plugin/plugin.json",
            ".claude-plugin/marketplace.json",
        ],
        docs: &[REFERENCE, BEHAVIOUR, CONFIG, INSTALL],
    },
    Surface {
        name: "the installer: what agent-filetree setup checks, asks and writes",
        globs: &[
            "crates/agent-filetree/src/setup.rs",
            "crates/agent-filetree/src/setup/*.rs",
        ],
        docs: &[INSTALL, "README.md"],
    },
    Surface {
        name: "what the badges, the feed and the cursor row show",
        globs: &[
            "crates/agent-filetree/src/ui/tree_view.rs",
            "crates/agent-filetree/src/ui/tree_view/*.rs",
            "crates/agent-filetree/src/ui/feed.rs",
            "crates/agent-filetree/src/ui/inspect.rs",
            "crates/agent-filetree/src/ui/lanes.rs",
            "crates/agent-filetree/src/ui/ground.rs",
            "crates/agent-filetree/src/shell/written.rs",
            "crates/agent-filetree/src/corners.rs",
            "crates/agent-filetree/src/theme.rs",
            "crates/agent-filetree/src/theme/*.rs",
            "crates/core/src/store.rs",
        ],
        docs: &[REFERENCE, BEHAVIOUR, CONFIG],
    },
    Surface {
        name: "which files a tool call lights",
        globs: &[
            "crates/agent-filetree/src/ignore_rules.rs",
            "crates/agent-filetree/src/shell.rs",
            "crates/agent-filetree/src/shell/*.rs",
            "crates/agent-filetree/src/tool_paths.rs",
            "crates/agent-filetree/src/claude/hook/tool.rs",
            "crates/agent-filetree/src/opencode/adapter.rs",
        ],
        docs: &[BEHAVIOUR, CONFIG],
    },
    Surface {
        name: "the header with its switch, the keys named on screen, the footer and its corner",
        globs: &[
            "crates/agent-filetree/src/ui.rs",
            "crates/agent-filetree/src/ui/command.rs",
            "crates/agent-filetree/src/ui/corner.rs",
            "crates/agent-filetree/src/ui/footer.rs",
            "crates/agent-filetree/src/ui/header.rs",
            "crates/agent-filetree/src/ui/keys.rs",
            "crates/agent-filetree/src/ui/pointer.rs",
            "crates/agent-filetree/src/ui/search.rs",
            "crates/agent-filetree/src/ui/switch.rs",
        ],
        docs: &[REFERENCE, BEHAVIOUR],
    },
    Surface {
        name: "the look's line, under its preview",
        globs: &["crates/agent-filetree/src/ui/look.rs"],
        docs: &[BEHAVIOUR],
    },
    Surface {
        name: "a file's peek and page, and its diff: how it's drawn, the order of a folder's files, and the notices drawn for it",
        globs: &[
            "crates/agent-filetree/src/git_diff.rs",
            "crates/agent-filetree/src/git_status/since.rs",
            "crates/agent-filetree/src/preview/diff.rs",
            "crates/agent-filetree/src/preview/highlight.rs",
            "crates/agent-filetree/src/preview/patch.rs",
            "crates/agent-filetree/src/ui/code.rs",
            "crates/agent-filetree/src/ui/expander.rs",
            "crates/agent-filetree/src/ui/page.rs",
            "crates/agent-filetree/src/ui/peek.rs",
            "crates/agent-filetree/src/ui/trail.rs",
        ],
        docs: &[BEHAVIOUR, CONFIG],
    },
    Surface {
        name: "the review: what it compares, its list, its diff, its comments and the text it hands over",
        globs: &[
            "crates/agent-filetree/src/review.rs",
            "crates/agent-filetree/src/review/*.rs",
            "crates/agent-filetree/src/ui/review.rs",
            "crates/agent-filetree/src/ui/review/*.rs",
        ],
        docs: &[REFERENCE, BEHAVIOUR, CONFIG],
    },
    Surface {
        name: "the keymap, the palettes, the row's menu, the header's toggles, and each feature's keys and config section",
        globs: &[
            "crates/agent-filetree/src/keymap.rs",
            "crates/agent-filetree/src/ui/help.rs",
            "crates/agent-filetree/src/ui/excerpt.rs",
            "crates/agent-filetree/src/ui/grep.rs",
            "crates/agent-filetree/src/ui/jump.rs",
            "crates/agent-filetree/src/ui/menu.rs",
            "crates/agent-filetree/src/ui/palette.rs",
            "crates/agent-filetree/src/ui/toggles.rs",
            "crates/agent-filetree/src/app.rs",
            "crates/agent-filetree/src/app/**",
        ],
        docs: &[REFERENCE, BEHAVIOUR, CONFIG],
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
pub fn surface(path: &str) -> Option<&'static Surface> {
    if glob(TEST_FILE).is_match(path) {
        return None;
    }

    USER_VISIBLE.iter().find(|surface| {
        surface
            .globs
            .iter()
            .any(|pattern| glob(pattern).is_match(path))
    })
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

    let undocumented: Vec<String> = changed
        .iter()
        .filter_map(|path| Some((path, surface(path)?)))
        .filter(|(_, surface)| !surface.docs.iter().any(|doc| changed.contains(doc)))
        .map(|(path, surface)| {
            format!(
                "{path} ({}) is described in {}",
                surface.name,
                surface.docs.join(", ")
            )
        })
        .collect();
    if undocumented.is_empty() {
        return None;
    }

    Some(format!(
        "a user-visible path changed, but none of the pages that describe it did: {}. Update each page the change makes wrong and the steps in {GUIDE} that use it, or add the {SKIP_LABEL} label and say in the PR body why every doc is still accurate.",
        undocumented.join("; ")
    ))
}

/// The label names in `PR_LABELS`: none when unset.
///
/// # Errors
///
/// Fails unless `raw` is a JSON array of strings.
fn labels(raw: Option<&str>) -> anyhow::Result<Vec<String>> {
    let Some(raw) = raw else {
        return Ok(Vec::new());
    };

    serde_json::from_str(raw)
        .map_err(|_| anyhow!("PR_LABELS must be a JSON array of label names, got {raw}"))
}

/// Reads the changed paths from stdin and the labels from `PR_LABELS`, and prints a
/// `::error::` annotation and returns 1 when the gate fails.
///
/// # Errors
///
/// Fails when stdin cannot be read or `PR_LABELS` is not a JSON array of strings.
pub fn run() -> anyhow::Result<ExitCode> {
    let stdin = io::read_to_string(io::stdin()).context("reading the changed paths from stdin")?;

    let raw_labels = match env::var("PR_LABELS") {
        Ok(raw) => Some(raw),
        Err(env::VarError::NotPresent) => None,
        Err(err) => return Err(err).context("reading PR_LABELS"),
    };
    let labels = labels(raw_labels.as_deref())?;
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();

    let changed: Vec<&str> = stdin
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();

    Ok(match report(&changed, &labels) {
        Some(report) => {
            println!("::error::docs gate: {report}");
            ExitCode::FAILURE
        }
        None => ExitCode::SUCCESS,
    })
}
