// Mirrors Rust's `channel_paths` and the OpenCode reporter's channel.ts; pane-channels.jsonl pins all three.
// Node-free: a Claude Code mod has no node:* or Buffer, so this ports the reporter's rather than importing it.

// Readers such as the companion and nc -U can't connect past macOS's 104-byte sun_path (NUL included); Bun itself can.
const MAX_SOCKET_PATH_BYTES = 103;

export type ChannelPaths = {
  readonly dir: string;
  readonly socket: string;
  readonly stateFile: string;
};

/** `$XDG_STATE_HOME/agent-filetree` when that is set and absolute, else `~/.local/state/agent-filetree`. */
export function stateDir(xdgStateHome: string | undefined, home: string): string {
  const base = xdgStateHome?.startsWith("/") ? xdgStateHome : `${home}/.local/state`;
  return `${base}/agent-filetree`;
}

/** Names both files after the pane id made file-safe, or after a hash of it when the socket path would be too long; undefined when even the hashed path is too long. */
export async function channelPaths(dir: string, pane: string): Promise<ChannelPaths | undefined> {
  const fileSafePane = pane.replace(/[^A-Za-z0-9_.-]/g, "_");
  const name =
    byteLength(`${dir}/${fileSafePane}.sock`) <= MAX_SOCKET_PATH_BYTES
      ? fileSafePane
      : (await sha256Hex(pane)).slice(0, 16);

  const socket = `${dir}/${name}.sock`;
  if (byteLength(socket) > MAX_SOCKET_PATH_BYTES) return undefined;
  return { dir, socket, stateFile: `${dir}/${name}.json` };
}

function byteLength(text: string): number {
  return new TextEncoder().encode(text).length;
}

async function sha256Hex(text: string): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  return Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, "0")).join("");
}
