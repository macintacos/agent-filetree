import { spawnSync } from "node:child_process";
import { realpathSync, statSync } from "node:fs";
import { basename, dirname, join } from "node:path";

/** The realpath of the git worktree holding `directory`, or of `directory` itself outside git. */
export function worktreeRoot(directory: string): string {
  const git = spawnSync("git", ["rev-parse", "--show-toplevel"], {
    cwd: directory,
    encoding: "utf8",
  });
  return realpathSync.native(git.status === 0 ? git.stdout.trim() : directory);
}

/** Whether the volume holding `root` ignores case: the case-swapped root stats to the same file. */
export function caseInsensitive(root: string): boolean {
  const swapped = [...root]
    .map((c) => (c === c.toLowerCase() ? c.toUpperCase() : c.toLowerCase()))
    .join("");
  if (swapped === root) return false;

  const real = statSync(root);
  const other = statSync(swapped, { throwIfNoEntry: false });
  return other !== undefined && other.dev === real.dev && other.ino === real.ino;
}

/** The realpath of `path`'s deepest existing ancestor, with the missing rest rejoined. */
export function realpathDeep(path: string): string {
  try {
    return realpathSync.native(path);
  } catch {
    // ponytail: a dangling symlink is not followed; resolve its target via readlink if that matters.
    const parent = dirname(path);
    return parent === path ? path : join(realpathDeep(parent), basename(path));
  }
}

/** Whether `base`'s segments prefix `path`'s, after NFC normalization and, when `fold`, lowercasing. */
export function covers(base: string, path: string, fold: boolean): boolean {
  const key = (s: string) => (fold ? s.toLowerCase().normalize("NFC") : s.normalize("NFC"));
  const segments = (p: string) => p.split("/").filter(Boolean).map(key);
  const want = segments(base);
  const have = segments(path);
  return want.length <= have.length && want.every((s, i) => s === have[i]);
}

/** A sub-command's quote-aware words, each also split on `=`. */
export function shellWords(subcommand: string): string[] {
  // ponytail: no variable expansion, globs or `cd` tracking, and a directory holding a guard is not a hit; parse with a real shell grammar if that matters.
  return [...subcommand.matchAll(/"([^"]*)"|'([^']*)'|[^\s;&|<>()]+/g)]
    .flatMap((m) => (m[1] ?? m[2] ?? m[0]).split("="))
    .filter(Boolean);
}
