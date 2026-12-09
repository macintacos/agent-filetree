import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { channelPaths, stateDir } from "./channel.ts";

type ChannelVector =
  | { dir: string; pane: string; socket: string; stateFile: string }
  | { dir: string; pane: string; socket: null; stateFile: null };

describe("stateDir", () => {
  test("uses an absolute XDG_STATE_HOME", () => {
    expect(stateDir("/xdg/state", "/home/u")).toBe("/xdg/state/agent-filetree");
  });

  test("falls back to ~/.local/state when XDG_STATE_HOME is unset, empty or relative", () => {
    for (const xdg of [undefined, "", "relative/state"]) {
      expect(stateDir(xdg, "/home/u")).toBe("/home/u/.local/state/agent-filetree");
    }
  });
});

describe("channelPaths", () => {
  test("matches the shared pane-channel vectors", async () => {
    const url = new URL("../../tests/fixtures/contracts/pane-channels.jsonl", import.meta.url);
    const vectors = readFileSync(url, "utf8")
      .trim()
      .split("\n")
      .map((record) => JSON.parse(record) as ChannelVector);
    for (const { pane, ...expected } of vectors) {
      const paths = await channelPaths(expected.dir, pane);
      expect(paths).toEqual(expected.socket === null ? undefined : expected);
    }
  });
});
