import { homedir } from "node:os";
import type { Plugin } from "@opencode/plugin";
import { decide } from "./decide.ts";
import { guardDir, guardFile, guardReader } from "./guard-file.ts";
import { realpathDeep, volumeCase, worktreeRoot } from "./paths.ts";

export default {
  id: "agent-filetree-guards",
  async setup(ctx) {
    const home = homedir();
    const directory = ctx.location.directory;
    const root = worktreeRoot(directory, process.env);
    const dir = guardDir(process.env.XDG_STATE_HOME, home);
    const scope = {
      directory,
      root,
      pathCase: volumeCase(root),
      guardDir: realpathDeep(dir),
      home,
    };
    const guards = guardReader(guardFile(dir, root));

    await ctx.permission.hook("evaluate", (evaluation) => {
      const decision = decide(evaluation, scope, guards());
      if (decision) {
        evaluation.effect = decision.effect;
        evaluation.message = decision.message;
      }
    });
  },
} satisfies Plugin.Plugin;
