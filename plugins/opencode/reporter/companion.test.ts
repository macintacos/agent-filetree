import { describe, expect, test } from "bun:test";
import {
  type CompanionSplit,
  type CompanionState,
  NEEDS_REX,
  type Options,
  openOnStart,
  parseOptions,
  SPLIT_FAILED,
  splitArgs,
  type Toast,
  toggle,
} from "./companion.ts";

type Reply = { ok: boolean; stdout: string };

const splitReply = (id: string): Reply => ({
  ok: true,
  stdout: JSON.stringify({ block_ids: [id] }),
});

function fakeSplit(
  state: CompanionState,
  replies: Reply[],
  overrides: { pane?: string | undefined; options?: Options } = {},
) {
  const calls: string[][] = [];
  const toasts: Toast[] = [];
  const split: CompanionSplit = {
    pane: "pane" in overrides ? overrides.pane : "block:pane",
    pid: 4242,
    cwd: "/work/cwd",
    options: overrides.options ?? parseOptions({}),
    rex: async (args) => {
      calls.push([...args]);
      return replies.shift() ?? { ok: false, stdout: "" };
    },
    toast: (toast) => toasts.push(toast),
    state,
    setState: (mutation) => mutation(state),
  };
  return { split, calls, toasts };
}

const autoOpen = { ...parseOptions({}), autoOpen: true };

describe("toggle", () => {
  test("opens a split right of the pane, unfocused, and stores its block", async () => {
    const state: CompanionState = {};
    const { split, calls } = fakeSplit(state, [splitReply("block:companion")]);
    await toggle(split);
    expect(calls).toEqual([
      [
        "split",
        "-b",
        "block:pane",
        "--split",
        "right",
        "--ratio",
        "30",
        "--focus=false",
        "--cwd",
        "/work/cwd",
        "--json",
        "--",
        "agent-filetree",
        "--pane",
        "block:pane",
        "--parent-pid",
        "4242",
      ],
    ]);
    expect(state.block).toBe("block:companion");
  });

  test("closes the stored block and forgets it", async () => {
    const state: CompanionState = { block: "block:companion" };
    const { split, calls } = fakeSplit(state, [{ ok: true, stdout: "" }]);
    await toggle(split);
    expect(calls).toEqual([["block", "close", "block:companion"]]);
    expect(state.block).toBeUndefined();
  });

  test("opens a fresh split when the stored block was closed by hand", async () => {
    const state: CompanionState = { block: "block:companion" };
    const { split, calls } = fakeSplit(state, [
      { ok: false, stdout: "" },
      splitReply("block:fresh"),
    ]);
    await toggle(split);
    expect(calls.map((argv) => argv[0])).toEqual(["block", "split"]);
    expect(calls[0]).toEqual(["block", "close", "block:companion"]);
    expect(state.block).toBe("block:fresh");
  });

  test("toasts an error and stores nothing when rex split fails", async () => {
    for (const reply of [
      { ok: false, stdout: "" },
      { ok: true, stdout: "{}" },
    ]) {
      const state: CompanionState = {};
      const { split, toasts } = fakeSplit(state, [reply]);
      await toggle(split);
      expect(toasts).toEqual([{ message: SPLIT_FAILED, variant: "error" }]);
      expect(state.block).toBeUndefined();
    }
  });

  test("toasts that it needs Rex and runs nothing outside Rex", async () => {
    const { split, calls, toasts } = fakeSplit({}, [], { pane: undefined });
    await toggle(split);
    expect(calls).toEqual([]);
    expect(toasts).toEqual([{ message: NEEDS_REX, variant: "warning" }]);
  });
});

describe("openOnStart", () => {
  test("opens once with autoOpen on", async () => {
    const state: CompanionState = {};
    const { split, calls } = fakeSplit(state, [splitReply("block:companion")], {
      options: autoOpen,
    });
    await openOnStart(split);
    await openOnStart(split);
    expect(calls).toHaveLength(1);
    expect(state.block).toBe("block:companion");
  });

  test("does nothing with autoOpen off", async () => {
    const { split, calls, toasts } = fakeSplit({}, []);
    await openOnStart(split);
    expect([calls, toasts]).toEqual([[], []]);
  });

  test("stays silent outside Rex", async () => {
    const { split, calls, toasts } = fakeSplit({}, [], { pane: undefined, options: autoOpen });
    await openOnStart(split);
    expect([calls, toasts]).toEqual([[], []]);
  });

  test("leaves an open block alone", async () => {
    const { split, calls } = fakeSplit({ block: "block:companion" }, [], { options: autoOpen });
    await openOnStart(split);
    expect(calls).toEqual([]);
  });
});

describe("parseOptions", () => {
  test("defaults to autoOpen off, ratio 30 and agent-filetree", () => {
    expect(parseOptions({})).toEqual({ autoOpen: false, ratio: 30, command: "agent-filetree" });
  });

  test("keeps valid options", () => {
    const options = { autoOpen: true, ratio: 45, command: "/opt/bin/agent-filetree" };
    expect(parseOptions(options)).toEqual(options);
    expect(splitArgs("block:p", 1, "/c", options)).toContain("45");
  });

  test("falls back to the default for each invalid option", () => {
    const defaults = parseOptions({});
    for (const raw of [
      { ratio: 0 },
      { ratio: 100 },
      { ratio: 30.5 },
      { ratio: "30" },
      { autoOpen: "yes" },
      { command: "" },
      { command: "  " },
    ]) {
      expect(parseOptions(raw)).toEqual(defaults);
    }
  });
});
