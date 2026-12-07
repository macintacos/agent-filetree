#!/usr/bin/env bun
// Reads a pull request's changed paths on stdin and fails when one is user-visible but no
// user doc changed. Run by .github/workflows/docs-gate.yml. PR_LABELS holds the PR's label
// names as a JSON array (unset = none); a failure prints a ::error:: annotation and exits 1.
// ponytail: scripts/ has no tsconfig, so tsc never checks it; give it a package.json and tsconfig.json (typescript, @types/bun) when a second script lands.

export const SKIP_LABEL = "docs-not-needed";

/** The docs a user reads. Keep in sync with docs/agents/documentation-rules.md § The docs
 * gate and AGENTS.md § The docs gate. */
export const USER_DOCS: readonly string[] = ["README.md", "docs/keys.md", "docs/config.md"];

/** What a user sees, and the paths that define it. A path is reported under the first
 * entry it matches. Keep in sync with docs/agents/documentation-rules.md § The docs gate
 * and AGENTS.md § The docs gate. */
export const USER_VISIBLE: readonly { surface: string; globs: readonly string[] }[] = [
  { surface: "CLI flags", globs: ["crates/agent-filetree/src/cli.rs"] },
  {
    surface: "config keys and defaults",
    globs: [
      "crates/agent-filetree/src/config.rs",
      "crates/agent-filetree/src/settings.rs",
      "crates/agent-filetree/src/launch.rs",
      "crates/agent-filetree/src/preview.rs",
    ],
  },
  {
    surface:
      "the OpenCode plugins: /filetree, its keybind, plugin options and the guard file format",
    globs: ["plugins/opencode/*/*.ts", "crates/core/src/guard.rs"],
  },
  {
    surface: "what the badges and the feed show",
    globs: [
      "crates/agent-filetree/src/ui/tree_view.rs",
      "crates/agent-filetree/src/ui/feed.rs",
      "crates/agent-filetree/src/theme.rs",
      "crates/core/src/store.rs",
    ],
  },
  {
    surface: "the keymap, the ? overlay, and each feature's keys and config section",
    globs: [
      "crates/agent-filetree/src/keymap.rs",
      "crates/agent-filetree/src/ui/help.rs",
      "crates/agent-filetree/src/app.rs",
      "crates/agent-filetree/src/app/**",
    ],
  },
];

const TEST_FILE = new Bun.Glob("**/*.test.ts");

/** The surface `path` changes, or null when it is a test file or no surface's. */
export function userVisibleSurface(path: string): string | null {
  if (TEST_FILE.match(path)) return null;
  return (
    USER_VISIBLE.find(({ globs }) => globs.some((glob) => new Bun.Glob(glob).match(path)))
      ?.surface ?? null
  );
}

/** The gate's failure message, or null when the pull request passes. */
export function docsGateReport(
  changed: readonly string[],
  labels: readonly string[],
): string | null {
  // Before the label: empty input means the pipe broke, which a label must not mask.
  if (changed.length === 0)
    return "read no changed paths; a pull request always changes at least one.";
  if (labels.includes(SKIP_LABEL)) return null;

  const visibleChanges = changed.flatMap((path) => {
    const surface = userVisibleSurface(path);
    return surface === null ? [] : [`${path} (${surface})`];
  });
  if (visibleChanges.length === 0) return null;
  if (changed.some((path) => USER_DOCS.includes(path))) return null;

  return `${visibleChanges.join(", ")} changed, but no user doc (${USER_DOCS.join(", ")}) did. Update the doc that describes it, or add the ${SKIP_LABEL} label and say in the PR body why every doc is still accurate.`;
}

if (import.meta.main) {
  const changed = (await Bun.stdin.text())
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean);
  const labels: unknown = JSON.parse(process.env.PR_LABELS ?? "[]");
  if (
    !Array.isArray(labels) ||
    !labels.every((label): label is string => typeof label === "string")
  )
    throw new Error(`PR_LABELS must be a JSON array of label names, got ${process.env.PR_LABELS}`);

  const report = docsGateReport(changed, labels);
  if (report !== null) {
    console.log(`::error::docs gate: ${report}`);
    process.exitCode = 1;
  }
}
