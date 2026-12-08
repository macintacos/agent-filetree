import type { Origin } from "./focus.ts";

/** The reporter's plugin options, validated from ctx.options by parseOptions. */
export type Options = {
  readonly autoOpen: boolean;
  /** The companion's share of the pane's width, in percent. */
  readonly ratio: number;
  readonly command: string;
};

/** Held in ctx.storage.memory under "agent-filetree-companion". */
export type CompanionState = {
  /** The companion's Rex block id while its split is open. */
  block?: string;
  /** Set once autoOpen has fired, so a hot reload's setup doesn't open it again. */
  autoOpened?: boolean;
};

/** One rex run: its stdout on success, or why it failed. */
export type RexResult =
  | { readonly ok: true; readonly stdout: string }
  | { readonly ok: false; readonly detail: string };

/** Runs rex with args; resolves ok: false on any failure and never rejects. */
export type Rex = (args: readonly string[]) => Promise<RexResult>;

/** The part of OpenCode's ToastOptions the toggle sets; ctx.ui.toast.show accepts it. */
export type Toast = {
  readonly message: string;
  readonly variant: "warning" | "error";
};

/** What toggling the companion needs from the TUI. */
export type CompanionSplit = {
  /** The TUI process; undefined outside Rex, where there is no pane. */
  readonly origin: Origin | undefined;
  readonly options: Options;
  readonly rex: Rex;
  /** Resolves a command on the TUI's PATH to an executable path, or null. */
  readonly which: (command: string) => string | null;
  readonly toast: (toast: Toast) => void;
  /** The live ctx.storage.memory store: it reflects setState at once, and the host is reused across toggles. */
  readonly state: Readonly<CompanionState>;
  readonly setState: (mutation: (draft: CompanionState) => void) => void;
};

export const NEEDS_REX = "The file tree needs Rex for now: run OpenCode in a Rex pane.";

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

/** Whether Rex moves focus to the new split; "unfocused" leaves it on the OpenCode pane. */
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

/** Focuses the companion's split when one is open, and opens a focused one otherwise. Outside Rex it only shows a warning toast. */
export async function toggle(split: CompanionSplit): Promise<void> {
  if (!split.origin) {
    split.toast({ message: NEEDS_REX, variant: "warning" });
    return;
  }

  // ponytail: two toggles in flight can open two splits; any focus failure reads as "already gone", so a transient
  // one opens a second split, and a split that times out after creating its block orphans it; serialize toggles and
  // probe `rex block inspect` if either bites.
  const block = split.state.block;
  if (block) {
    if ((await split.rex(["block", "focus", block])).ok) return;
    split.setState((draft) => {
      draft.block = undefined;
    });
  }

  await open(split, split.origin, "focused");
}

/** Opens the companion once per TUI when autoOpen is on, silently outside Rex. */
export async function openOnStart(split: CompanionSplit): Promise<void> {
  if (!split.options.autoOpen || !split.origin || split.state.autoOpened) return;

  split.setState((draft) => {
    draft.autoOpened = true;
  });

  if (!split.state.block) await open(split, split.origin, "unfocused");
}

async function open(split: CompanionSplit, origin: Origin, focus: SplitFocus): Promise<void> {
  const executable = split.which(split.options.command);
  if (!executable) {
    split.toast({ message: commandMissing(split.options.command), variant: "error" });
    return;
  }

  const result = await split.rex(splitArgs(origin, split.options.ratio, executable, focus));
  if (!result.ok) {
    split.toast({ message: splitFailed(result.detail), variant: "error" });
    return;
  }

  const block = firstBlockId(result.stdout);
  if (!block) {
    split.toast({ message: splitFailed("rex split printed no block id"), variant: "error" });
    return;
  }

  split.setState((draft) => {
    draft.block = block;
  });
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
