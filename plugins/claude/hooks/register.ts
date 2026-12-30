import type { EngineInterface, Register } from "claude-code";
import { channelPaths, stateDir } from "../channel.ts";
import {
  type CompanionSplit,
  type CompanionState,
  type Options,
  openOnStart,
  originOf,
  parseOptions,
  rexFrom,
  toggle,
  whichFrom,
} from "../companion.ts";
import { contextFile, contextSection, type Section } from "../context.ts";
import { type Change, endsFocus, focusOf, loadSource } from "../focus.ts";
import { endOfTurn, type Report, reportCalls } from "../stream.ts";

// keep in sync with PluginState in ../types/index.d.ts
const COMPANION = { plugin: "agent-filetree", key: "companion" } as const;

export const register: Register = (on, options) => {
  const companionOptions = parseOptions(options);

  on("session.start", async ($, e, next) => {
    const result = await next(e);
    await publish($, await $.session.id(), { source: "startup" });
    await registerFiletree($);
    await autoOpenCompanion($, {
      ...companionOptions,
      autoOpen: companionOptions.autoOpen && e.isInteractive,
    });
    return result;
  });

  on("session.load", async ($, e, next) => {
    const companion = await companionState($).catch((error: unknown) => {
      $.ui.log(`agent-filetree: reading the file tree's state failed: ${String(error)}`, {
        to: "debug",
      });
      return undefined;
    });

    const result = await next(e);
    if (result.id !== undefined) {
      await keepCompanion($, companion);
      await publish($, result.id, { source: loadSource(e) });
    }
    return result;
  });

  on("session.end", async ($, e, next) => {
    if (endsFocus(e.reason)) await publish($, e.sessionId, { ended: true });
    return next(e);
  });

  on("prompt.compose", async ($, e, next) => {
    const result = await next(e);
    const section = await readContext($);
    return section ? { ...result, sections: [...result.sections, section] } : result;
  });

  // One after another, so that a turn's end never comes before the start of a call in it.
  let reportsSent = Promise.resolve();

  on("turn.step", async function* ($, e, next) {
    return yield* reportCalls(next(e), e.agentId, (call) => {
      reportsSent = reportsSent.then(() => tellOf($, companionOptions.command, call));
    });
  });

  on("turn.complete", async ($, e, next) => {
    const end = endOfTurn(e);
    if (end) reportsSent = reportsSent.then(() => tellOf($, companionOptions.command, end));
    return next(e);
  });

  on("command.run", { command: "filetree" }, async ($) => {
    const { state, answer } = await toggle(
      await companionSplit($, companionOptions),
      await companionState($),
    );
    await $.state.set(COMPANION, state);
    return answer === undefined ? {} : { text: answer, isTextDisplayOnly: true };
  });
};

/**
 * Runs the companion's hook with what Claude Code's own hooks tell late or never: a call still
 * being written, seconds before it is whole for a long file, or a turn that ends without an
 * answer. Never throws.
 */
async function tellOf($: EngineInterface, command: string, report: Report): Promise<void> {
  try {
    const place = { session_id: await $.session.id(), cwd: await $.session.cwd() };
    await runOrThrow($, [command, "hook"], {
      env: await $.process.hookEnv(),
      stdin: JSON.stringify({ ...place, ...report }),
    });
  } catch (error) {
    $.ui.log(`agent-filetree: reporting ${report.hook_event_name} failed: ${String(error)}`, {
      to: "debug",
    });
  }
}

/** Registers /filetree; never throws. */
async function registerFiletree($: EngineInterface): Promise<void> {
  try {
    await $.command.register({
      name: "filetree",
      description: "Open or focus the file tree beside this pane",
      immediate: true,
    });
  } catch (error) {
    $.ui.log(`agent-filetree: registering /filetree failed: ${String(error)}`, { to: "debug" });
  }
}

