import { afterEach, beforeEach, describe, expect, test } from "bun:test";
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
import {
  caseSwapped,
  covers,
  realpathDeep,
  shellWords,
  volumeCase,
  worktreeRoot,
} from "./paths.ts";

// Git hooks export GIT_DIR and friends; a test's git must never see the real repo.
const gitFreeEnv = Object.fromEntries(
  Object.entries(process.env).filter(([name]) => !name.startsWith("GIT_")),
);

let dir: string;

beforeEach(() => {
  dir = realpathSync.native(mkdtempSync(join(tmpdir(), "guards-paths-")));
});

afterEach(() => {
  rmSync(dir, { recursive: true, force: true });
});

function git(cwd: string, ...args: string[]): void {
  const result = spawnSync("git", args, { cwd, env: gitFreeEnv, encoding: "utf8" });
  if (result.status !== 0) throw new Error(result.stderr);
}

describe("covers", () => {
  test("covers the path itself and everything under it", () => {
    expect(covers("/r/src/a", "/r/src/a", "sensitive")).toBe(true);
    expect(covers("/r/src/a", "/r/src/a/b.txt", "sensitive")).toBe(true);
  });

  test("matches whole segments, not prefixes or parents", () => {
    expect(covers("/r/src/a", "/r/src/ab", "sensitive")).toBe(false);
    expect(covers("/r/src/a", "/r/src", "sensitive")).toBe(false);
  });

  test("folds case only when insensitive", () => {
    expect(covers("/r/src/secret", "/r/SRC/Secret/x", "insensitive")).toBe(true);
    expect(covers("/r/src/secret", "/r/SRC/Secret/x", "sensitive")).toBe(false);
  });

  test.each(["sensitive", "insensitive"] as const)(
    "compares NFC and NFD spellings as equal (%s)",
    (pathCase) => {
      const nfc = "/r/caf\u00e9";
      const nfd = "/r/cafe\u0301";
      expect(covers(nfc, `${nfd}/menu.txt`, pathCase)).toBe(true);
      expect(covers(nfd, `${nfc}/menu.txt`, pathCase)).toBe(true);
    },
  );
});

describe("realpathDeep", () => {
  test("gives an existing path's realpath", () => {
    mkdirSync(join(dir, "src"));
    expect<string>(realpathDeep(join(dir, "src"))).toBe(join(dir, "src"));
  });

  test("keeps a not-yet-existing file under its real parent", () => {
    mkdirSync(join(dir, "src"));
    expect<string>(realpathDeep(join(dir, "src/new.txt"))).toBe(join(dir, "src/new.txt"));
  });

  test("keeps not-yet-existing nested directories", () => {
    mkdirSync(join(dir, "src"));
    expect<string>(realpathDeep(join(dir, "src/a/b/c.txt"))).toBe(join(dir, "src/a/b/c.txt"));
  });

  test("follows a symlinked ancestor of a new file", () => {
    mkdirSync(join(dir, "src/secret"), { recursive: true });
    symlinkSync(join(dir, "src/secret"), join(dir, "alias"));
    expect<string>(realpathDeep(join(dir, "alias/new.txt"))).toBe(join(dir, "src/secret/new.txt"));
  });

  test("resolves a symlinked parent of the root", () => {
    mkdirSync(join(dir, "real/root"), { recursive: true });
    symlinkSync(join(dir, "real"), join(dir, "link"));
    expect<string>(realpathDeep(join(dir, "link/root/new.txt"))).toBe(
      join(dir, "real/root/new.txt"),
    );
  });
});

describe("volumeCase", () => {
  test("agrees with what the volume does", () => {
    writeFileSync(join(dir, "probe-x"), "");
    const expected = existsSync(join(dir, "PROBE-X")) ? "insensitive" : "sensitive";
    expect(volumeCase(dir)).toBe(expected);
  });

  test("treats a root with no letters as case-sensitive", () => {
    expect(volumeCase("/")).toBe("sensitive");
  });
});

describe("caseSwapped", () => {
  test("swaps only the deepest component that has letters", () => {
    expect(caseSwapped("/Volumes/Media/2024")).toBe("/Volumes/mEDIA/2024");
  });

  test("leaves a path with no letters as it is", () => {
    expect(caseSwapped("/1/2")).toBe("/1/2");
  });
});

describe("worktreeRoot", () => {
  test("finds the repo root from a subdirectory", () => {
    git(dir, "init", "-q");
    mkdirSync(join(dir, "sub"));
    expect<string>(worktreeRoot(join(dir, "sub"), gitFreeEnv)).toBe(dir);
  });

  test("gives the real root through a symlinked subdirectory", () => {
    git(dir, "init", "-q");
    mkdirSync(join(dir, "sub"));
    const outside = realpathSync.native(mkdtempSync(join(tmpdir(), "guards-link-")));
    try {
      symlinkSync(join(dir, "sub"), join(outside, "sub"));
      expect<string>(worktreeRoot(join(outside, "sub"), gitFreeEnv)).toBe(dir);
    } finally {
      rmSync(outside, { recursive: true, force: true });
    }
  });

  test("falls back to the directory itself outside git", () => {
    expect<string>(worktreeRoot(dir, gitFreeEnv)).toBe(dir);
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

  test.each([
    ['F="a/b"', ["F", "a/b"]],
    ['cat src/"secret"/plan.txt', ["cat", "src/secret/plan.txt"]],
    ["cat src/sec\\ret/plan.txt", ["cat", "src/secret/plan.txt"]],
    [`cat "docs/it's.md"`, ["cat", "docs/it's.md"]],
  ])("drops quotes and escapes inside a word: %s", (command, words) => {
    expect(shellWords(command)).toEqual(words);
  });

  test("splits on shell operators", () => {
    expect(shellWords("a&&b|c;d")).toEqual(["a", "b", "c", "d"]);
  });
});
