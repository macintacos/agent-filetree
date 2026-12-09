import type { EngineInterface, Register } from "claude-code";
import { channelPaths, stateDir } from "../channel.ts";
import { type Change, endsFocus, focusOf, loadSource } from "../focus.ts";

export const register: Register = (on) => {
  on("session.start", async ($, e, next) => {
    const result = await next(e);
    await publish($, await $.session.id(), { source: "startup" });
    return result;
  });

  on("session.load", async ($, e, next) => {
    const result = await next(e);
    if (result.id !== undefined) await publish($, result.id, { source: loadSource(e) });
    return result;
  });

  on("session.end", async ($, e, next) => {
    if (endsFocus(e.reason)) await publish($, e.sessionId, { ended: true });
    return next(e);
  });
};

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

/** Runs `argv`, throwing when it exits non-zero. */
async function runOrThrow($: EngineInterface, argv: readonly string[]): Promise<void> {
  const { exitCode, stderr } = await $.process.run(argv);
  if (exitCode !== 0) throw new Error(`${argv.join(" ")} exited ${exitCode}: ${stderr.trim()}`);
}
