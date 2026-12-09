export type Source = "startup" | "resume" | "clear";

/** The Focus this mod writes: the contract's fields for a Claude Code pane in Rex. */
export type Focus = {
  readonly agent: "claude-code";
  readonly pane: string;
  readonly sessionId: string;
  readonly rootSessionId: string;
  readonly directory: string;
  readonly pid: number;
  readonly at: number;
  readonly multiplexer: "rex";
} & Change;

/** What a write records: the session's start, or the end of the pane's Focus. */
export type Change = { readonly source: Source } | { readonly ended: true };

/** What the mod read from Claude Code for one write; `claudePid` is hookEnv's CLAUDE_PID. */
export type Seen = {
  readonly pane: string;
  readonly claudePid: string | undefined;
  readonly sessionId: string;
  readonly directory: string;
  readonly at: number;
};

const MAX_PID = 2 ** 31 - 1;

/** The Focus to write, or undefined when `seen` makes no valid one: an empty pane or session id, a pid outside 1..2^31-1, a relative directory. */
export function focusOf(seen: Seen, change: Change): Focus | undefined {
  const pid = parsePid(seen.claudePid);
  if (!seen.pane || !seen.sessionId || pid === undefined) return undefined;
  if (!seen.directory.startsWith("/")) return undefined;

  return {
    agent: "claude-code",
    pane: seen.pane,
    sessionId: seen.sessionId,
    rootSessionId: seen.sessionId,
    directory: seen.directory,
    pid,
    at: seen.at,
    multiplexer: "rex",
    ...change,
  };
}

/** The pid in `text` (hookEnv's CLAUDE_PID): decimal digits with no sign or leading zero, in 1..2^31-1; else undefined. */
export function parsePid(text: string | undefined): number | undefined {
  if (!/^[1-9][0-9]*$/.test(text ?? "")) return undefined;
  const pid = Number(text);
  return pid <= MAX_PID ? pid : undefined;
}

/** `clear` for a load with no `id` and no messages (`{}` or `{ messages: [] }`), else `resume`. */
export function loadSource(load: {
  readonly id?: string;
  readonly messages?: readonly unknown[];
}): Source {
  return load.id === undefined && !load.messages?.length ? "clear" : "resume";
}

/** Whether a `session.end` with `reason` ends the pane's Focus: every reason but `clear`, after which a new session follows. */
export function endsFocus(reason: string): boolean {
  return reason !== "clear";
}
