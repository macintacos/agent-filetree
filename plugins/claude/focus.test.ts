import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { endsFocus, type Focus, focusOf, loadSource, type Seen } from "./focus.ts";

type Example = { case: string; value: Focus };

const examples = readFileSync(
  new URL("../../tests/fixtures/contracts/focus-valid.jsonl", import.meta.url),
  "utf8",
)
  .trim()
  .split("\n")
  .map((record) => JSON.parse(record) as Example)
  .filter((example) => example.case.startsWith("claude-code in rex"));

function seenOf(focus: Focus): Seen {
  return {
    pane: focus.pane,
    claudePid: String(focus.pid),
    sessionId: focus.sessionId,
    directory: focus.directory,
    at: focus.at,
  };
}

const seen: Seen = {
  pane: "block:1",
  claudePid: "4245",
  sessionId: "s",
  directory: "/work/repo",
  at: 1,
};

describe("focusOf", () => {
  test("builds the contract's Claude Code examples", () => {
    expect(examples.length).toBeGreaterThan(0);
    for (const { value } of examples) {
      const change = "ended" in value ? { ended: true as const } : { source: value.source };
      expect(focusOf(seenOf(value), change)).toEqual(value);
    }
  });

  test("makes no Focus from a pid outside 1..2^31-1", () => {
    for (const claudePid of [undefined, "0", "x", "2147483648"]) {
      expect(focusOf({ ...seen, claudePid }, { source: "startup" })).toBeUndefined();
    }
  });

  test("makes no Focus from an empty pane or session id", () => {
    expect(focusOf({ ...seen, pane: "" }, { source: "startup" })).toBeUndefined();
    expect(focusOf({ ...seen, sessionId: "" }, { source: "startup" })).toBeUndefined();
  });

  test("makes no Focus from a relative directory", () => {
    expect(focusOf({ ...seen, directory: "work/repo" }, { source: "startup" })).toBeUndefined();
  });
});

describe("loadSource", () => {
  test("is clear for a new, empty session", () => {
    expect(loadSource({})).toBe("clear");
    expect(loadSource({ messages: [] })).toBe("clear");
  });

  test("is resume for a saved session, a branch or a rewind", () => {
    expect(loadSource({ messages: ["m"] })).toBe("resume");
    expect(loadSource({ id: "s" })).toBe("resume");
    expect(loadSource({ id: "s", messages: ["m"] })).toBe("resume");
  });
});

describe("endsFocus", () => {
  test("is false for clear, after which a new session follows", () => {
    expect(endsFocus("clear")).toBe(false);
  });

  test("is true for every other reason", () => {
    for (const reason of ["prompt_input_exit", "resume", "other", "logout", "unload"]) {
      expect(endsFocus(reason)).toBe(true);
    }
  });
});
