import { parsePid } from "./focus.ts";

/** The mod's options, validated from its options by parseOptions. */
export type Options = {
  readonly autoOpen: boolean;
  /** The companion's share of the pane's width, in percent. */
  readonly ratio: number;
  readonly command: string;
};

/** The Claude Code process in its Rex pane, which the companion opens beside. */
export type Origin = { readonly pane: string; readonly pid: number; readonly cwd: string };

/** The companion's state, kept in $.state under agent-filetree.companion; keep in sync with types/index.d.ts. */
export type CompanionState = {
  /** The companion's Rex block id while its split is open. */
  readonly block?: string;
  /** Set once autoOpen has fired, so a later session.start in this process doesn't open it again. */
  readonly autoOpened?: boolean;
};

/** One rex run: its stdout on success, or why it failed. */
export type RexResult =
  | { readonly ok: true; readonly stdout: string }
  | { readonly ok: false; readonly detail: string };

/** Runs rex with args; resolves ok: false on any failure and never rejects. */
export type Rex = (args: readonly string[]) => Promise<RexResult>;

/** Runs argv with no shell, as $.process.run does: resolves for any exit, rejects when it can't start or times out. */
export type ProcessRun = (
  argv: readonly string[],
) => Promise<{ readonly exitCode: number; readonly stdout: string; readonly stderr: string }>;

/** What opening or focusing the companion needs from the mod. */
export type CompanionSplit = {
  /** Undefined outside Rex, where there is no pane. */
  readonly origin: Origin | undefined;
  readonly options: Options;
  readonly rex: Rex;
  /** Resolves a command on Claude Code's PATH to an executable path, or undefined. */
  readonly which: (command: string) => Promise<string | undefined>;
  readonly toast: (message: string) => void;
};

/** What a toggle leaves: the state to keep, and the text /filetree answers with, if any. */
export type Toggled = { readonly state: CompanionState; readonly answer?: string };

export const NEEDS_REX = "The file tree needs Rex for now: run Claude Code in a Rex pane.";

export const splitFailed = (detail: string) => `Couldn't open the file tree: ${detail}`;

export const commandMissing = (command: string) =>
  `Couldn't open the file tree: ${command} isn't on PATH.`;

const DEFAULTS: Options = { autoOpen: false, ratio: 35, command: "agent-filetree" };

/** Each option falls back to its default on its own when missing or invalid. */
export function parseOptions(raw: Readonly<Record<string, unknown>>): Options {
  const { autoOpen, ratio, command } = raw;
  return {
    autoOpen: typeof autoOpen === "boolean" ? autoOpen : DEFAULTS.autoOpen,
    ratio:
      typeof ratio === "number" && Number.isInteger(ratio) && ratio >= 1 && ratio <= 99
        ? ratio
        : DEFAULTS.ratio,
    command: typeof command === "string" && command.trim() ? command : DEFAULTS.command,
  };
}

/** The origin for `pane` (REX_BLOCK) and `claudePid` (hookEnv's CLAUDE_PID), or undefined without a pane or a valid pid. */
export function originOf(
  pane: string | undefined,
  claudePid: string | undefined,
  cwd: string,
): Origin | undefined {
  const pid = parsePid(claudePid);
  if (!pane || pid === undefined) return undefined;
  return { pane, pid, cwd };
}

/** A Rex over `run`: stdout on exit 0, else stderr's first non-blank line, else `rex exited <code>`; a rejection's message on a run that can't start. Never rejects. */
export function rexFrom(run: ProcessRun): Rex {
  return async (args) => {
    try {
      const { exitCode, stdout, stderr } = await run(["rex", ...args]);
      if (exitCode === 0) return { ok: true, stdout };
      const line = stderr.split("\n").find((l) => l.trim());
      return { ok: false, detail: line?.trim() ?? `rex exited ${exitCode}` };
    } catch (error: unknown) {
      return { ok: false, detail: error instanceof Error ? error.message : String(error) };
    }
  };
}

/** Resolves `command` with `which` over `run`: the trimmed path on exit 0, else undefined, also when `run` rejects. */
export function whichFrom(run: ProcessRun): (command: string) => Promise<string | undefined> {
  return async (command) => {
    try {
      const { exitCode, stdout } = await run(["which", command]);
      const path = stdout.trim();
      return exitCode === 0 && path ? path : undefined;
    } catch {
      return undefined;
    }
  };
}

/** Whether Rex moves focus to the new split; "unfocused" leaves it on the Claude Code pane. */
type SplitFocus = "focused" | "unfocused";

function splitArgs(origin: Origin, ratio: number, executable: string, focus: SplitFocus): string[] {
  return [
    "split",
    "-b",
    origin.pane,
    "--split",
    "right",
    "--ratio",
    String(ratio),
    ...(focus === "unfocused" ? ["--focus=false"] : []),
    "--cwd",
    origin.cwd,
    "--json",
    "--",
    executable,
    "--pane",
    origin.pane,
    "--parent-pid",
    String(origin.pid),
  ];
}

/** Focuses the open companion, or opens a focused one; outside Rex it only answers NEEDS_REX. */
export async function toggle(split: CompanionSplit, state: CompanionState): Promise<Toggled> {
  if (!split.origin) return { state, answer: NEEDS_REX };

  // ponytail: two toggles in flight can open two splits; any focus failure reads as "already gone", so a transient
  // one opens a second split, and a split that times out after creating its block orphans it; serialize toggles and
  // probe `rex block inspect` if either bites.
  if (state.block && (await split.rex(["block", "focus", state.block])).ok) return { state };

  const block = await open(split, split.origin, "focused");
  return { state: { ...state, block } };
}

/** Opens the companion once per process when autoOpen is on, unfocused and silently outside Rex; returns the state to keep. */
export async function openOnStart(
  split: CompanionSplit,
  state: CompanionState,
): Promise<CompanionState> {
  if (!split.options.autoOpen || !split.origin || state.autoOpened) return state;

  const block = state.block ?? (await open(split, split.origin, "unfocused"));
  return { ...state, autoOpened: true, block };
}

/** Opens a split running the companion; returns its block id, or undefined after toasting why it failed. */
async function open(
  split: CompanionSplit,
  origin: Origin,
  focus: SplitFocus,
): Promise<string | undefined> {
  const executable = await split.which(split.options.command);
  if (!executable) {
    split.toast(commandMissing(split.options.command));
    return undefined;
  }

  const result = await split.rex(splitArgs(origin, split.options.ratio, executable, focus));
  if (!result.ok) {
    split.toast(splitFailed(result.detail));
    return undefined;
  }

  const block = firstBlockId(result.stdout);
  if (!block) split.toast(splitFailed("rex split printed no block id"));
  return block;
}

/** Reads `block_ids[0]` from `rex split --json` output, or undefined when it has none. */
function firstBlockId(stdout: string): string | undefined {
  try {
    const parsed: unknown = JSON.parse(stdout);
    if (typeof parsed !== "object" || parsed === null || !("block_ids" in parsed)) return undefined;
    const ids = parsed.block_ids;
    const id: unknown = Array.isArray(ids) ? ids[0] : undefined;
    return typeof id === "string" ? id : undefined;
  } catch {
    return undefined;
  }
}
