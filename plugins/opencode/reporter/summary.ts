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
  const failed = new Set<string>();
  const controller = new AbortController();
  const { signal } = controller;
  let warned = false;

  const add = (sessionID: string, files: readonly string[] = []) => {
    const known = touched.files[sessionID] ?? [];
    const all = new Set([...known, ...files]);
    if (all.size === known.length) return;

    setTouched((draft) => {
      draft.files[sessionID] = [...all];
    });
  };

  const warnOnce = (error: unknown) => {
    if (warned) return;
    warned = true;

    const detail = error instanceof Error ? error.message : String(error);
    ctx.ui.toast.show({
      message: `Couldn't read the session's earlier file changes, so the sidebar's count may be low: ${detail}`,
      variant: "warning",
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
          { signal },
        );
        if (signal.aborted) return;

        add(
          sessionID,
          page.data.flatMap((message) =>
            message.type === "assistant" ? (message.snapshot?.files ?? []) : [],
          ),
        );
        cursor = page.data.length > 0 ? page.cursor.next : undefined;
      } while (cursor);
    } catch (error) {
      if (signal.aborted) return;
      failed.add(sessionID);
      warnOnce(error);
    }
  };

  const loadFamily = (sessionID: string) => {
    for (const id of ctx.data.session.family(sessionID)) void loadHistory(id);
  };

  const countFor = (sessionID: string) =>
    new Set(ctx.data.session.family(sessionID).flatMap((id) => touched.files[id] ?? [])).size;

  // Only a step retries a failed read, so a server that keeps failing is never asked in a loop.
  const onStep = ({ data }: { data: { sessionID: string; files?: readonly string[] } }) => {
    add(data.sessionID, data.files);

    const retries = [...failed];
    failed.clear();
    for (const id of retries) {
      asked.delete(id);
      void loadHistory(id);
    }
  };

  const undos = [
    ctx.ui.slot({
      append: "sidebar.content",
      render: (input) => {
        effect(() => loadFamily(input.sessionID));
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
    ctx.data.on("session.step.ended", onStep),
    ctx.data.on("session.step.failed", onStep),
    () => controller.abort(),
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
