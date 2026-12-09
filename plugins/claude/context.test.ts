import { describe, expect, test } from "bun:test";
import { contextFile, contextSection } from "./context.ts";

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

describe("contextFile", () => {
  test("names the session's file under the claude folder", () => {
    expect(contextFile("/s/agent-filetree", "abc-1_2")).toBe(
      "/s/agent-filetree/claude/abc-1_2.context",
    );
  });

  test("refuses an id that is not a plain id", () => {
    expect(contextFile("/s", "../x")).toBeUndefined();
    expect(contextFile("/s", "")).toBeUndefined();
  });
});
