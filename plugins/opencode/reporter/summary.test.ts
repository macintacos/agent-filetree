import { afterEach, describe, expect, test } from "bun:test";
import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Plugin } from "@opencode/plugin/tui";
import { createElement, insert, type JSX, setProp, testRender } from "@opentui/solid";
import { createStore, produce } from "solid-js/store";
import { claimSummary } from "./summary.ts";
import reporter from "./tui.ts";

type Claim = { append: string; render: (input: { sessionID: string }) => JSX.Element };
type StepEvent = { data: { sessionID: string; files?: string[] } };
type Page = {
  data: { type: "assistant"; snapshot?: { files?: string[] } }[];
  cursor: { next?: string | null };
};
type ListInput = Parameters<Plugin.Context["client"]["message"]["list"]>[0];
type ListOptions = Parameters<Plugin.Context["client"]["message"]["list"]>[1];

const MUTED = "#808080";
const FAMILY = ["ses_root", "ses_child"];

const emptyPage: Page = { data: [], cursor: { next: null } };
const pageOf = (files: string[], next: string | null = null): Page => ({
  data: [
    { type: "assistant", snapshot: { files } },
    { type: "assistant" },
    { type: "assistant", snapshot: {} },
  ],
  cursor: { next },
});

/** A TUI plugin context whose memory is a Solid store, as OpenCode's is. */
function fakeContext(
  list: (input: ListInput, options: ListOptions) => Promise<Page> = async () => emptyPage,
) {
  const claims = new Set<Claim>();
  const listeners = new Map<string, Set<(event: StepEvent) => void>>();
  const requests: ListInput[] = [];
  const toasts: { message: string; variant?: string }[] = [];
  const memories = new Map<string, unknown>();

  const ctx = {
    options: {},
    theme: { text: { muted: MUTED } },
    client: {
      message: {
        list: (input: ListInput, options: ListOptions) => {
          requests.push(input);
          return list(input, options);
        },
      },
    },
    data: {
      on: (type: string, handler: (event: StepEvent) => void) => {
        const handlers = listeners.get(type) ?? new Set();
        listeners.set(type, handlers.add(handler));
        return () => handlers.delete(handler);
      },
      session: {
        family: (id: string) => (FAMILY.includes(id) ? FAMILY : [id]),
        get: () => undefined,
        root: (id: string) => id,
      },
    },
    keymap: { layer: () => {} },
    storage: {
      memory: (key: string, options: { initial: object }) => {
        if (!memories.has(key)) {
          const [store, setStore] = createStore(options.initial);
          memories.set(key, [
            store,
            (mutation: (draft: object) => void) => setStore(produce(mutation)),
          ]);
        }
        return memories.get(key);
      },
    },
    ui: {
      router: { current: () => ({ type: "home" }) },
      slot: (claim: Claim) => {
        claims.add(claim);
        return () => claims.delete(claim);
      },
      toast: { show: (toast: { message: string }) => toasts.push(toast) },
    },
  };

  return {
    // The fake holds only the members the reporter uses.
    ctx: ctx as unknown as Plugin.Context,
    claims,
    requests,
    toasts,
    emit: (type: string, data: StepEvent["data"]) => {
      for (const handler of listeners.get(type) ?? []) handler({ data });
    },
    listenerCount: () => [...listeners.values()].reduce((sum, set) => sum + set.size, 0),
  };
}

const cleanups: (() => void)[] = [];
afterEach(() => {
  for (const cleanup of cleanups.splice(0)) cleanup();
});

/** The sidebar's rows with `line` drawn in the slot. */
const showing = (line: string) => ["above", "", line, "", "below"];
const showingNothing = ["above", "", "below"];

/** Draws the claimed slot between two lines, spaced as OpenCode's sidebar spaces its sections, and reads the rows back. */
async function sidebar(claims: Set<Claim>, sessionID = "ses_root") {
  const line = (content: string) => {
    const text = createElement("text");
    insert(text, content);
    return text;
  };
  const setup = await testRender(
    () => {
      const box = createElement("box");
      setProp(box, "gap", 1);
      insert(box, [
        line("above"),
        ...[...claims].map((claim) => claim.render({ sessionID })),
        line("below"),
      ]);
      return box;
    },
    { width: 40, height: 6 },
  );
  cleanups.push(() => setup.renderer.destroy());

  const rows = async () => {
    await Bun.sleep(0);
    await setup.renderOnce();
    const drawn = setup.captureCharFrame().split("\n");
    return drawn
      .map((row) => row.trimEnd())
      .join("\n")
      .trimEnd()
      .split("\n");
  };
  return { rows, spans: () => setup.captureSpans() };
}

