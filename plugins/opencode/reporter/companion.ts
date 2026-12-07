export interface Options {
  readonly autoOpen: boolean;
  readonly ratio: number;
  readonly command: string;
}

/** Held in ctx.storage.memory under "agent-filetree-companion". */
export interface CompanionState {
  block?: string;
  autoOpened?: boolean;
}

export type Rex = (
  args: readonly string[],
) => Promise<{ readonly ok: boolean; readonly stdout: string }>;

export interface Toast {
  readonly message: string;
  readonly variant: "warning" | "error";
}

export interface CompanionSplit {
  readonly pane: string | undefined;
  readonly pid: number;
  readonly cwd: string;
  readonly options: Options;
  readonly rex: Rex;
  readonly toast: (toast: Toast) => void;
  readonly state: Readonly<CompanionState>;
  readonly setState: (mutation: (draft: CompanionState) => void) => void;
}

export const NEEDS_REX = "The file tree needs Rex for now: run OpenCode in a Rex pane.";
export const SPLIT_FAILED = "Couldn't open the file tree: rex split failed.";

const DEFAULTS: Options = { autoOpen: false, ratio: 30, command: "agent-filetree" };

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

export function splitArgs(pane: string, pid: number, cwd: string, options: Options): string[] {
  return [
    "split",
    "-b",
    pane,
    "--split",
    "right",
    "--ratio",
    String(options.ratio),
    "--focus=false",
    "--cwd",
    cwd,
    "--json",
    "--",
    options.command,
    "--pane",
    pane,
    "--parent-pid",
    String(pid),
  ];
}

/** Closes the companion's split when one is open, and opens one otherwise. */
export async function toggle(split: CompanionSplit): Promise<void> {
  // ponytail: two toggles in flight can open two splits, and any close failure reads as "already gone",
  // so a transient one orphans a live split; serialize toggles and probe `rex block inspect` if either bites.
  if (!split.pane) {
    split.toast({ message: NEEDS_REX, variant: "warning" });
    return;
  }

  const block = split.state.block;
  if (block) {
    split.setState((draft) => {
      draft.block = undefined;
    });
    if ((await split.rex(["block", "close", block])).ok) return;
  }

  await open(split, split.pane);
}

/** Opens the companion once per TUI when autoOpen is on, silently outside Rex. */
export async function openOnStart(split: CompanionSplit): Promise<void> {
  if (!split.options.autoOpen || !split.pane || split.state.autoOpened) return;

  split.setState((draft) => {
    draft.autoOpened = true;
  });

  if (!split.state.block) await open(split, split.pane);
}

async function open(split: CompanionSplit, pane: string): Promise<void> {
  const result = await split.rex(splitArgs(pane, split.pid, split.cwd, split.options));
  const block = result.ok ? firstBlockId(result.stdout) : undefined;
  if (!block) {
    split.toast({ message: SPLIT_FAILED, variant: "error" });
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
