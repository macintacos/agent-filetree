import { homedir } from "node:os";
import type { Plugin } from "@opencode/plugin";
import { decide } from "./decide.ts";
import { guardDir, guardFile, guardReader } from "./guard-file.ts";
import { caseInsensitive, realpathDeep, worktreeRoot } from "./paths.ts";

export default {
  id: "agent-filetree-guards",
  async setup(ctx) {
    const home = homedir();
    const directory = ctx.location.directory;
    const root = worktreeRoot(directory);
    const dir = guardDir(process.env.XDG_STATE_HOME, home);
    const scope = {
      directory,
      root,
      fold: caseInsensitive(root),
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
