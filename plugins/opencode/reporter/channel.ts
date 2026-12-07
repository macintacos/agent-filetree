import { createHash } from "node:crypto";
import { chmodSync, mkdirSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { createServer, type Socket } from "node:net";
import { isAbsolute, join } from "node:path";
import type { Focus } from "./focus.ts";

// macOS's sun_path holds 104 bytes, the terminating NUL included.
const MAX_SOCKET_PATH_BYTES = 103;

export type ChannelPaths = {
  readonly dir: string;
  readonly socket: string;
  readonly stateFile: string;
};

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

/** Names both files after the pane id made file-safe, or after a hash of it when the socket path would be too long. */
export function channelPaths(dir: string, pane: string): ChannelPaths {
  const safe = pane.replace(/[^A-Za-z0-9_.-]/g, "_");
  const fits = Buffer.byteLength(join(dir, `${safe}.sock`)) <= MAX_SOCKET_PATH_BYTES;
  const name = fits ? safe : createHash("sha256").update(pane).digest("hex").slice(0, 16);
  return { dir, socket: join(dir, `${name}.sock`), stateFile: join(dir, `${name}.json`) };
}

export function writeStateFile(path: string, focus: Focus): void {
  const tmp = `${path}.tmp`;
  writeFileSync(tmp, line(focus), { mode: 0o600 });
  renameSync(tmp, path);
}

/** Listens on the pane's socket, sending `last()` to each client as it connects. */
export async function openChannel(
  paths: ChannelPaths,
  last: () => Focus | undefined,
): Promise<Channel> {
  mkdirSync(paths.dir, { recursive: true, mode: 0o700 });
  chmodSync(paths.dir, 0o700);
  rmSync(paths.socket, { force: true });

  const clients = new Set<Socket>();
  const server = createServer((client) => {
    clients.add(client);
    client.on("close", () => clients.delete(client));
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
