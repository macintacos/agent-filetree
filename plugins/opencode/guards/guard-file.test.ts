import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdtempSync, readFileSync, renameSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { guardDir, guardFile, guardReader, parseGuardFile, repoKey } from "./guard-file.ts";

type Case = { case: string; value: { paths: string[] } };
type KeyVector = { root: string; key: string };

function fixture(path: string): unknown[] {
  const url = new URL(`../../../tests/fixtures/${path}`, import.meta.url);
  return readFileSync(url, "utf8")
    .trim()
    .split("\n")
    .map((record) => JSON.parse(record));
}

const keyVectors = fixture("contracts/repo-keys.jsonl") as KeyVector[];
const validCases = fixture("contracts/guard-file-valid.jsonl") as Case[];
const invalidCases = fixture("contracts/guard-file-invalid.jsonl") as Case[];

describe("guardDir", () => {
  test("uses an absolute XDG_STATE_HOME", () => {
    expect(guardDir("/xdg/state", "/home/u")).toBe("/xdg/state/agent-filetree/guards");
  });

  test.each([undefined, "", "relative/state"])(
    "falls back to ~/.local/state when XDG_STATE_HOME is %p",
    (xdg) => {
      expect(guardDir(xdg, "/home/u")).toBe("/home/u/.local/state/agent-filetree/guards");
    },
  );
});

describe("repoKey", () => {
  test("matches every contract vector", () => {
    for (const { root, key } of keyVectors) expect(repoKey(root)).toBe(key);
  });

  test("names the guard file after the root's key", () => {
    const vector = keyVectors.find((v) => v.root === "/work/repo");
    expect(guardFile("/s/guards", "/work/repo")).toBe(`/s/guards/${vector?.key}.json`);
  });
});

describe("the guard-file contract", () => {
  test("accepts every valid case", () => {
    for (const { value } of validCases) expect(parseGuardFile(value)).toEqual(value.paths);
  });

  test.each(invalidCases.map((c) => [c.case, c.value]))("rejects %s", (_name, value) => {
    expect(() => parseGuardFile(value)).toThrow();
  });

  test("accepts an unknown top-level field", () => {
    expect(parseGuardFile({ version: 1, paths: ["a"], extra: true })).toEqual(["a"]);
  });
});

describe("guardReader", () => {
  let dir: string;
  let file: string;

  beforeEach(() => {
    dir = mkdtempSync(join(tmpdir(), "guards-"));
    file = join(dir, "key.json");
  });

  afterEach(() => {
    rmSync(dir, { recursive: true, force: true });
  });

  const write = (paths: string[], mtime: number) => {
    writeFileSync(file, JSON.stringify({ version: 1, paths }));
    utimesSync(file, mtime, mtime);
  };

  test("gives no guards for a missing file", () => {
    expect(guardReader(file)()).toEqual({ paths: [] });
  });

  test("gives the written paths", () => {
    write(["secret"], 1000);
    expect(guardReader(file)()).toEqual({ paths: ["secret"] });
  });

  test("re-reads the file when its mtime changes", () => {
    const read = guardReader(file);
    write(["secret"], 1000);
    read();
    write(["other"], 2000);
    expect(read()).toEqual({ paths: ["other"] });
  });

  test("keeps the cached paths while the mtime, inode and size are unchanged", () => {
    const read = guardReader(file);
    write(["secret"], 1000);
    read();
    write(["sacret"], 1000);
    expect(read()).toEqual({ paths: ["secret"] });
  });

  test("re-reads the file when its size changes under the same mtime", () => {
    const read = guardReader(file);
    write(["secret"], 1000);
    read();
    write(["other"], 1000);
    expect(read()).toEqual({ paths: ["other"] });
  });

  test("re-reads the file when it is replaced under the same mtime and size", () => {
    const read = guardReader(file);
    write(["secret"], 1000);
    read();
    const next = join(dir, "next.json");
    writeFileSync(next, JSON.stringify({ version: 1, paths: ["sacret"] }));
    utimesSync(next, 1000, 1000);
    renameSync(next, file);
    expect(read()).toEqual({ paths: ["sacret"] });
  });

  test("reports a file it cannot stat as invalid, naming the file", () => {
    writeFileSync(join(dir, "not-a-dir"), "");
    const blocked = join(dir, "not-a-dir", "key.json");
    const list = guardReader(blocked)();
    expect("invalid" in list && list.invalid).toContain(blocked);
  });

  test("gives no guards again once the file is deleted", () => {
    const read = guardReader(file);
    write(["secret"], 1000);
    read();
    rmSync(file);
    expect(read()).toEqual({ paths: [] });
  });

  test.each([
    ["not json", "not json"],
    ["version 2", JSON.stringify({ version: 2, paths: [] })],
  ])("reports %s as invalid, naming the file", (_name, text) => {
    writeFileSync(file, text);
    const list = guardReader(file)();
    expect("invalid" in list && list.invalid).toContain(file);
  });
});
