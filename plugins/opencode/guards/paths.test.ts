import { afterEach, beforeAll, beforeEach, describe, expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  realpathSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { caseInsensitive, covers, realpathDeep, shellWords, worktreeRoot } from "./paths.ts";

let dir: string;

beforeAll(() => {
  // Git hooks export GIT_DIR and friends; a test's git must never see the real repo.
  for (const name of Object.keys(process.env)) {
    if (name.startsWith("GIT_")) delete process.env[name];
  }
});

beforeEach(() => {
  dir = realpathSync.native(mkdtempSync(join(tmpdir(), "guards-paths-")));
});

afterEach(() => {
  rmSync(dir, { recursive: true, force: true });
});

function git(cwd: string, ...args: string[]): void {
  const result = spawnSync("git", args, { cwd, encoding: "utf8" });
  if (result.status !== 0) throw new Error(result.stderr);
}

describe("covers", () => {
  test("covers the path itself and everything under it", () => {
    expect(covers("/r/src/a", "/r/src/a", false)).toBe(true);
    expect(covers("/r/src/a", "/r/src/a/b.txt", false)).toBe(true);
  });

  test("matches whole segments, not prefixes or parents", () => {
    expect(covers("/r/src/a", "/r/src/ab", false)).toBe(false);
    expect(covers("/r/src/a", "/r/src", false)).toBe(false);
  });

  test("folds case only when asked", () => {
    expect(covers("/r/src/secret", "/r/SRC/Secret/x", true)).toBe(true);
    expect(covers("/r/src/secret", "/r/SRC/Secret/x", false)).toBe(false);
  });

  test.each([true, false])("compares NFC and NFD spellings as equal (fold %p)", (fold) => {
    const nfc = "/r/caf\u00e9";
    const nfd = "/r/cafe\u0301";
    expect(covers(nfc, `${nfd}/menu.txt`, fold)).toBe(true);
    expect(covers(nfd, `${nfc}/menu.txt`, fold)).toBe(true);
  });
});

describe("realpathDeep", () => {
  test("gives an existing path's realpath", () => {
    mkdirSync(join(dir, "src"));
    expect(realpathDeep(join(dir, "src"))).toBe(join(dir, "src"));
  });

  test("keeps a not-yet-existing file under its real parent", () => {
    mkdirSync(join(dir, "src"));
    expect(realpathDeep(join(dir, "src/new.txt"))).toBe(join(dir, "src/new.txt"));
  });

  test("keeps not-yet-existing nested directories", () => {
    mkdirSync(join(dir, "src"));
    expect(realpathDeep(join(dir, "src/a/b/c.txt"))).toBe(join(dir, "src/a/b/c.txt"));
  });

  test("follows a symlinked ancestor of a new file", () => {
    mkdirSync(join(dir, "src/secret"), { recursive: true });
    symlinkSync(join(dir, "src/secret"), join(dir, "alias"));
    expect(realpathDeep(join(dir, "alias/new.txt"))).toBe(join(dir, "src/secret/new.txt"));
  });

  test("resolves a symlinked parent of the root", () => {
    mkdirSync(join(dir, "real/root"), { recursive: true });
    symlinkSync(join(dir, "real"), join(dir, "link"));
    expect(realpathDeep(join(dir, "link/root/new.txt"))).toBe(join(dir, "real/root/new.txt"));
  });
});

describe("caseInsensitive", () => {
  test("agrees with what the volume does", () => {
    writeFileSync(join(dir, "probe-x"), "");
    expect(caseInsensitive(dir)).toBe(existsSync(join(dir, "PROBE-X")));
  });

  test("treats a root with no letters as case-sensitive", () => {
    expect(caseInsensitive("/")).toBe(false);
  });
});

describe("worktreeRoot", () => {
  test("finds the repo root from a subdirectory", () => {
    git(dir, "init", "-q");
    mkdirSync(join(dir, "sub"));
    expect(worktreeRoot(join(dir, "sub"))).toBe(dir);
  });

  test("gives the real root through a symlinked subdirectory", () => {
    git(dir, "init", "-q");
    mkdirSync(join(dir, "sub"));
    const outside = realpathSync.native(mkdtempSync(join(tmpdir(), "guards-link-")));
    try {
      symlinkSync(join(dir, "sub"), join(outside, "sub"));
      expect(worktreeRoot(join(outside, "sub"))).toBe(dir);
    } finally {
      rmSync(outside, { recursive: true, force: true });
    }
  });

  test("falls back to the directory itself outside git", () => {
    expect(worktreeRoot(dir)).toBe(dir);
  });
});

describe("shellWords", () => {
  test("splits a command into words", () => {
    expect(shellWords("cat src/secret/plan.txt")).toEqual(["cat", "src/secret/plan.txt"]);
  });

  test("keeps a quoted path whole", () => {
    expect(shellWords(`printf 'x' > "docs/my notes.md"`)).toContain("docs/my notes.md");
  });

  test("splits an option's value off at =", () => {
    expect(shellWords("cmd --out=src/secret/x")).toContain("src/secret/x");
  });

  test("splits on shell operators", () => {
    expect(shellWords("a&&b|c;d")).toEqual(["a", "b", "c", "d"]);
  });
});
