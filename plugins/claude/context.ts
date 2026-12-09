import { parsePid } from "./focus.ts";

/**
 * A `prompt.compose` section, as the engine's PromptComposeSection, which this checked project
 * can't import.
 */
export type Section = { readonly id: string; readonly text: string; readonly scope: "session" };

/** `<stateDir>/claude/<sessionId>.context`, or undefined when the id is not a plain id. */
export function contextFile(stateDir: string, sessionId: string): string | undefined {
  // keep in sync with the Rust writer; tests/fixtures/contracts/context-files.jsonl pins the
  // path and the id rule
  return /^[A-Za-z0-9_-]+$/.test(sessionId) ? `${stateDir}/claude/${sessionId}.context` : undefined;
}

/**
 * The section for `raw`, the context file's text: everything after its pid line, while
 * `isAlive(pid)`; undefined for no file, a malformed pid line, empty text or a dead pid.
 */
export async function contextSection(
  raw: string | undefined,
  isAlive: (pid: number) => Promise<boolean>,
): Promise<Section | undefined> {
  if (raw === undefined) return undefined;

  // keep in sync with the Rust writer; tests/fixtures/contracts/context-files.jsonl pins
  // "<pid>\n<text>"
  const newline = raw.indexOf("\n");
  if (newline < 0) return undefined;

  const pid = parsePid(raw.slice(0, newline));
  const text = raw.slice(newline + 1);
  if (pid === undefined || !text) return undefined;

  return (await isAlive(pid))
    ? { id: "agent-filetree:context", text, scope: "session" }
    : undefined;
}
