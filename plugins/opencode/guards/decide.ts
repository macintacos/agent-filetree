import { dirname, join, relative, resolve } from "node:path";
import { GUARD_SUBDIR, type GuardList } from "./guard-file.ts";
import { covers, type PathCase, type RealPath, realpathDeep, shellWords } from "./paths.ts";

/** The part of OpenCode's permission evaluation that decide reads; the evaluate hook's argument satisfies it. */
export type Evaluation = {
  readonly action: string;
  readonly resources: readonly string[];
  readonly effect: "allow" | "deny" | "ask";
};
/** Fixed per plugin instance. pathCase is root's volume's; directory is the session's, which relative resources resolve against. */
export type Scope = {
  readonly directory: string;
  readonly root: RealPath;
  readonly pathCase: PathCase;
  readonly guardDir: RealPath;
  readonly home: string;
};
/** The effect to set and the message the model sees. */
export type Decision = { readonly effect: "deny" | "ask"; readonly message: string };

const GUARD_DIR_SHELL =
  "agent-filetree: this command names agent-filetree's guard directory or the directory holding it";

/** Denies edits under a guard or the guard directory and asks before shell commands naming one. While the guard file is invalid, edits in the worktree ask instead. An evaluation already at deny, and every other action, gets no decision. */
export function decide(
  evaluation: Evaluation,
  scope: Scope,
  guards: GuardList,
): Decision | undefined {
  // never weaken a deny from the user's config, nor replace its message
  if (evaluation.effect === "deny") return undefined;

  switch (evaluation.action) {
    case "edit":
      return evaluation.resources
        .values()
        .map((resource) => decideEdit(resource, scope, guards))
        .find((d) => d !== undefined);
    case "shell":
      return evaluation.resources
        .values()
        .map((subcommand) => decideShell(subcommand, scope, guards))
        .find((d) => d !== undefined);
    default:
      return undefined;
  }
}

function decideEdit(resource: string, scope: Scope, guards: GuardList): Decision | undefined {
  const real = realpathDeep(resolve(scope.directory, resource));
  if (inGuardDir(real, scope)) {
    return {
      effect: "deny",
      message: `agent-filetree: ${real} is in agent-filetree's guard directory; only the user may change it`,
    };
  }

  if ("invalid" in guards) {
    if (!covers(scope.root, real, scope.pathCase)) return undefined;
    return {
      effect: "ask",
      message: `agent-filetree: the guard file is invalid (${guards.invalid}); ask the user before changing ${shown(real, scope)}`,
    };
  }

  if (!guardedBy(real, scope, guards)) return undefined;
  return {
    effect: "deny",
    message: `agent-filetree: ${shown(real, scope)} is guarded; ask the user before changing it`,
  };
}

function decideShell(subcommand: string, scope: Scope, guards: GuardList): Decision | undefined {
  // Catches `$XDG_STATE_HOME/…` and `"$HOME"/…` spellings that word resolution cannot expand.
  const unquoted = subcommand.replace(/["'\\]/g, "").replace(/\/(\.?\/)+/g, "/");
  if (unquoted.toLowerCase().includes(GUARD_SUBDIR))
    return { effect: "ask", message: GUARD_DIR_SHELL };

  return shellWords(subcommand)
    .values()
    .map((word) => decideShellWord(word, scope, guards))
    .find((d) => d !== undefined);
}

function decideShellWord(word: string, scope: Scope, guards: GuardList): Decision | undefined {
  const path = word.startsWith("~/") ? join(scope.home, word.slice(2)) : word;
  const real = realpathDeep(resolve(scope.directory, path));
  if (inGuardState(real, scope)) return { effect: "ask", message: GUARD_DIR_SHELL };

  // ponytail: a directory holding a guard is not a hit, since `.` holds every guard; ask on ancestors too if that matters.
  if ("invalid" in guards || !guardedBy(real, scope, guards)) return undefined;
  return {
    effect: "ask",
    message: `agent-filetree: ${shown(real, scope)} is guarded, and this command names it`,
  };
}

/** Whether `real` is in the guard directory. Always folds case: the directory can sit on another volume than the root, and over-folding only over-protects. */
function inGuardDir(real: RealPath, scope: Scope): boolean {
  return covers(scope.guardDir, real, "insensitive");
}

/** Whether `real` is in the directory holding the guard directory, which removing takes every guard file with it. Folds case as inGuardDir does. */
function inGuardState(real: RealPath, scope: Scope): boolean {
  return covers(dirname(scope.guardDir), real, "insensitive");
}

function guardedBy(
  real: RealPath,
  scope: Scope,
  guards: { readonly paths: readonly string[] },
): boolean {
  return guards.paths.some((guard) =>
    covers(realpathDeep(join(scope.root, guard)), real, scope.pathCase),
  );
}

/** `real` relative to the worktree when inside it, else absolute. */
function shown(real: RealPath, scope: Scope): string {
  return covers(scope.root, real, scope.pathCase) ? relative(scope.root, real) : real;
}
