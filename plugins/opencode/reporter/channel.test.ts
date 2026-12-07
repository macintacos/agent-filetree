import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { connect, type Socket } from "node:net";
import { join } from "node:path";
import { channelPaths, openChannel, stateDir, writeStateFile } from "./channel.ts";
import type { Focus } from "./focus.ts";

const pane = "block:00000000-0000-7000-8000-000000000001";
const focus: Focus = {
  agent: "opencode",
  pane,
  sessionId: "ses_child",
  rootSessionId: "ses_root",
  directory: "/work/repo",
  pid: 4242,
  at: 1796585746746,
  multiplexer: "rex",
};
const homeFocus: Focus = { ...focus, sessionId: null, rootSessionId: null, at: focus.at + 1 };
const line = (f: Focus) => `${JSON.stringify(f)}\n`;
const mode = (path: string) => statSync(path).mode & 0o777;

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
  test("names both files after the pane id, its colon made file-safe", () => {
    expect(channelPaths("/s/agent-filetree", pane)).toEqual({
      dir: "/s/agent-filetree",
      socket: "/s/agent-filetree/block_00000000-0000-7000-8000-000000000001.sock",
      stateFile: "/s/agent-filetree/block_00000000-0000-7000-8000-000000000001.json",
    });
  });

  test("hashes the pane id when the socket path would pass 103 bytes", () => {
    const dir = `/${"d".repeat(60)}/agent-filetree`;
    const paths = channelPaths(dir, pane);
    expect(paths.socket).toBe(`${dir}/9fa228561b3588d0.sock`);
    expect(paths.stateFile).toBe(`${dir}/9fa228561b3588d0.json`);
    expect(Buffer.byteLength(paths.socket)).toBeLessThanOrEqual(103);
  });

  test("throws when even the hashed socket path would pass 103 bytes", () => {
    const dir = `/${"d".repeat(73)}/agent-filetree`;
    expect(() => channelPaths(dir, pane)).toThrow(dir);
  });

  test("matches the shared pane-channel vectors", () => {
    const url = new URL("../../../tests/fixtures/contracts/pane-channels.jsonl", import.meta.url);
    const vectors = readFileSync(url, "utf8")
      .trim()
      .split("\n")
      .map((record) => JSON.parse(record) as ChannelVector);
    for (const { dir, pane, socket, stateFile } of vectors) {
      if (socket === null || stateFile === null) {
        expect(() => channelPaths(dir, pane)).toThrow(dir);
      } else {
        expect(channelPaths(dir, pane)).toEqual({ dir, socket, stateFile });
      }
    }
  });
});

type ChannelVector = {
  dir: string;
  pane: string;
  socket: string | null;
  stateFile: string | null;
};

describe("on disk", () => {
  let root: string;
  beforeEach(() => {
    // macOS's os.tmpdir() is long enough to push the socket paths onto the hashed name.
    root = mkdtempSync("/tmp/reporter-");
  });
  afterEach(() => rmSync(root, { recursive: true, force: true }));

  test("writeStateFile replaces the file atomically with one 0600 line", () => {
    const path = join(root, "pane.json");
    writeStateFile(path, focus);
    writeStateFile(path, homeFocus);
    expect(readFileSync(path, "utf8")).toBe(line(homeFocus));
    expect(mode(path)).toBe(0o600);
    expect(existsSync(`${path}.tmp`)).toBe(false);
  });

  describe("openChannel", () => {
    let last: Focus | undefined;
    const paths = () => channelPaths(join(root, "agent-filetree"), pane);
    const open = () => openChannel(paths(), () => last);

    beforeEach(() => {
      last = undefined;
    });

    test("makes the directory 0700, even when it already exists, and the socket 0600", async () => {
      mkdirSync(paths().dir, { mode: 0o755 });
      const channel = await open();
      expect(mode(paths().dir)).toBe(0o700);
      expect(mode(paths().socket)).toBe(0o600);
      channel.close();
    });

    test("sends a late client the last focus as soon as it connects", async () => {
      last = focus;
      const channel = await open();
      const client = await connected(paths().socket);
      expect(await nextLine(client)).toBe(JSON.stringify(focus));
      client.destroy();
      channel.close();
    });

    test("publishes each focus to the state file and every client", async () => {
      const channel = await open();
      const client = await connected(paths().socket);
      channel.publish(homeFocus);
      expect(await nextLine(client)).toBe(JSON.stringify(homeFocus));
      expect(readFileSync(paths().stateFile, "utf8")).toBe(line(homeFocus));
      expect(mode(paths().stateFile)).toBe(0o600);
      client.destroy();
      channel.close();
    });

    test("still reaches clients when the state file cannot be written", async () => {
      const unwritable = { ...paths(), stateFile: join(root, "missing", "pane.json") };
      const channel = await openChannel(unwritable, () => last);
      const client = await connected(paths().socket);
      channel.publish(homeFocus);
      expect(await nextLine(client)).toBe(JSON.stringify(homeFocus));
      client.destroy();
      channel.close();
    });

    test("close disconnects clients and removes the socket", async () => {
      const channel = await open();
      const client = await connected(paths().socket);
      const closed = new Promise((resolve) => client.once("close", resolve));
      channel.close();
      await closed;
      expect(existsSync(paths().socket)).toBe(false);
    });

    test("listens over a socket file a killed TUI left behind", async () => {
      mkdirSync(paths().dir);
      writeFileSync(paths().socket, "");
      const channel = await open();
      const client = await connected(paths().socket);
      expect(mode(paths().socket)).toBe(0o600);
      client.destroy();
      channel.close();
    });

    test("a reopened channel sends a new client the last focus", async () => {
      last = focus;
      const first = await open();
      const firstClient = await connected(paths().socket);
      // Unread data holds back "close" after a clean EOF, which Linux sends where macOS resets.
      expect(await nextLine(firstClient)).toBe(JSON.stringify(focus));
      const closed = new Promise((resolve) => firstClient.once("close", resolve));
      first.close();
      await closed;

      const second = await open();
      const client = await connected(paths().socket);
      expect(await nextLine(client)).toBe(JSON.stringify(focus));
      expect(mode(paths().socket)).toBe(0o600);
      client.destroy();
      second.close();
    });
  });
});

function connected(path: string): Promise<Socket> {
  return new Promise((resolve, reject) => {
    const client = connect(path, () => resolve(client));
    client.once("error", reject);
  });
}

function nextLine(client: Socket): Promise<string> {
  return new Promise((resolve) => {
    let received = "";
    const onData = (chunk: Buffer) => {
      received += chunk;
      const end = received.indexOf("\n");
      if (end < 0) return;
      client.off("data", onData);
      resolve(received.slice(0, end));
    };
    client.on("data", onData);
  });
}
