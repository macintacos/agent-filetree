import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { type Focus, sameView, viewOf } from "./focus.ts";

const pane = "block:00000000-0000-7000-8000-000000000001";
const origin = { pane, pid: 4242, cwd: "/work/cwd" };
const sessions = {
  get: (id: string) =>
    id === "ses_unsynced" ? undefined : { location: { directory: "/work/repo" } },
  root: (id: string) => (id === "ses_child" ? "ses_root" : id),
};
const at = 1796585746746;

describe("viewOf", () => {
  test("home shows no session, in the TUI's cwd", () => {
    expect(viewOf({ type: "home" }, sessions, origin)).toEqual({
      agent: "opencode",
      pane,
      sessionId: null,
      rootSessionId: null,
      directory: "/work/cwd",
      pid: 4242,
      multiplexer: "rex",
    });
  });

  test("a plugin page shows no session", () => {
    const view = viewOf({ type: "plugin", id: "p", name: "page" }, sessions, origin);
    expect([view.sessionId, view.rootSessionId]).toEqual([null, null]);
  });

  test("a root session is its own root, in its own directory", () => {
    const view = viewOf({ type: "session", sessionID: "ses_root" }, sessions, origin);
    expect([view.sessionId, view.rootSessionId, view.directory]).toEqual([
      "ses_root",
      "ses_root",
      "/work/repo",
    ]);
  });

  test("a subagent session names its root", () => {
    const view = viewOf({ type: "session", sessionID: "ses_child" }, sessions, origin);
    expect([view.sessionId, view.rootSessionId]).toEqual(["ses_child", "ses_root"]);
  });

  test("a session the TUI has not synced yet falls back to the cwd", () => {
    const view = viewOf({ type: "session", sessionID: "ses_unsynced" }, sessions, origin);
    expect(view.directory).toBe("/work/cwd");
  });
});

describe("sameView", () => {
  const view = viewOf({ type: "session", sessionID: "ses_root" }, sessions, origin);

  test("matches the same session in the same directory", () => {
    expect(sameView(view, { ...view })).toBe(true);
  });

  test("differs on session, root or directory", () => {
    expect(sameView(view, { ...view, sessionId: "ses_child" })).toBe(false);
    expect(sameView(view, { ...view, rootSessionId: "ses_other" })).toBe(false);
    expect(sameView(view, { ...view, directory: "/elsewhere" })).toBe(false);
  });
});

type Case = { case: string; value: unknown };

function fixture(path: string): unknown[] {
  const url = new URL(`../../../tests/fixtures/${path}`, import.meta.url);
  return readFileSync(url, "utf8")
    .trim()
    .split("\n")
    .map((record) => JSON.parse(record));
}

const oneOf = (allowed: readonly string[], value: unknown) =>
  typeof value === "string" && allowed.includes(value);
const stringOrNull = (value: unknown) => value === null || typeof value === "string";
const count = (value: unknown) =>
  typeof value === "number" && Number.isInteger(value) && value >= 0;

/** The Focus contract the Rust core enforces, restated for the contract fixtures. Keep in step with `crates/core/src/focus.rs`. */
function isFocus(value: unknown): boolean {
  if (typeof value !== "object" || value === null || Array.isArray(value)) return false;
  const focus = value as Record<string, unknown>;
  return (
    oneOf(["opencode", "claude-code"], focus.agent) &&
    typeof focus.pane === "string" &&
    stringOrNull(focus.sessionId) &&
    stringOrNull(focus.rootSessionId) &&
    (focus.sessionId === null) === (focus.rootSessionId === null) &&
    typeof focus.directory === "string" &&
    focus.directory.startsWith("/") &&
    count(focus.pid) &&
    (focus.pid as number) >= 1 &&
    (focus.pid as number) <= 2 ** 31 - 1 &&
    count(focus.at) &&
    oneOf(["rex", "tmux", "herdr", "none"], focus.multiplexer) &&
    (focus.source === undefined ||
      oneOf(["startup", "resume", "clear", "compact"], focus.source)) &&
    (focus.transcriptPath === undefined || typeof focus.transcriptPath === "string") &&
    (focus.ended === undefined || typeof focus.ended === "boolean")
  );
}

describe("the Focus contract", () => {
  const valid = fixture("contracts/focus-valid.jsonl") as Case[];
  const invalid = fixture("contracts/focus-invalid.jsonl") as Case[];

  for (const { case: name, value } of valid) {
    test(`accepts the valid case: ${name}`, () => expect(isFocus(value)).toBe(true));
  }
  for (const { case: name, value } of invalid) {
    test(`rejects the invalid case: ${name}`, () => expect(isFocus(value)).toBe(false));
  }
  test("accepts the spike's recorded state files", () => {
    for (const value of fixture("opencode/focus-state-files.jsonl")) {
      expect(isFocus(value)).toBe(true);
    }
  });

  test("the reporter's Focus for each route is valid", () => {
    for (const sessionID of ["ses_root", "ses_child", "ses_unsynced"]) {
      const focus: Focus = { ...viewOf({ type: "session", sessionID }, sessions, origin), at };
      expect(isFocus(focus)).toBe(true);
    }
    expect(isFocus({ ...viewOf({ type: "home" }, sessions, origin), at })).toBe(true);
  });

  test("the reporter's Focus for a subagent session is the contract's example", () => {
    const example = valid.find(
      (c) => c.case === "opencode pane in rex with a subagent session open",
    );
    const focus: Focus = {
      ...viewOf({ type: "session", sessionID: "ses_child" }, sessions, origin),
      at,
    };
    expect(focus).toEqual(example?.value as Focus);
  });
});
