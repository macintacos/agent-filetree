import { createHash } from "node:crypto";
import { readFileSync, statSync } from "node:fs";
import { isAbsolute, join } from "node:path";

export type GuardList = { readonly paths: readonly string[] } | { readonly invalid: string };

/** `$XDG_STATE_HOME/agent-filetree/guards` when that is set and absolute, else `~/.local/state/agent-filetree/guards`. Keep in step with the reporter's `stateDir` (channel.ts). */
export function guardDir(xdgStateHome: string | undefined, home: string): string {
  const base =
    xdgStateHome && isAbsolute(xdgStateHome) ? xdgStateHome : join(home, ".local", "state");
  return join(base, "agent-filetree", "guards");
}

/** Lowercase hex SHA-256 of the root's UTF-8 bytes; keep in step with `repo_key` in crates/core/src/guard.rs. */
export function repoKey(root: string): string {
  return createHash("sha256").update(root).digest("hex");
}

export function guardFile(dir: string, root: string): string {
  return join(dir, `${repoKey(root)}.json`);
}

/** The guard paths, or throws an Error naming the rule broken; keep in step with crates/core/src/guard.rs. */
export function parseGuardFile(value: unknown): readonly string[] {
  if (
    typeof value !== "object" ||
    value === null ||
    !("version" in value) ||
    typeof value.version !== "number" ||
    !("paths" in value) ||
    !Array.isArray(value.paths)
  ) {
    throw new Error("guard file must be an object with a version and a paths array");
  }

  if (value.version !== 1) throw new Error("unsupported guard file version");

  const paths: unknown[] = value.paths;
  return paths.map((path) => {
    if (
      typeof path !== "string" ||
      path.split("/").some((s) => s === "" || s === "." || s === "..")
    ) {
      throw new Error("guard path must be relative with no empty, `.` or `..` segment");
    }
    return path;
  });
}

/** Stats `file` on every call and re-parses it only when its mtime changes. A missing file means no guards; an unreadable or invalid one is `{ invalid: "<file>: <reason>" }`. */
export function guardReader(file: string): () => GuardList {
  let cache: { mtimeMs: number; list: GuardList } | undefined;
  return () => {
    const stat = statSync(file, { throwIfNoEntry: false });
    if (!stat) {
      cache = undefined;
      return { paths: [] };
    }

    if (cache?.mtimeMs !== stat.mtimeMs) {
      cache = { mtimeMs: stat.mtimeMs, list: readGuards(file) };
    }
    return cache.list;
  };
}

function readGuards(file: string): GuardList {
  try {
    return { paths: parseGuardFile(JSON.parse(readFileSync(file, "utf8"))) };
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    return { invalid: `${file}: ${message}` };
  }
}
