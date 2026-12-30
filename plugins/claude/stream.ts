/** A piece of a model's response, as far as the reader looks at it; Claude Code's TurnStepChunk. */
export type Piece =
  | { readonly kind: "tool"; readonly index: number; readonly id: string; readonly name: string }
  | { readonly kind: "input"; readonly index: number; readonly json: string }
  | { readonly kind: "text" | "thinking" | "stop" | "engine" };

/** A call the model is still writing, with the one argument that is whole: the file it is on. */
export type NamedCall = {
  readonly tool_name: string;
  readonly tool_use_id: string;
  readonly tool_input: Readonly<Record<string, string>>;
};

/** What the companion's hook is told, less the session and its folder. */
export type Report =
  | (NamedCall & { readonly hook_event_name: "PreToolUse"; readonly agent_id?: string })
  | { readonly hook_event_name: "Stop" };

/** One response's stream; Claude Code's HookStream. */
export type Chunks<C, R> = AsyncIterable<C> & {
  /** What the stream returned, once it is read to its end. */
  readonly result: Promise<R>;
};

/**
 * An argument that names a file. `whole` finds its string in the start of a JSON object, once all
 * of it has come. Text inside another string never matches, because its quotes are escaped.
 */
type FileArgument = { readonly name: string; readonly whole: RegExp };

const FILE_PATH: FileArgument = {
  name: "file_path",
  whole: /"file_path"\s*:\s*("(?:[^"\\]|\\.)*")/s,
};

/** The argument that names the file, for each tool whose other arguments can take long to write. */
const FILE_ARGUMENTS: Readonly<Record<string, FileArgument>> = {
  Read: FILE_PATH,
  Edit: FILE_PATH,
  Write: FILE_PATH,
  NotebookEdit: { name: "notebook_path", whole: /"notebook_path"\s*:\s*("(?:[^"\\]|\\.)*")/s },
};

/**
 * A reader for one response; make a new one for each. Given its pieces in the order they come, it
 * answers the call that a piece belongs to, once: with the piece that ends its file's name. Never
 * throws.
 */
export function callReader(): (piece: Piece) => NamedCall | undefined {
  const unread = new Map<
    number,
    { id: string; name: string; argument: FileArgument; json: string }
  >();

  return (piece) => {
    switch (piece.kind) {
      case "tool": {
        const argument = FILE_ARGUMENTS[piece.name];
        if (argument) {
          unread.set(piece.index, { id: piece.id, name: piece.name, argument, json: "" });
        }
        return undefined;
      }

      case "input": {
        const pending = unread.get(piece.index);
        if (!pending) return undefined;

        pending.json += piece.json;
        const fileLiteral = pending.json.match(pending.argument.whole)?.[1];
        if (fileLiteral === undefined) return undefined;

        // One that can't be parsed is given up too: Claude Code's own hook still reports the call.
        unread.delete(piece.index);
        const file = parsedString(fileLiteral);
        if (file === undefined) return undefined;

        const { id, name, argument } = pending;
        return { tool_name: name, tool_use_id: id, tool_input: { [argument.name]: file } };
      }

      default:
        return undefined;
    }
  };
}

/** The string that `json` holds; undefined when the model wrote one that isn't JSON. */
function parsedString(json: string): string | undefined {
  try {
    return JSON.parse(json) as string;
  } catch {
    return undefined;
  }
}

/**
 * Passes a response on unchanged, and calls `tell` with each call in it as soon as the call's file
 * is known. `agentId` is the subagent whose response it is. `tell` owns its failures: one that
 * throws takes nothing from the response.
 */
export async function* reportCalls<C extends Piece, R>(
  chunks: Chunks<C, R>,
  agentId: string | undefined,
  tell: (report: Report) => void,
): AsyncGenerator<C, R> {
  const agent = agentId === undefined ? {} : { agent_id: agentId };
  const read = callReader();

  for await (const chunk of chunks) {
    const call = read(chunk);
    if (call) {
      try {
        tell({ hook_event_name: "PreToolUse", ...call, ...agent });
      } catch {}
    }
    yield chunk;
  }

  return chunks.result;
}

/**
 * The report that a turn is over, which ends every call still running. Claude Code runs its own
 * `Stop` hook on an answer only, and a subagent's end is not its session's.
 */
export function endOfTurn(turn: {
  readonly agentId?: string;
  readonly reason: string;
}): Report | undefined {
  const isUnreported = turn.agentId === undefined && turn.reason !== "answer";
  return isUnreported ? { hook_event_name: "Stop" } : undefined;
}
