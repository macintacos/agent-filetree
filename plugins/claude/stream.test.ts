import { expect, test } from "bun:test";
import {
  callReader,
  endOfTurn,
  type NamedCall,
  type Piece,
  type Report,
  reportCalls,
} from "./stream.ts";

/** The pieces of a call in block `index` whose input streams `size` characters at a time. */
function pieces(index: number, name: string, input: unknown, size: number): Piece[] {
  const json = JSON.stringify(input);
  const inputs = Array.from({ length: Math.ceil(json.length / size) }, (_, n): Piece => {
    return { kind: "input", index, json: json.slice(n * size, (n + 1) * size) };
  });
  return [{ kind: "tool", index, id: `toolu_${index}`, name }, ...inputs];
}

function written(name: string, argument: string, file: string, index = 0): NamedCall {
  return { tool_name: name, tool_use_id: `toolu_${index}`, tool_input: { [argument]: file } };
}

test.each([
  ["Write", { file_path: "/w/a.rs", content: "fn main() {}\n".repeat(50) }, "file_path"],
  ["Edit", { replace_all: false, file_path: "/w/a.rs", old_string: "a" }, "file_path"],
  ["Read", { file_path: "/w/a.rs" }, "file_path"],
  ["NotebookEdit", { notebook_path: "/w/a.rs", new_source: "1" }, "notebook_path"],
])("%s is known once its file is, whatever the pieces", (name, input, argument) => {
  for (const size of [1, 7, 1000]) {
    const all = pieces(0, name, input, size);

    const answers = all.map(callReader());

    const known = answers.findIndex((answer) => answer !== undefined);
    expect(answers.filter(Boolean)).toEqual([written(name, argument, "/w/a.rs")]);
    const seen = all.slice(0, known + 1).map((piece) => (piece.kind === "input" ? piece.json : ""));
    expect(seen.join("").length).toBeLessThan(JSON.stringify(input).indexOf("a.rs") + 5 + size);
  }
});

test("a path with quotes and a path inside the content are read as they are", () => {
  const input = { content: '{"file_path": "/w/no"}', file_path: '/w/a "b"\\é.rs' };

  const answers = pieces(0, "Write", input, 3).map(callReader());

  expect(answers.filter(Boolean)).toEqual([written("Write", "file_path", '/w/a "b"\\é.rs')]);
});

test("calls written at once each keep their own input, and other tools are left alone", () => {
  const [a, b, c] = [
    pieces(1, "Edit", { file_path: "/w/a", old_string: "x" }, 4),
    pieces(2, "Read", { file_path: "/w/b" }, 4),
    pieces(3, "Bash", { command: "cat /w/c", file_path: "/w/c" }, 4),
  ];
  const mixed = a.flatMap((piece, n) => [piece, b[n], c[n]]).filter((piece) => !!piece) as Piece[];

  const answers = [{ kind: "text", index: 0 } as Piece, ...mixed].map(callReader()).filter(Boolean);

  expect(answers).toHaveLength(2);
  expect(answers).toContainEqual(written("Edit", "file_path", "/w/a", 1));
  expect(answers).toContainEqual(written("Read", "file_path", "/w/b", 2));
});

test.each([
  ["an escape JSON lacks", String.raw`"C:\Users\x"`],
  ["a raw newline", '"/w/a\nb"'],
  ["an escaped raw newline", '"/w/a\\\nb"'],
])("a path with %s is given up, whatever comes after it", (_what, path) => {
  const inputs = [`{"file_path": ${path}`, ', "file_path": "/w/b"', "}"];
  const call: Piece[] = [
    { kind: "tool", index: 0, id: "toolu_0", name: "Write" },
    ...inputs.map((json): Piece => ({ kind: "input", index: 0, json })),
  ];

  expect(call.map(callReader()).filter(Boolean)).toEqual([]);
});

/** Two calls and the pieces around them, as one response streams them. */
const RESPONSE: readonly Piece[] = [
  { kind: "engine" },
  { kind: "text" },
  ...pieces(1, "Edit", { file_path: "/w/a", old_string: "x" }, 4),
  ...pieces(2, "Read", { file_path: "/w/b" }, 4),
  { kind: "stop" },
];

const STARTS: Report[] = [
  { hook_event_name: "PreToolUse", ...written("Edit", "file_path", "/w/a", 1) },
  { hook_event_name: "PreToolUse", ...written("Read", "file_path", "/w/b", 2) },
];

/** A response that streams `all`, then returns "whole", or throws `error` when there is one. */
function response(all: readonly Piece[], error?: Error) {
  const log = { isClosed: false };
  const { promise, resolve } = Promise.withResolvers<string>();
  async function* stream() {
    try {
      yield* all;
      if (error) throw error;
      resolve("whole");
    } finally {
      log.isClosed = true;
    }
  }
  return { log, chunks: Object.assign(stream(), { result: promise }) };
}

test("a response passes on unchanged, and each call in it is told of once", async () => {
  const told: Report[] = [];
  const reported = reportCalls(response(RESPONSE).chunks, undefined, (report) => {
    told.push(report);
  });

  const passed: Piece[] = [];
  let step = await reported.next();
  while (!step.done) {
    passed.push(step.value);
    step = await reported.next();
  }

  expect(passed).toHaveLength(RESPONSE.length);
  expect(passed.every((piece, n) => piece === RESPONSE[n])).toBe(true);
  expect(step.value).toBe("whole");
  expect(told).toEqual(STARTS);
});

test("a subagent's calls carry its id", async () => {
  const told: Report[] = [];

  await Array.fromAsync(
    reportCalls(response(RESPONSE).chunks, "agent-1", (report) => told.push(report)),
  );

  expect(told).toEqual(STARTS.map((start) => ({ ...start, agent_id: "agent-1" })));
});

test("a response that fails passes its error on after its pieces", async () => {
  const error = new Error("overloaded");
  const passed: Piece[] = [];
  const read = async () => {
    const { chunks } = response(RESPONSE, error);
    for await (const piece of reportCalls(chunks, undefined, () => {})) passed.push(piece);
  };

  await expect(read()).rejects.toBe(error);
  expect(passed).toEqual([...RESPONSE]);
});

test("a response its reader leaves is closed", async () => {
  const { chunks, log } = response(RESPONSE);

  for await (const _piece of reportCalls(chunks, undefined, () => {})) break;

  expect(log.isClosed).toBe(true);
});

test("a report that fails takes nothing from the response", async () => {
  const fail = () => {
    throw new Error("no companion");
  };

  const passed = await Array.fromAsync(reportCalls(response(RESPONSE).chunks, undefined, fail));

  expect(passed).toEqual([...RESPONSE]);
});

test("a turn without an answer ends the calls still running", () => {
  for (const reason of ["aborted", "refusal", "error"]) {
    expect(endOfTurn({ reason })).toEqual({ hook_event_name: "Stop" });
  }
});

test("a turn's end is left to Claude Code's own hook on an answer, and a subagent's ends no turn", () => {
  expect(endOfTurn({ reason: "answer" })).toBeUndefined();
  expect(endOfTurn({ reason: "aborted", agentId: "agent-1" })).toBeUndefined();
});
