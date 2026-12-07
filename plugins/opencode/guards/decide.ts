import { join, relative, resolve } from "node:path";
import type { GuardList } from "./guard-file.ts";
import { covers, realpathDeep, shellWords } from "./paths.ts";

export type Evaluation = {
  readonly action: string;
  readonly resources: readonly string[];
  readonly effect: "allow" | "deny" | "ask";
};
export type Scope = {
  readonly directory: string;
  readonly root: string;
  readonly fold: boolean;
  readonly guardDir: string;
  readonly home: string;
};
export type Decision = { readonly effect: "deny" | "ask"; readonly message: string };

const GUARD_DIR_SHELL = "agent-filetree: this command names agent-filetree's guard directory";

/** Denies edits under a guard or the guard directory, asks before shell commands naming one, and otherwise makes no decision. */
export function decide(
  evaluation: Evaluation,
  scope: Scope,
  guards: GuardList,
): Decision | undefined {
  if (evaluation.effect === "deny") return undefined;
  if (evaluation.action === "edit")
    return firstHit(evaluation.resources, (r) => decideEdit(r, scope, guards));
  if (evaluation.action === "shell")
    return firstHit(evaluation.resources, (c) => decideShell(c, scope, guards));
  return undefined;
}

function firstHit<T>(
  items: readonly T[],
  check: (item: T) => Decision | undefined,
): Decision | undefined {
  for (const item of items) {
    const decision = check(item);
    if (decision) return decision;
  }
  return undefined;
}

function decideEdit(resource: string, scope: Scope, guards: GuardList): Decision | undefined {
  const real = realpathDeep(resolve(scope.directory, resource));
  if (covers(scope.guardDir, real, true)) {
    return {
      effect: "deny",
      message: `agent-filetree: ${real} is in agent-filetree's guard directory; only the user may change it`,
    };
  }

  if (!covers(scope.root, real, scope.fold)) return undefined;
  const rel = relative(scope.root, real);
  if ("invalid" in guards) {
    return {
      effect: "ask",
      message: `agent-filetree: the guard file is invalid (${guards.invalid}); ask the user before changing ${rel}`,
    };
  }
  return guardedBy(real, scope, guards)
    ? {
        effect: "deny",
        message: `agent-filetree: ${rel} is guarded; ask the user before changing it`,
      }
    : undefined;
}

function decideShell(subcommand: string, scope: Scope, guards: GuardList): Decision | undefined {
  // Catches `$XDG_STATE_HOME/…` and `"$HOME"/…` spellings that word resolution cannot expand.
  const text = subcommand.replace(/["'\\]/g, "").replace(/\/(\.?\/)+/g, "/");
  if (/agent-filetree\/guards/i.test(text)) return { effect: "ask", message: GUARD_DIR_SHELL };

  return firstHit(shellWords(subcommand), (word) => {
    const path = word.startsWith("~/") ? join(scope.home, word.slice(2)) : word;
    const real = realpathDeep(resolve(scope.directory, path));
    if (covers(scope.guardDir, real, true)) return { effect: "ask", message: GUARD_DIR_SHELL };
    if (!("paths" in guards) || !guardedBy(real, scope, guards)) return undefined;
    return {
      effect: "ask",
      message: `agent-filetree: ${relative(scope.root, real)} is guarded, and this command names it`,
    };
  });
}

function guardedBy(
  real: string,
  scope: Scope,
  guards: { readonly paths: readonly string[] },
): boolean {
  return guards.paths.some((g) => covers(join(scope.root, g), real, scope.fold));
}
