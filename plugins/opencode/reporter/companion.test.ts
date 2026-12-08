import { describe, expect, test } from "bun:test";
import {
  type CompanionSplit,
  type CompanionState,
  commandMissing,
  NEEDS_REX,
  type Options,
  openOnStart,
  parseOptions,
  type RexResult,
  splitFailed,
  type Toast,
  toggle,
} from "./companion.ts";
import type { Origin } from "./focus.ts";

const origin: Origin = { pane: "block:pane", pid: 4242, cwd: "/work/cwd" };

const splitReply = (id: string): RexResult => ({
  ok: true,
  stdout: JSON.stringify({ block_ids: [id] }),
});

function fakeSplit(
  state: CompanionState,
  replies: RexResult[],
  overrides: Partial<Pick<CompanionSplit, "origin" | "options" | "which">> = {},
) {
  const calls: string[][] = [];
  const toasts: Toast[] = [];
  const split: CompanionSplit = {
    origin,
    options: parseOptions({}),
    which: (command) => `/resolved/${command}`,
    ...overrides,
    rex: async (args) => {
      calls.push([...args]);
      const reply = replies.shift();
      if (!reply) throw new Error(`unexpected rex call: ${args.join(" ")}`);
      return reply;
    },
    toast: (toast) => toasts.push(toast),
    state,
    setState: (mutation) => mutation(state),
  };
  return { split, calls, toasts };
}

const autoOpen: Options = parseOptions({ autoOpen: true });

describe("toggle", () => {
  test("opens a focused split at 35% when none is open", async () => {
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
        "35",
        "--cwd",
        "/work/cwd",
        "--json",
        "--",
        "/resolved/agent-filetree",
        "--pane",
        "block:pane",
        "--parent-pid",
        "4242",
      ],
    ]);
    expect(state.block).toBe("block:companion");
  });

  test("splits with the configured ratio and command", async () => {
    const { split, calls } = fakeSplit({}, [splitReply("b")], {
      options: parseOptions({ ratio: 45, command: "/opt/bin/agent-filetree" }),
      which: (command) => command,
    });
    await toggle(split);
    expect(calls).toEqual([
      [
        "split",
        "-b",
        "block:pane",
        "--split",
        "right",
        "--ratio",
        "45",
        "--cwd",
        "/work/cwd",
        "--json",
        "--",
        "/opt/bin/agent-filetree",
        "--pane",
        "block:pane",
        "--parent-pid",
        "4242",
      ],
    ]);
  });

  test("focuses the stored block while it is open", async () => {
    const state: CompanionState = { block: "block:companion" };
    const { split, calls } = fakeSplit(state, [{ ok: true, stdout: "" }]);
    await toggle(split);
    expect(calls).toEqual([["block", "focus", "block:companion"]]);
    expect(state.block).toBe("block:companion");
  });

  test("opens a fresh split when the stored block was closed by hand", async () => {
    const state: CompanionState = { block: "block:companion" };
    const { split, calls } = fakeSplit(state, [
      { ok: false, detail: "no such block" },
      splitReply("block:fresh"),
    ]);
    await toggle(split);
    expect(calls.map((argv) => argv[0])).toEqual(["block", "split"]);
    expect(calls[0]).toEqual(["block", "focus", "block:companion"]);
    expect(calls[1]).not.toContain("--focus=false");
    expect(state.block).toBe("block:fresh");
  });

  test("toasts why rex split failed and stores nothing", async () => {
    const noBlockId = splitFailed("rex split printed no block id");
    for (const [reply, message] of [
      [{ ok: false, detail: "spawn rex ENOENT" }, splitFailed("spawn rex ENOENT")],
      [{ ok: true, stdout: "{}" }, noBlockId],
      [{ ok: true, stdout: "" }, noBlockId],
      [{ ok: true, stdout: '{"block_ids":[]}' }, noBlockId],
    ] as const) {
      const state: CompanionState = {};
      const { split, calls, toasts } = fakeSplit(state, [reply]);
      await toggle(split);
      expect(calls).toHaveLength(1);
      expect(toasts).toEqual([{ message, variant: "error" }]);
      expect(state.block).toBeUndefined();
    }
  });

  test("toasts the missing command and runs no rex", async () => {
    const state: CompanionState = {};
    const { split, calls, toasts } = fakeSplit(state, [], { which: () => null });
    await toggle(split);
    expect(calls).toEqual([]);
    expect(toasts).toEqual([{ message: commandMissing("agent-filetree"), variant: "error" }]);
    expect(state.block).toBeUndefined();
  });

  test("toasts that it needs Rex and runs nothing outside Rex", async () => {
    const { split, calls, toasts } = fakeSplit({}, [], { origin: undefined });
    await toggle(split);
    expect(calls).toEqual([]);
    expect(toasts).toEqual([{ message: NEEDS_REX, variant: "warning" }]);
  });
});

describe("openOnStart", () => {
  test("opens once with autoOpen on, unfocused at 35%", async () => {
    const state: CompanionState = {};
    const { split, calls } = fakeSplit(state, [splitReply("block:companion")], {
      options: autoOpen,
    });
    await openOnStart(split);
    expect(calls).toEqual([
      [
        "split",
        "-b",
        "block:pane",
        "--split",
        "right",
        "--ratio",
        "35",
        "--focus=false",
        "--cwd",
        "/work/cwd",
        "--json",
        "--",
        "/resolved/agent-filetree",
        "--pane",
        "block:pane",
        "--parent-pid",
        "4242",
      ],
    ]);
    expect(state.block).toBe("block:companion");
    state.block = undefined;
    await openOnStart(split);
    expect(calls).toHaveLength(1);
  });

  test("does nothing with autoOpen off", async () => {
    const { split, calls, toasts } = fakeSplit({}, []);
    await openOnStart(split);
    expect([calls, toasts]).toEqual([[], []]);
  });

  test("stays silent outside Rex", async () => {
    const { split, calls, toasts } = fakeSplit({}, [], { origin: undefined, options: autoOpen });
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
  test("defaults to autoOpen off, ratio 35 and agent-filetree", () => {
    expect(parseOptions({})).toEqual({ autoOpen: false, ratio: 35, command: "agent-filetree" });
  });

  test("keeps valid options", () => {
    const options = { autoOpen: true, ratio: 45, command: "/opt/bin/agent-filetree" };
    expect(parseOptions(options)).toEqual(options);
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
