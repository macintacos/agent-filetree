import { execFile } from "node:child_process";
import { homedir } from "node:os";
import type { Plugin } from "@opencode/plugin/tui";
import { channelPaths, openChannel, stateDir } from "./channel.ts";
import {
  type CompanionSplit,
  type CompanionState,
  openOnStart,
  parseOptions,
  type Rex,
  toggle,
} from "./companion.ts";
import { type Focus, sameView, viewOf } from "./focus.ts";

const POLL_MS = 100;

// Async: rex split can take seconds, and a sync spawn would freeze the TUI.
const runRex: Rex = (args) =>
  new Promise((resolve) => {
    execFile("rex", args, (error, stdout, stderr) => {
      if (!error) return resolve({ ok: true, stdout });
      const firstLine = stderr.split("\n").find((line) => line.trim());
      resolve({ ok: false, detail: firstLine?.trim() ?? error.message });
    });
  });

export default {
  id: "agent-filetree-reporter",
  async setup(ctx) {
    const pane = process.env.REX_BLOCK;
    const origin = pane ? { pane, pid: process.pid, cwd: process.cwd() } : undefined;
    const [companionState, setCompanionState] = ctx.storage.memory<CompanionState>(
      "agent-filetree-companion",
      { initial: {} },
    );
    const split = {
      origin,
      options: parseOptions(ctx.options),
      rex: runRex,
      which: (command) => Bun.which(command),
      toast: (toast) => ctx.ui.toast.show(toast),
      state: companionState,
      setState: setCompanionState,
    } satisfies CompanionSplit;
    ctx.keymap.layer(() => ({
      mode: "global",
      commands: [
        {
          id: "agent-filetree.toggle",
          title: "Toggle file tree",
          description: "Open or focus the file tree beside this pane",
          palette: true,
          slash: { name: "filetree" },
          bind: "<leader>d",
          run: () => toggle(split),
        },
      ],
    }));
    void openOnStart(split);

    // Only Focus needs Rex; the command above registers everywhere so it can toast outside Rex.
    if (!origin) return;

    const [memory, setMemory] = ctx.storage.memory<{ last?: Focus }>("agent-filetree-reporter", {
      initial: {},
    });
    const paths = channelPaths(stateDir(process.env.XDG_STATE_HOME, homedir()), origin.pane);
    const channel = await openChannel(paths, () => memory.last);

    const publishIfChanged = () => {
      const view = viewOf(ctx.ui.router.current(), ctx.data.session, origin);
      if (memory.last && sameView(memory.last, view)) return;
      const focus = { ...view, at: Date.now() };
      setMemory((draft) => {
        draft.last = focus;
      });
      channel.publish(focus);
    };

    publishIfChanged();
    const timer = setInterval(publishIfChanged, POLL_MS);
    const offSessionCreated = ctx.data.on("session.created", publishIfChanged);

    return () => {
      clearInterval(timer);
      offSessionCreated();
      channel.close();
    };
  },
} satisfies Plugin.Definition;
