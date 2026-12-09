import { describe, expect, test } from "bun:test";
import {
  type CompanionSplit,
  type CompanionState,
  commandMissing,
  NEEDS_REX,
  type Options,
  type Origin,
  openOnStart,
  originOf,
  type ProcessRun,
  parseOptions,
  type RexResult,
  rexFrom,
  splitFailed,
  toggle,
  whichFrom,
} from "./companion.ts";

const origin: Origin = { pane: "block:pane", pid: 4242, cwd: "/work/cwd" };

const splitReply = (id: string): RexResult => ({
  ok: true,
  stdout: JSON.stringify({ block_ids: [id] }),
});

function fakeSplit(
  replies: RexResult[],
  overrides: Partial<Pick<CompanionSplit, "origin" | "options" | "which">> = {},
) {
  const calls: string[][] = [];
  const toasts: string[] = [];
  const split: CompanionSplit = {
    origin,
    options: parseOptions({}),
    which: async (command) => `/resolved/${command}`,
    ...overrides,
    rex: async (args) => {
      calls.push([...args]);
      const reply = replies.shift();
      if (!reply) throw new Error(`unexpected rex call: ${args.join(" ")}`);
      return reply;
    },
    toast: (message) => toasts.push(message),
  };
  return { split, calls, toasts };
}

const autoOpen: Options = parseOptions({ autoOpen: true });

describe("toggle", () => {
  test("opens a focused split at 35% when none is open", async () => {
    const { split, calls } = fakeSplit([splitReply("block:companion")]);
    const { state } = await toggle(split, {});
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
    const { split, calls } = fakeSplit([splitReply("b")], {
      options: parseOptions({ ratio: 45, command: "/opt/bin/agent-filetree" }),
      which: async (command) => command,
    });
    await toggle(split, {});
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
    const before: CompanionState = { block: "block:companion" };
    const { split, calls } = fakeSplit([{ ok: true, stdout: "" }]);
    const { state, answer } = await toggle(split, before);
    expect(calls).toEqual([["block", "focus", "block:companion"]]);
    expect(state).toEqual(before);
    expect(answer).toBeUndefined();
  });

  test("opens a fresh focused split when the stored block was closed by hand", async () => {
    const { split, calls } = fakeSplit([
      { ok: false, detail: "no such block" },
      splitReply("block:fresh"),
    ]);
    const { state } = await toggle(split, { block: "block:companion" });
    expect(calls.map((argv) => argv[0])).toEqual(["block", "split"]);
    expect(calls[0]).toEqual(["block", "focus", "block:companion"]);
    expect(calls[1]).not.toContain("--focus=false");
    expect(state.block).toBe("block:fresh");
  });

  test("drops a gone block and keeps autoOpened when reopening fails", async () => {
    const { split, toasts } = fakeSplit([
      { ok: false, detail: "no such block" },
      { ok: false, detail: "boom" },
    ]);
    const { state } = await toggle(split, { block: "block:gone", autoOpened: true });
    expect(state).toEqual({ autoOpened: true });
    expect(toasts).toEqual([splitFailed("boom")]);
  });

  test("toasts why rex split failed and keeps no block", async () => {
    const noBlockId = splitFailed("rex split printed no block id");
    for (const [reply, message] of [
      [{ ok: false, detail: "spawn rex ENOENT" }, splitFailed("spawn rex ENOENT")],
      [{ ok: true, stdout: "{}" }, noBlockId],
      [{ ok: true, stdout: "" }, noBlockId],
      [{ ok: true, stdout: '{"block_ids":[]}' }, noBlockId],
    ] as const) {
      const { split, calls, toasts } = fakeSplit([reply]);
      const { state } = await toggle(split, {});
      expect(calls).toHaveLength(1);
      expect(toasts).toEqual([message]);
      expect(state.block).toBeUndefined();
    }
  });

  test("toasts the missing command and runs no rex", async () => {
    const { split, calls, toasts } = fakeSplit([], { which: async () => undefined });
    const { state } = await toggle(split, {});
    expect(calls).toEqual([]);
    expect(toasts).toEqual([commandMissing("agent-filetree")]);
    expect(state.block).toBeUndefined();
  });

  test("answers that it needs Rex and runs nothing outside Rex", async () => {
    const { split, calls, toasts } = fakeSplit([], { origin: undefined });
    const { answer } = await toggle(split, {});
    expect(answer).toBe(NEEDS_REX);
    expect([calls, toasts]).toEqual([[], []]);
  });
});

