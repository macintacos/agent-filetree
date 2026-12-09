import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { stateDir } from "./channel.ts";
import { contextFile, contextSection } from "./context.ts";

type ContextVector =
  | { stateHome: string; session: string; path: string; bytes: string; text: string }
  | { stateHome: string; session: string; path: null };

const alive = async () => true;
const unreachable = async (): Promise<boolean> => {
  throw new Error("isAlive must not be called");
};

describe("contextSection", () => {
  test("gives the text after the pid line while the pid is alive", async () => {
    expect(await contextSection('42\nPicked:\n- "a.rs"', alive)).toEqual({
      id: "agent-filetree:context",
      text: 'Picked:\n- "a.rs"',
      scope: "session",
    });
  });

  test("gives nothing with no file", async () => {
    expect(await contextSection(undefined, unreachable)).toBeUndefined();
  });

  test("gives nothing when the pid has exited", async () => {
    expect(await contextSection("42\nPicked", async () => false)).toBeUndefined();
  });

  test("gives nothing for a malformed pid line without checking the pid", async () => {
    expect(await contextSection("x42\nPicked", unreachable)).toBeUndefined();
    expect(await contextSection("42", unreachable)).toBeUndefined();
  });

  test("gives nothing for empty text without checking the pid", async () => {
    expect(await contextSection("42\n", unreachable)).toBeUndefined();
  });
});

describe("the context-file contract", () => {
  test("matches the shared context-file vectors", async () => {
    const url = new URL("../../tests/fixtures/contracts/context-files.jsonl", import.meta.url);
    const vectors = readFileSync(url, "utf8")
      .trim()
      .split("\n")
      .map((record) => JSON.parse(record) as ContextVector);
    for (const vector of vectors) {
      expect(contextFile(stateDir(vector.stateHome, ""), vector.session)).toBe(
        vector.path ?? undefined,
      );
      if (vector.path !== null) {
        expect((await contextSection(vector.bytes, alive))?.text).toBe(vector.text);
      }
    }
  });
});

describe("contextFile", () => {
  test("refuses an id that is not a plain id", () => {
    expect(contextFile("/s", "../x")).toBeUndefined();
    expect(contextFile("/s", "")).toBeUndefined();
  });
});
