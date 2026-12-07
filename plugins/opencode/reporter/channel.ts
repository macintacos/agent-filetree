import { createHash } from "node:crypto";
import { chmodSync, mkdirSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { createServer, type Socket } from "node:net";
import { isAbsolute, join } from "node:path";
import type { Focus } from "./focus.ts";

// Readers such as the companion and nc -U can't connect past macOS's 104-byte sun_path (NUL included); Bun itself can.
const MAX_SOCKET_PATH_BYTES = 103;

export type ChannelPaths = {
  readonly dir: string;
  readonly socket: string;
  readonly stateFile: string;
};

/** `publish` sends a Focus to every client and the state file, and never throws; `close` disconnects clients and removes the socket. */
export type Channel = {
  publish(focus: Focus): void;
  close(): void;
};

/** `$XDG_STATE_HOME/agent-filetree` when that is set and absolute, else `~/.local/state/agent-filetree`. */
export function stateDir(xdgStateHome: string | undefined, home: string): string {
  const base =
    xdgStateHome && isAbsolute(xdgStateHome) ? xdgStateHome : join(home, ".local", "state");
  return join(base, "agent-filetree");
}

/** Names both files after the pane id made file-safe, or after a hash of it when the socket path would be too long. Throws when even the hashed path is too long. */
export function channelPaths(dir: string, pane: string): ChannelPaths {
  const fileSafePane = pane.replace(/[^A-Za-z0-9_.-]/g, "_");
  const fits = Buffer.byteLength(join(dir, `${fileSafePane}.sock`)) <= MAX_SOCKET_PATH_BYTES;
  const name = fits ? fileSafePane : createHash("sha256").update(pane).digest("hex").slice(0, 16);

  const socket = join(dir, `${name}.sock`);
  if (Buffer.byteLength(socket) > MAX_SOCKET_PATH_BYTES) {
    throw new Error(`state directory too long for a unix socket: ${dir}`);
  }
  return { dir, socket, stateFile: join(dir, `${name}.json`) };
}

/** Replaces `path` atomically with one line of `focus`, at mode 0600, through `<path>.tmp`. Throws on failure. */
export function writeStateFile(path: string, focus: Focus): void {
  const tmp = `${path}.tmp`;
  writeFileSync(tmp, line(focus), { mode: 0o600 });
  renameSync(tmp, path);
}

/**
 * Listens on the pane's socket, sending `last()` to each client as it connects.
 *
 * @remarks Tightens `paths.dir` to 0700 and replaces whatever is at the socket path; the
 * returned `publish` also writes the state file.
 */
export async function openChannel(
  paths: ChannelPaths,
  last: () => Focus | undefined,
): Promise<Channel> {
  mkdirSync(paths.dir, { recursive: true, mode: 0o700 });
  // mkdir's mode applies only to a directory it creates; the companion's logger may have made this one 0755.
  chmodSync(paths.dir, 0o700);

  // A TUI killed by SIGKILL leaves its socket behind, and listen fails on it.
  rmSync(paths.socket, { force: true });

  const clients = new Set<Socket>();
  const server = createServer((client) => {
    clients.add(client);
    client.on("close", () => clients.delete(client));
    // A client that drops mid-write (EPIPE) must not crash the TUI; "close" follows and removes it.
    client.on("error", () => clients.delete(client));
    const focus = last();
    if (focus) client.write(line(focus));
  });

  await new Promise<void>((resolve, reject) => {
    server.once("error", reject);
    server.listen(paths.socket, resolve);
  });

  // A failed accept, such as EMFILE, loses one client; it must not crash the TUI.
  server.on("error", () => {});
  chmodSync(paths.socket, 0o600);

  return {
    publish(focus) {
      for (const client of clients) client.write(line(focus));
      try {
        writeStateFile(paths.stateFile, focus);
      } catch {
        // The state file is only the cold-start fallback; a failed write must not crash the TUI.
      }
    },
    close() {
      for (const client of clients) client.destroy();
      server.close();
      rmSync(paths.socket, { force: true });
    },
  };
}

function line(focus: Focus): string {
  return `${JSON.stringify(focus)}\n`;
}