describe("openOnStart", () => {
  test("opens once with autoOpen on, unfocused at 35%", async () => {
    const { split, calls } = fakeSplit([splitReply("block:companion")], { options: autoOpen });
    const state = await openOnStart(split, {});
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
    expect(state).toEqual({ block: "block:companion", autoOpened: true });
    await openOnStart(split, { ...state, block: undefined });
    expect(calls).toHaveLength(1);
  });

  test("does nothing with autoOpen off", async () => {
    const { split, calls, toasts } = fakeSplit([]);
    expect(await openOnStart(split, {})).toEqual({});
    expect([calls, toasts]).toEqual([[], []]);
  });

  test("stays silent outside Rex", async () => {
    const { split, calls, toasts } = fakeSplit([], { origin: undefined, options: autoOpen });
    expect(await openOnStart(split, {})).toEqual({});
    expect([calls, toasts]).toEqual([[], []]);
  });

  test("leaves an open block alone but marks autoOpen as fired", async () => {
    const { split, calls } = fakeSplit([], { options: autoOpen });
    const state = await openOnStart(split, { block: "block:companion" });
    expect(calls).toEqual([]);
    expect(state).toEqual({ block: "block:companion", autoOpened: true });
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

describe("originOf", () => {
  test("gives the origin for a pane and a valid pid", () => {
    expect(originOf("block:pane", "4242", "/work/cwd")).toEqual(origin);
  });

  test("gives undefined without a pane or a valid pid", () => {
    expect(originOf(undefined, "4242", "/work/cwd")).toBeUndefined();
    expect(originOf("", "4242", "/work/cwd")).toBeUndefined();
    for (const pid of [undefined, "0", "abc"]) {
      expect(originOf("block:pane", pid, "/work/cwd")).toBeUndefined();
    }
  });
});

const runReturning =
  (exitCode: number, stdout: string, stderr: string, seen: string[][] = []): ProcessRun =>
  async (argv) => {
    seen.push([...argv]);
    return { exitCode, stdout, stderr };
  };

const rejecting: ProcessRun = async () => {
  throw new Error("spawn failed");
};

describe("rexFrom", () => {
  test("gives stdout on exit 0 and runs rex with the args", async () => {
    const seen: string[][] = [];
    const rex = rexFrom(runReturning(0, "out", "", seen));
    expect(await rex(["block", "focus", "b"])).toEqual({ ok: true, stdout: "out" });
    expect(seen).toEqual([["rex", "block", "focus", "b"]]);
  });

  test("gives stderr's first non-blank line on a failed exit", async () => {
    const rex = rexFrom(runReturning(1, "", "\n  \nno such block\nmore\n"));
    expect(await rex(["x"])).toEqual({ ok: false, detail: "no such block" });
  });

  test("names the exit code when stderr is blank", async () => {
    const rex = rexFrom(runReturning(1, "", " \n"));
    expect(await rex(["x"])).toEqual({ ok: false, detail: "rex exited 1" });
  });

  test("gives the error's message when rex can't run", async () => {
    expect(await rexFrom(rejecting)(["x"])).toEqual({ ok: false, detail: "spawn failed" });
  });
});

describe("whichFrom", () => {
  test("gives the trimmed path on exit 0", async () => {
    const seen: string[][] = [];
    const which = whichFrom(runReturning(0, "/bin/agent-filetree\n", "", seen));
    expect(await which("agent-filetree")).toBe("/bin/agent-filetree");
    expect(seen).toEqual([["which", "agent-filetree"]]);
  });

  test("gives undefined when the command isn't found", async () => {
    expect(await whichFrom(runReturning(1, "", ""))("x")).toBeUndefined();
    expect(await whichFrom(runReturning(0, " \n", ""))("x")).toBeUndefined();
    expect(await whichFrom(rejecting)("x")).toBeUndefined();
  });
});
