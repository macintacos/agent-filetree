import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

type Hook = { command: string; async?: boolean; onFailure?: string };

type HooksFile = {
  hooks: Record<string, { hooks: Hook[] }[]>;
};

const { hooks } = JSON.parse(
  readFileSync(new URL("./hooks/hooks.json", import.meta.url), "utf8"),
) as HooksFile;

const registered = Object.entries(hooks).flatMap(([event, matchers]) =>
  matchers.flatMap((matcher) => matcher.hooks.map((hook): [string, Hook] => [event, hook])),
);

let scratch: string;

beforeAll(() => {
  scratch = mkdtempSync(join(tmpdir(), "agent-filetree-hooks-"));
});

afterAll(() => {
  rmSync(scratch, { recursive: true, force: true });
});

/** Writes an `agent-filetree` into a new folder, which prints `<folder>: <its arguments>`. */
function stub(folder: string, exitCode: number): { dir: string; program: string } {
  const dir = join(scratch, folder);
  const program = join(dir, "agent-filetree");
  mkdirSync(dir, { recursive: true });
  writeFileSync(program, `#!/bin/sh\necho "${folder}: $*"\nexit ${exitCode}\n`, { mode: 0o755 });
  return { dir, program };
}

/** Runs a hook's command as Claude Code does, with `dir` first on PATH. */
function runHook(command: string, dir: string, options: Record<string, string>) {
  const { exitCode, stdout } = Bun.spawnSync(["sh", "-c", command], {
    env: { PATH: `${dir}:/usr/bin:/bin`, ...options },
  });
  return { exitCode, stdout: stdout.toString() };
}

describe.each(registered)("the %s hook", (_event, { command, async, onFailure }) => {
  test("never holds up or blocks Claude Code", () => {
    expect({ async, onFailure }).toEqual({ async: true, onFailure: undefined });
  });

  test("runs the program at the command option's absolute path", () => {
    const broken = stub("broken", 1);
    const chosen = stub("chosen program", 0);

    expect(runHook(command, broken.dir, { CLAUDE_PLUGIN_OPTION_COMMAND: chosen.program })).toEqual({
      exitCode: 0,
      stdout: "chosen program: hook\n",
    });
  });

  test.each([
    ["unset", {}],
    ["empty", { CLAUDE_PLUGIN_OPTION_COMMAND: "" }],
  ])("runs agent-filetree from PATH when the command option is %s", (_state, options) => {
    const onPath = stub("on path", 0);

    expect(runHook(command, onPath.dir, options)).toEqual({
      exitCode: 0,
      stdout: "on path: hook\n",
    });
  });
});