describe("claimSummary", () => {
  test("counts each path the session family touched once", async () => {
    const { ctx, claims, emit } = fakeContext();
    claimSummary(ctx);
    emit("session.step.ended", { sessionID: "ses_root", files: ["a.rs", "b.rs"] });
    emit("session.step.ended", { sessionID: "ses_child", files: ["b.rs", "c.rs"] });
    emit("session.step.ended", { sessionID: "ses_other", files: ["d.rs"] });

    const { rows } = await sidebar(claims);
    expect(await rows()).toEqual(showing("3 files touched"));
  });

  test("redraws as steps end or fail", async () => {
    const { ctx, claims, emit } = fakeContext();
    claimSummary(ctx);
    const { rows } = await sidebar(claims);

    expect(await rows()).toEqual(showingNothing);
    emit("session.step.ended", { sessionID: "ses_root", files: ["a.rs"] });
    expect(await rows()).toEqual(showing("1 file touched"));
    emit("session.step.failed", { sessionID: "ses_root", files: ["b.rs"] });
    expect(await rows()).toEqual(showing("2 files touched"));
    emit("session.step.ended", { sessionID: "ses_root" });
    expect(await rows()).toEqual(showing("2 files touched"));
  });

  test("draws in the theme's muted colour", async () => {
    const { ctx, claims, emit } = fakeContext();
    claimSummary(ctx);
    emit("session.step.ended", { sessionID: "ses_root", files: ["a.rs"] });
    const { rows, spans } = await sidebar(claims);
    await rows();

    const span = spans()
      .lines.flatMap((line) => line.spans)
      .find(({ text }) => text.includes("touched"));
    expect(span?.fg.toInts()).toEqual([0x80, 0x80, 0x80, 0xff]);
  });

  test("adds every page of each family session's history, asked for once", async () => {
    const { ctx, claims, requests, emit } = fakeContext(async ({ sessionID, cursor }) => {
      if (sessionID === "ses_child") return pageOf(["c.rs"]);
      return cursor ? pageOf(["a.rs", "b.rs"]) : pageOf(["a.rs"], "page-2");
    });
    claimSummary(ctx);
    const { rows } = await sidebar(claims);
    await rows();
    emit("session.step.ended", { sessionID: "ses_root", files: ["d.rs"] });

    expect(await rows()).toEqual(showing("4 files touched"));
    const firstPageQuery = { type: "assistant", order: "desc", limit: 50 } as const;
    expect(requests).toHaveLength(3);
    expect(requests).toContainEqual({ sessionID: "ses_root", ...firstPageQuery });
    expect(requests).toContainEqual({ sessionID: "ses_child", ...firstPageQuery });
    // A later page sends the cursor in place of the order.
    expect(requests).toContainEqual({
      sessionID: "ses_root",
      type: "assistant",
      limit: 50,
      cursor: "page-2",
    });
  });

  test.each(["session.step.ended", "session.step.failed"])(
    "keeps the live count when the history fails, and reads it again on %s",
    async (type) => {
      let failing = true;
      const { ctx, claims, requests, emit } = fakeContext(async ({ sessionID }) => {
        if (failing) throw new Error("connection refused");
        return sessionID === "ses_root" ? pageOf(["old.rs"]) : emptyPage;
      });
      claimSummary(ctx);
      emit("session.step.ended", { sessionID: "ses_root", files: ["a.rs"] });
      const { rows } = await sidebar(claims);
      expect(await rows()).toEqual(showing("1 file touched"));

      failing = false;
      emit(type, { sessionID: "ses_root" });
      await rows();
      expect(await rows()).toEqual(showing("2 files touched"));

      emit(type, { sessionID: "ses_root" });
      await rows();
      expect(requests).toHaveLength(4);
    },
  );

  test("waits for a step event before it reads a failed history again", async () => {
    const { ctx, claims, requests } = fakeContext(async ({ sessionID, cursor }) => {
      // Uneven answers: one session's page lands after the other's failure.
      await Bun.sleep(cursor ? 1 : sessionID === "ses_child" ? 30 : 10);
      if (cursor) throw new Error("connection refused");
      return pageOf([`${sessionID}.rs`], "page-2");
    });
    claimSummary(ctx);
    const { rows } = await sidebar(claims);
    await Bun.sleep(150);

    expect(await rows()).toEqual(showing("2 files touched"));
    expect(requests).toHaveLength(4);
  });

  test("warns once, however many history reads fail", async () => {
    const { ctx, claims, requests, toasts, emit } = fakeContext(async () => {
      throw new Error("connection refused");
    });
    claimSummary(ctx);
    const { rows } = await sidebar(claims);
    await rows();
    emit("session.step.ended", { sessionID: "ses_root" });
    await rows();

    expect(requests).toHaveLength(4);
    expect(toasts).toEqual([
      { message: expect.stringContaining("connection refused"), variant: "warning" },
    ]);
  });

  test("its undo function cancels the history reads in progress", async () => {
    const cancelled: string[] = [];
    const rootPage = Promise.withResolvers<Page>();
    const childPage = Promise.withResolvers<Page>();
    const { ctx, claims, requests, toasts } = fakeContext(
      async ({ sessionID, cursor }, options) => {
        if (cursor) return emptyPage;
        options?.signal?.addEventListener("abort", () => {
          cancelled.push(sessionID);
          // The root's page is already on its way, so it arrives despite the abort.
          if (sessionID === "ses_child") childPage.reject(options.signal?.reason);
        });
        return sessionID === "ses_root" ? rootPage.promise : childPage.promise;
      },
    );
    const undo = claimSummary(ctx);
    const { rows } = await sidebar(claims);
    undo();
    rootPage.resolve(pageOf(["a.rs"], "page-2"));

    expect(await rows()).toEqual(showingNothing);
    expect(cancelled.toSorted()).toEqual(["ses_child", "ses_root"]);
    expect(requests).toHaveLength(2);
    expect(toasts).toEqual([]);
  });

  test("its undo function frees the slot and stops listening", () => {
    const { ctx, claims, listenerCount } = fakeContext();
    const undo = claimSummary(ctx);
    expect([claims.size, listenerCount()]).toEqual([1, 2]);
    undo();
    expect([claims.size, listenerCount()]).toEqual([0, 0]);
  });
});

