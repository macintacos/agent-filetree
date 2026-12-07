import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";

import {
  docsGateReport,
  SKIP_LABEL,
  USER_DOCS,
  USER_VISIBLE,
  userVisibleSurface,
} from "./docs-gate.ts";

const ROOT = join(import.meta.dir, "..");
const KEY_BINDING = "crates/agent-filetree/src/app/navigate.rs";

describe("docsGateReport", () => {
  test("fails a key binding change with no user doc change", () => {
    const report = docsGateReport([KEY_BINDING], []);
    expect(report).toContain(`${KEY_BINDING} (the keymap`);
    expect(report).toContain(SKIP_LABEL);
  });

  test("passes the same change once docs-not-needed is added", () => {
    expect(docsGateReport([KEY_BINDING], ["bug", SKIP_LABEL])).toBeNull();
  });

  test("passes once a user doc changes too", () => {
    for (const doc of USER_DOCS) expect(docsGateReport([KEY_BINDING, doc], [])).toBeNull();
  });

  test("fails when the only docs changed are agent or contributor docs", () => {
    const changed = [KEY_BINDING, "AGENTS.md", "docs/DEVELOPMENT.md", "docs/agents/tui-rules.md"];
    expect(docsGateReport(changed, [])).not.toBeNull();
  });

  test("passes a change to tests only", () => {
    const changed = [
      "crates/agent-filetree/tests/it/config.rs",
      "crates/agent-filetree/src/ui/snapshots/agent_filetree__ui__help__tests__lists_the_default_keymap_by_group.snap",
      "plugins/opencode/reporter/companion.test.ts",
    ];
    expect(docsGateReport(changed, [])).toBeNull();
  });

  test("passes a change to agent docs only", () => {
    const changed = ["AGENTS.md", "docs/agents/documentation-rules.md", "docs/DEVELOPMENT.md"];
    expect(docsGateReport(changed, [])).toBeNull();
  });

  test("passes a dependency-only bump", () => {
    const changed = [
      "Cargo.toml",
      "Cargo.lock",
      "mise.toml",
      "mise.lock",
      "plugins/opencode/reporter/package.json",
      "plugins/opencode/reporter/bun.lock",
    ];
    expect(docsGateReport(changed, [])).toBeNull();
  });

  test("fails empty input, labelled or not", () => {
    expect(docsGateReport([], [])).toContain("no changed paths");
    expect(docsGateReport([], [SKIP_LABEL])).toContain("no changed paths");
  });
});

describe("userVisibleSurface", () => {
  test.each([
    ["crates/agent-filetree/src/cli.rs", "CLI flags"],
    ["crates/agent-filetree/src/settings.rs", "config keys"],
    ["plugins/opencode/reporter/tui.ts", "the OpenCode plugins"],
    ["plugins/opencode/guards/guard-file.ts", "the OpenCode plugins"],
    ["crates/core/src/guard.rs", "the OpenCode plugins"],
    ["crates/agent-filetree/src/ui/tree_view.rs", "the badges"],
    ["crates/agent-filetree/src/ui/feed.rs", "the feed"],
    ["crates/agent-filetree/src/ui/help.rs", "the ? overlay"],
    ["crates/agent-filetree/src/keymap.rs", "the keymap"],
  ])("%s is user-visible", (path, surface) => {
    expect(userVisibleSurface(path)).toContain(surface);
  });

  test("every glob and user doc names a file in the repo", () => {
    const globs = [...USER_VISIBLE.flatMap((entry) => entry.globs), ...USER_DOCS];
    for (const glob of globs) {
      const [firstMatch] = new Bun.Glob(glob).scanSync({ cwd: ROOT });
      expect(firstMatch, glob).toBeDefined();
    }
  });

  test("documentation-rules.md § The docs gate lists every glob and user doc", async () => {
    const rules = await Bun.file(join(ROOT, "docs/agents/documentation-rules.md")).text();
    const section = rules.split("## The docs gate")[1]?.split("\n## ")[0] ?? "";
    for (const path of [...USER_VISIBLE.flatMap((entry) => entry.globs), ...USER_DOCS])
      expect(section).toContain(`\`${path}\``);
  });

  test("every config section's module is gated", () => {
    for (const file of new Bun.Glob("crates/*/src/**/*.rs").scanSync({ cwd: ROOT }))
      if (/^impl Section for /m.test(readFileSync(join(ROOT, file), "utf8")))
        expect(userVisibleSurface(file), file).not.toBeNull();
  });
});

describe("the entry point", () => {
  function runGate(labels: string) {
    const proc = Bun.spawnSync([process.execPath, join(import.meta.dir, "docs-gate.ts")], {
      stdin: new TextEncoder().encode(`${KEY_BINDING}\n`),
      env: { ...process.env, PR_LABELS: labels },
    });
    return { exit: proc.exitCode, stdout: proc.stdout.toString() };
  }

  test("fails with a workflow error annotation", () => {
    const { exit, stdout } = runGate("[]");
    expect(exit).toBe(1);
    expect(stdout).toContain("::error::docs gate:");
  });

  test("passes silently with the skip label", () => {
    const { exit, stdout } = runGate(`["${SKIP_LABEL}"]`);
    expect(exit).toBe(0);
    expect(stdout).toBe("");
  });

  test("fails closed on labels that are not a JSON array", () => {
    expect(runGate(`"${SKIP_LABEL}"`).exit).not.toBe(0);
  });
});

describe("the workflow", async () => {
  const text = await Bun.file(join(ROOT, ".github/workflows/docs-gate.yml")).text();
  const workflow = Bun.YAML.parse(text) as {
    on: { pull_request: { types: string[]; branches?: string[] } };
    permissions: unknown;
    concurrency?: unknown;
    jobs: Record<
      string,
      { permissions?: unknown; steps: { uses?: string; with?: Record<string, unknown> }[] }
    >;
  };
  const jobs = Object.values(workflow.jobs);
  const steps = jobs.flatMap((job) => job.steps);

  test("runs on pull requests into any base, re-running on label changes", () => {
    expect(Object.keys(workflow.on)).toEqual(["pull_request"]);
    expect([...workflow.on.pull_request.types].sort()).toEqual([
      "labeled",
      "opened",
      "reopened",
      "synchronize",
      "unlabeled",
    ]);
    expect(workflow.on.pull_request.branches).toBeUndefined();
  });

  test("never runs with a write token", () => {
    expect(text).not.toContain("pull_request_target");
    expect(text).not.toContain("secrets.");
    expect(workflow.permissions).toEqual({ contents: "read", "pull-requests": "read" });
    expect(jobs.every((job) => job.permissions === undefined)).toBe(true);
    for (const step of steps.filter((step) => step.uses?.startsWith("actions/checkout@")))
      expect(step.with?.["persist-credentials"]).toBe(false);
  });

  test("pins every action to a commit SHA", () => {
    for (const step of steps.filter((step) => step.uses !== undefined))
      expect(step.uses).toMatch(/@[0-9a-f]{40}$/);
  });

  test("never cancels one of its own runs", () => {
    expect(workflow.concurrency).toBeUndefined();
  });
});
