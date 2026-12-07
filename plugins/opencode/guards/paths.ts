import { spawnSync } from "node:child_process";
import { realpathSync, statSync } from "node:fs";
import { basename, dirname, join } from "node:path";

/** A path with every symlink in its existing part resolved. */
export type RealPath = string & { readonly __brand: "RealPath" };

/** Whether a volume tells paths apart by letter case. */
export type PathCase = "sensitive" | "insensitive";

/** The realpath of the git worktree holding `directory`, or of `directory` itself outside git. */
export function worktreeRoot(directory: string, env: NodeJS.ProcessEnv): RealPath {
  const git = spawnSync("git", ["rev-parse", "--show-toplevel"], {
    cwd: directory,
    env,
    encoding: "utf8",
  });
  return realpath(git.status === 0 ? git.stdout.trim() : directory);
}

/** Whether the volume holding `root` ignores case: `root` with its deepest lettered component case-swapped stats to the same file. */
export function volumeCase(root: string): PathCase {
  const swapped = caseSwapped(root);
  if (swapped === root) return "sensitive";

  const rootStat = statSync(root);
  const swappedStat = statSync(swapped, { throwIfNoEntry: false });
  return swappedStat?.dev === rootStat.dev && swappedStat.ino === rootStat.ino
    ? "insensitive"
    : "sensitive";
}

/** `path` with the case of its deepest component that has letters swapped, so only that component's volume decides the probe. */
export function caseSwapped(path: string): string {
  const parts = path.split("/");
  const deepest = parts.findLastIndex((part) => swapCase(part) !== part);
  return parts.map((part, i) => (i === deepest ? swapCase(part) : part)).join("/");
}

function swapCase(text: string): string {
  return [...text].map((c) => (c === c.toLowerCase() ? c.toUpperCase() : c.toLowerCase())).join("");
}

/** The realpath of `path`'s deepest existing ancestor, with the missing rest rejoined. */
export function realpathDeep(path: string): RealPath {
  try {
    return realpath(path);
  } catch {
    // ponytail: a dangling symlink is not followed; resolve its target via readlink if that matters.
    const parent = dirname(path);
    return parent === path
      ? (path as RealPath)
      : (join(realpathDeep(parent), basename(path)) as RealPath);
  }
}

function realpath(path: string): RealPath {
  return realpathSync.native(path) as RealPath;
}

/** Whether `base`'s segments prefix `path`'s, after lowercasing (when `pathCase` is insensitive), then NFC normalization. */
export function covers(base: string, path: string, pathCase: PathCase): boolean {
  const fold = pathCase === "insensitive";
  const comparable = (s: string) => (fold ? s.toLowerCase().normalize("NFC") : s.normalize("NFC"));
  const segments = (p: string) => p.split("/").filter(Boolean).map(comparable);
  const want = segments(base);
  const have = segments(path);
  return want.length <= have.length && want.every((s, i) => s === have[i]);
}

/** A sub-command's words, each split on `=`, with quotes and backslash escapes dropped as the shell would. */
export function shellWords(subcommand: string): string[] {
  // ponytail: no variable expansion, globs or `cd` tracking, and the shell tool's workdir is not in the evaluation, so words resolve against the session's directory; parse with a real shell grammar if that matters.
  return [...subcommand.matchAll(/(?:"[^"]*"|'[^']*'|\\.|[^\s;&|<>()"'\\])+/g)]
    .flatMap(([word]) => word.replace(/"([^"]*)"|'([^']*)'|\\(.)/g, "$1$2$3").split("="))
    .filter(Boolean);
}