describe("the reporter's setup", () => {
  /** Runs `setup` with `REX_BLOCK` set to `pane` and `state`, a scratch directory unless given, as the state directory. */
  async function setUp(
    ctx: Plugin.Context,
    pane: string | undefined,
    state = mkdtempSync(join(tmpdir(), "aft-")),
  ) {
    const previousEnv = {
      REX_BLOCK: process.env.REX_BLOCK,
      XDG_STATE_HOME: process.env.XDG_STATE_HOME,
    };
    const setEnv = (values: Record<string, string | undefined>) => {
      for (const [name, value] of Object.entries(values)) {
        if (value === undefined) delete process.env[name];
        else process.env[name] = value;
      }
    };
    cleanups.push(() => rmSync(state, { recursive: true, force: true }));

    setEnv({ REX_BLOCK: pane, XDG_STATE_HOME: state });
    try {
      return { state, undo: await reporter.setup(ctx) };
    } finally {
      setEnv(previousEnv);
    }
  }

  test("counts outside Rex too, until it is undone", async () => {
    const { ctx, claims, listenerCount } = fakeContext();
    const { undo } = await setUp(ctx, undefined);
    expect(claims.size).toBe(1);
    await undo?.();
    expect([claims.size, listenerCount()]).toEqual([0, 0]);
  });

  test("undoes the summary along with Focus in Rex", async () => {
    const { ctx, claims, listenerCount } = fakeContext();
    const { undo } = await setUp(ctx, "block:1");
    expect(claims.size).toBe(1);
    await undo?.();
    expect([claims.size, listenerCount()]).toEqual([0, 0]);
  });

  test("claims nothing when the Focus channel can't open", async () => {
    const { ctx, claims, listenerCount } = fakeContext();
    const tooLongForASocket = join(tmpdir(), "x".repeat(104));
    await expect(setUp(ctx, "block:1", tooLongForASocket)).rejects.toThrow("too long");
    expect([claims.size, listenerCount()]).toEqual([0, 0]);
  });

  test("publishes Focus on an OpenCode without slots", async () => {
    const { ctx, toasts } = fakeContext();
    Reflect.deleteProperty(ctx.ui, "slot");
    const { state, undo } = await setUp(ctx, "block:1");

    const dir = join(state, "agent-filetree");
    const file = readdirSync(dir).find((name) => name.endsWith(".json")) ?? "missing";
    expect(JSON.parse(readFileSync(join(dir, file), "utf8"))).toMatchObject({ pane: "block:1" });
    expect(toasts).toHaveLength(1);
    await undo?.();
  });
});
