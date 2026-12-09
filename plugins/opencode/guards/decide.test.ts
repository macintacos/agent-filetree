import { afterEach, beforeEach, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { decide, type Evaluation, type Scope } from "./decide.ts";
import type { GuardList } from "./guard-file.ts";
import { type PathCase, type RealPath, realpathDeep } from "./paths.ts";

type Case = {
  case: string;
  action: string;
  resources: string[];
  guards?: string[];
  invalid?: string;
  pathCase?: PathCase;
  directory?: string;
  guardDir?: string;
  files?: string[];
  dirs?: string[];
  links?: [string, string][];
  decision: { effect: "deny" | "ask"; message: string } | null;
};

const cases = readFileSync(
  new URL("../../../tests/fixtures/contracts/guard-decisions.jsonl", import.meta.url),
  "utf8",
)
  .trim()
  .split("\n")
  .map((line) => JSON.parse(line) as Case);

let home: RealPath;
let state: RealPath;
let root: RealPath;

// keep in sync with decides_every_contract_case in crates/agent-filetree/tests/it/guards.rs
beforeEach(() => {
  home = realpathDeep(mkdtempSync(join(tmpdir(), "guards-home-")));
  state = realpathDeep(mkdtempSync(join(tmpdir(), "guards-state-")));
  mkdirSync(join(home, "proj", "src", "secret"), { recursive: true });
  root = realpathDeep(join(home, "proj"));
  mkdirSync(join(root, "notes"));
  writeFileSync(join(root, "src", "secret", "plan.txt"), "plum");
  writeFileSync(join(root, "src", "secretary.txt"), "");
  writeFileSync(join(root, "src", "open.txt"), "");
  symlinkSync(join(root, "src", "secret"), join(root, "alias"));
});

afterEach(() => {
  rmSync(home, { recursive: true, force: true });
  rmSync(state, { recursive: true, force: true });
});

function placed(text: string): string {
  return text.replaceAll("{root}", root).replaceAll("{home}", home).replaceAll("{state}", state);
}

function scopeOf(c: Case): Scope {
  return {
    directory: placed(c.directory ?? "{root}"),
    root,
    pathCase: c.pathCase ?? "sensitive",
    guardDir: realpathDeep(placed(c.guardDir ?? "{state}/agent-filetree/guards")),
    home,
  };
}

test.each(cases.map((c) => [c.case, c] as const))("%s", (_, c) => {
  for (const dir of c.dirs ?? []) mkdirSync(placed(dir), { recursive: true });
  for (const file of c.files ?? []) writeFileSync(placed(file), "");
  for (const [target, link] of c.links ?? []) symlinkSync(placed(target), placed(link));
  const guards: GuardList =
    c.invalid === undefined
      ? { paths: c.guards ?? ["src/secret", "notes/Plan.md"] }
      : { invalid: c.invalid };
  const evaluation: Evaluation = {
    action: c.action,
    resources: c.resources.map(placed),
    effect: "allow",
  };

  const expected = c.decision && { ...c.decision, message: placed(c.decision.message) };
  expect(decide(evaluation, scopeOf(c), guards) ?? null).toEqual(expected);
});

test.each(["edit", "shell"])("no decision for a %s already denied", (action) => {
  const evaluation: Evaluation = { action, resources: ["src/secret/plan.txt"], effect: "deny" };
  const scope = scopeOf({ case: "", action, resources: [], decision: null });
  expect(decide(evaluation, scope, { paths: ["src/secret"] })).toBeUndefined();
});