/** With autoOpen on, opens the companion once per process; never throws. */
async function autoOpenCompanion($: EngineInterface, options: Options): Promise<void> {
  try {
    await $.state.set(
      COMPANION,
      await openOnStart(await companionSplit($, options), await companionState($)),
    );
  } catch (error) {
    $.ui.log(`agent-filetree: opening the file tree at start failed: ${String(error)}`, {
      to: "debug",
    });
  }
}

/** Writes the companion's state into the session a swap bound, which starts with none; never throws. */
async function keepCompanion($: EngineInterface, state: CompanionState | undefined): Promise<void> {
  if (state === undefined) return;

  try {
    await $.state.set(COMPANION, state);
  } catch (error) {
    $.ui.log(`agent-filetree: keeping the file tree's state failed: ${String(error)}`, {
      to: "debug",
    });
  }
}

async function companionSplit($: EngineInterface, options: Options): Promise<CompanionSplit> {
  const run = (argv: readonly string[]) => $.process.run(argv);
  return {
    origin: originOf(
      await $.env.get("REX_BLOCK"),
      (await $.process.hookEnv()).CLAUDE_PID,
      await $.session.cwd(),
    ),
    options,
    rex: rexFrom(run),
    which: whichFrom(run),
    toast: (message) => $.ui.toast(message),
  };
}

async function companionState($: EngineInterface): Promise<CompanionState> {
  return (await $.state.get(COMPANION)).value ?? {};
}

/** Writes this pane's Focus to its state file at mode 0600; never throws. */
async function publish($: EngineInterface, sessionId: string, change: Change): Promise<void> {
  try {
    const pane = await $.env.get("REX_BLOCK");
    if (!pane) return;

    const focus = focusOf(
      {
        pane,
        claudePid: (await $.process.hookEnv()).CLAUDE_PID,
        sessionId,
        directory: await $.session.cwd(),
        at: Date.now(),
      },
      change,
    );
    if (!focus) return;

    const dir = stateDir(await $.env.get("XDG_STATE_HOME"), (await $.env.get("HOME")) ?? "");
    const paths = await channelPaths(dir, pane);
    if (!paths) return;

    const tmp = `${paths.stateFile}.tmp`;
    await runOrThrow($, ["mkdir", "-p", "-m", "700", paths.dir]);
    // mkdir's mode applies only to a directory it creates; the companion's logger may have made this one 0755.
    await runOrThrow($, ["chmod", "700", paths.dir]);
    await $.fs.write(tmp, `${JSON.stringify(focus)}\n`);
    await runOrThrow($, ["chmod", "600", tmp]);
    await $.fs.rename(tmp, paths.stateFile);
  } catch (error) {
    $.ui.log(`agent-filetree: writing the pane's Focus failed: ${String(error)}`, { to: "debug" });
  }
}

/**
 * The companion's context for this session as a system-prompt section; undefined when there is
 * none; never throws.
 */
async function readContext($: EngineInterface): Promise<Section | undefined> {
  try {
    const dir = stateDir(await $.env.get("XDG_STATE_HOME"), (await $.env.get("HOME")) ?? "");
    const path = contextFile(dir, await $.session.id());
    if (!path || !(await $.fs.exists(path))) return undefined;

    return await contextSection(
      await $.fs.read(path),
      async (pid) => (await $.process.run(["kill", "-0", String(pid)])).exitCode === 0,
    );
  } catch (error) {
    $.ui.log(`agent-filetree: reading the context file failed: ${String(error)}`, { to: "debug" });
    return undefined;
  }
}

/** Runs `argv`, throwing when it exits non-zero. */
async function runOrThrow(
  $: EngineInterface,
  argv: readonly string[],
  init?: { readonly env: Record<string, string>; readonly stdin: string },
): Promise<void> {
  const { exitCode, stderr } = await $.process.run(argv, init);
  if (exitCode !== 0) throw new Error(`${argv.join(" ")} exited ${exitCode}: ${stderr.trim()}`);
}
