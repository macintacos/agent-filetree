import type { Plugin } from "@opencode/plugin/tui";
import { createElement, effect, insert, type JSX, setProp } from "@opentui/solid";
import { createComponent, createMemo, Show } from "solid-js";

/** Held in ctx.storage.memory under "agent-filetree-summary": the paths each session's steps changed. */
type Touched = { files: Record<string, string[]> };

const PAGE = { type: "assistant", limit: 50 } as const;

/** Shows how many files the session family touched in OpenCode's sidebar. Returns the function that removes it. */
export function claimSummary(ctx: Plugin.Context): () => void {
  const [touched, setTouched] = ctx.storage.memory<Touched>("agent-filetree-summary", {
    initial: { files: {} },
  });
  const asked = new Set<string>();

  const add = (sessionID: string, files: readonly string[] = []) => {
    if (files.length === 0) return;
    setTouched((draft) => {
      draft.files[sessionID] = [...new Set([...(draft.files[sessionID] ?? []), ...files])];
    });
  };

  // ponytail: reads the session's whole history, 50 messages a page; cap the pages if a long session makes it slow.
  const loadHistory = async (sessionID: string) => {
    if (asked.has(sessionID)) return;
    asked.add(sessionID);

    try {
      let cursor: string | null | undefined;
      do {
        const page = await ctx.client.message.list(
          cursor ? { sessionID, ...PAGE, cursor } : { sessionID, ...PAGE, order: "desc" },
        );
        for (const message of page.data) {
          if (message.type === "assistant") add(sessionID, message.snapshot?.files);
        }
        cursor = page.data.length > 0 ? page.cursor.next : undefined;
      } while (cursor);
    } catch {
      // The live count stands, and the next count asks again.
      asked.delete(sessionID);
    }
  };

  const countFor = (sessionID: string) => {
    const family = ctx.data.session.family(sessionID);
    for (const id of family) void loadHistory(id);
    return new Set(family.flatMap((id) => touched.files[id] ?? [])).size;
  };

  const undos = [
    ctx.ui.slot({
      append: "sidebar.content",
      render: (input) => {
        const count = createMemo(() => countFor(input.sessionID));
        return createComponent(Show, {
          keyed: true,
          // An empty box would still take the sidebar's gap, so at zero there is no element at all.
          get when() {
            return count() > 0;
          },
          get children() {
            return summaryLine(ctx, count);
          },
        });
      },
    }),
    ctx.data.on("session.step.ended", ({ data }) => add(data.sessionID, data.files)),
    ctx.data.on("session.step.failed", ({ data }) => add(data.sessionID, data.files)),
  ];
  return () => {
    for (const undo of undos) undo();
  };
}

function summaryLine(ctx: Plugin.Context, count: () => number): JSX.Element {
  const text = createElement("text");
  effect(() => setProp(text, "fg", ctx.theme.text.muted));
  insert(text, () => `${count()} ${count() === 1 ? "file" : "files"} touched`);
  return text;
}
