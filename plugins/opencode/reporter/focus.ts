import type { Plugin } from "@opencode/plugin/tui";

type Route = ReturnType<Plugin.Context["ui"]["router"]["current"]>;

/** The part of the TUI's session data the reporter reads; `ctx.data.session` satisfies it. */
export type Sessions = {
  get(sessionID: string): { readonly location: { readonly directory: string } } | undefined;
  root(sessionID: string): string;
};

export type Focus = {
  readonly agent: "opencode";
  readonly pane: string;
  readonly sessionId: string | null;
  readonly rootSessionId: string | null;
  readonly directory: string;
  readonly pid: number;
  readonly at: number;
  readonly multiplexer: "rex";
};

/** What the pane shows: a Focus before it is stamped with the time it was published. */
export type View = Omit<Focus, "at">;

/** The publishing TUI process, fixed for its lifetime. */
export type Origin = { readonly pane: string; readonly pid: number; readonly cwd: string };

export function viewOf(route: Route, sessions: Sessions, origin: Origin): View {
  const sessionId = route.type === "session" ? route.sessionID : null;
  const session = sessionId === null ? undefined : sessions.get(sessionId);
  return {
    agent: "opencode",
    pane: origin.pane,
    sessionId,
    rootSessionId: sessionId === null ? null : sessions.root(sessionId),
    directory: session?.location.directory ?? origin.cwd,
    pid: origin.pid,
    multiplexer: "rex",
  };
}

export function sameView(a: View, b: View): boolean {
  return (
    a.sessionId === b.sessionId &&
    a.rootSessionId === b.rootSessionId &&
    a.directory === b.directory
  );
}
