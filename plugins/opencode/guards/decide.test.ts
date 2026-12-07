import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { decide, type Evaluation, type Scope } from "./decide.ts";
import type { GuardList } from "./guard-file.ts";
import { type RealPath, realpathDeep } from "./paths.ts";

let home: RealPath;
let state: RealPath;
let root: RealPath;
let scope: Scope;
let guards: GuardList;

beforeEach(() => {
  home = realpathDeep(mkdtempSync(join(tmpdir(), "guards-home-")));
  state = realpathDeep(mkdtempSync(join(tmpdir(), "guards-state-")));
  mkdirSync(join(home, "proj", "src", "secret"), { recursive: true });
  root = realpathDeep(join(home, "proj"));
  mkdirSync(join(root, "notes"));
  writeFileSync(join(root, "src", "secret", "plan.txt"), "plum");
  writeFileSync(join(root, "src", "secretary.txt"), "");
  writeFileSync(join(root, "src", "open.txt"), "");
  symlinkSync(join(root, "src", "secret"), join(root, "alias"));
  scope = {
    directory: root,
    root,
    pathCase: "sensitive",
    guardDir: realpathDeep(join(state, "agent-filetree", "guards")),
    home,
  };
  guards = { paths: ["src/secret", "notes/Plan.md"] };
});

afterEach(() => {
  rmSync(home, { recursive: true, force: true });
  rmSync(state, { recursive: true, force: true });
});

function check(action: string, ...resources: string[]) {
  const evaluation: Evaluation = { action, resources, effect: "allow" };
  return decide(evaluation, scope, guards);
}

describe("edit", () => {
  test("denies a guarded file, naming its worktree-relative path", () => {
    const decision = check("edit", "src/secret/plan.txt");
    expect(decision?.effect).toBe("deny");
    expect(decision?.message).toStartWith("agent-filetree: src/secret/plan.txt is guarded");
  });

  test("denies a not-yet-existing file under a guard", () => {
    expect(check("edit", "src/secret/a/b/new.txt")?.effect).toBe("deny");
  });

  test("denies through a symlink, naming the resolved path", () => {
    const decision = check("edit", "alias/new.txt");
    expect(decision?.effect).toBe("deny");
    expect(decision?.message).toContain("src/secret/new.txt");
  });

  test("denies an absolute resource", () => {
    expect(check("edit", join(root, "src", "secret", "x"))?.effect).toBe("deny");
  });

  test("denies when any resource is guarded", () => {
    expect(check("edit", "src/open.txt", "src/secret/plan.txt")?.effect).toBe("deny");
  });

  test("resolves resources against the session's directory", () => {
    scope = { ...scope, directory: join(root, "src") };
    expect(check("edit", "secret/x")?.effect).toBe("deny");
  });

  test("matches whole segments only", () => {
    expect(check("edit", "src/secretary.txt")).toBeUndefined();
  });

  test("makes no decision for an unguarded file", () => {
    expect(check("edit", "src/open.txt")).toBeUndefined();
  });

  test("makes no decision outside the worktree", () => {
    expect(check("edit", join(root, "..", "outside.txt"))).toBeUndefined();
  });
});

describe("guarded symlink", () => {
  test("denies an edit naming a guarded file symlink", () => {
    writeFileSync(join(root, "AGENTS.md"), "");
    symlinkSync(join(root, "AGENTS.md"), join(root, "CLAUDE.md"));
    guards = { paths: ["CLAUDE.md"] };
    expect(check("edit", "CLAUDE.md")?.effect).toBe("deny");
  });

  test("denies an edit under a guarded directory symlink", () => {
    mkdirSync(join(root, "docs"));
    symlinkSync(join(root, "src", "secret"), join(root, "docs", "link"));
    guards = { paths: ["docs/link"] };
    expect(check("edit", "docs/link/x")?.effect).toBe("deny");
  });

  test("denies an edit naming a guarded symlink to outside the worktree, by absolute path", () => {
    writeFileSync(join(home, "config.json"), "");
    symlinkSync(join(home, "config.json"), join(root, "config.json"));
    guards = { paths: ["config.json"] };
    const decision = check("edit", "config.json");
    expect(decision?.effect).toBe("deny");
    expect(decision?.message).toStartWith(
      `agent-filetree: ${join(home, "config.json")} is guarded`,
    );
  });

  test("asks before a shell command naming a guarded file symlink", () => {
    writeFileSync(join(root, "AGENTS.md"), "");
    symlinkSync(join(root, "AGENTS.md"), join(root, "CLAUDE.md"));
    guards = { paths: ["CLAUDE.md"] };
    expect(check("shell", "cat CLAUDE.md")?.effect).toBe("ask");
  });
});

describe("case", () => {
  test("folds case when the volume ignores it", () => {
    scope = { ...scope, pathCase: "insensitive" };
    expect(check("edit", "notes/plan.md")?.effect).toBe("deny");
  });

  test("keeps case when the volume honours it", () => {
    expect(check("edit", "notes/plan.md")).toBeUndefined();
  });
});

describe("NFC", () => {
  test("matches a decomposed resource against a composed guard", () => {
    guards = { paths: ["caf\u00e9"] };
    expect(check("edit", "cafe\u0301/menu.txt")?.effect).toBe("deny");
  });
});

describe("shell", () => {
  test("asks before a command naming a guarded file", () => {
    const decision = check("shell", "cat src/secret/plan.txt");
    expect(decision?.effect).toBe("ask");
    expect(decision?.message).toStartWith("agent-filetree: src/secret/plan.txt is guarded");
  });

  test("asks before a redirect into a guard", () => {
    expect(check("shell", "printf 'x' > src/secret/new.txt")?.effect).toBe("ask");
  });

  test.each([
    'cmd --out="src/secret/x"',
    'PLAN="src/secret/plan.txt"',
    'cat src/"secret"/plan.txt',
    "cat 'src'/secret/plan.txt",
    "cat src/sec\\ret/plan.txt",
  ])("asks before a quoted or escaped spelling of a guarded path: %s", (command) => {
    expect(check("shell", command)?.effect).toBe("ask");
  });

  test("expands a leading ~/ to the home directory", () => {
    expect(check("shell", "cat ~/proj/src/secret/plan.txt")?.effect).toBe("ask");
  });

  test("makes no decision for a directory holding a guard or a lookalike name", () => {
    expect(check("shell", "ls src")).toBeUndefined();
    expect(check("shell", "cat src/secretary.txt")).toBeUndefined();
  });
});

describe("guard directory", () => {
  beforeEach(() => {
    guards = { paths: [] };
  });

  test("denies an edit inside it", () => {
    const decision = check("edit", join(scope.guardDir, "abc.json"));
    expect(decision?.effect).toBe("deny");
    expect(decision?.message).toContain("guard directory");
  });

  test("denies an edit inside it whatever the case", () => {
    expect(check("edit", join(state, "AGENT-FILETREE", "GUARDS", "abc.json"))?.effect).toBe("deny");
  });

  test.each([
    "rm ~/.local/state/agent-filetree/guards/abc.json",
    'rm "$HOME"/.local/state/agent-filetree//guards/k.json',
    'rm $XDG_STATE_HOME/agent-filetree/"guards"/k.json',
    'cat "$XDG_STATE_HOME/agent-filetree/guards/k.json"',
  ])("asks before a shell command naming it: %s", (command) => {
    const decision = check("shell", command);
    expect(decision?.effect).toBe("ask");
    expect(decision?.message).toContain("guard directory");
  });

  test("asks before a shell command naming the state directory holding it", () => {
    scope = {
      ...scope,
      guardDir: realpathDeep(join(home, ".local", "state", "agent-filetree", "guards")),
    };
    const decision = check("shell", "rm -rf ~/.local/state/agent-filetree");
    expect(decision?.effect).toBe("ask");
    expect(decision?.message).toContain("guard directory");
  });

  test("asks before a shell command whose word resolves into it", () => {
    const decision = check("shell", `cat ${state}/agent-filetree/x/../guards/k.json`);
    expect(decision?.effect).toBe("ask");
    expect(decision?.message).toContain("guard directory");
  });
});

describe("invalid guard file", () => {
  beforeEach(() => {
    guards = { invalid: "g.json: unsupported guard file version" };
  });

  test("asks before an edit inside the worktree, giving the reason", () => {
    const decision = check("edit", "src/open.txt");
    expect(decision?.effect).toBe("ask");
    expect(decision?.message).toContain("g.json: unsupported guard file version");
  });

  test("makes no decision outside the worktree", () => {
    expect(check("edit", join(root, "..", "outside.txt"))).toBeUndefined();
  });

  test("makes no decision for a shell command", () => {
    expect(check("shell", "cat src/open.txt")).toBeUndefined();
  });
});

describe("no decision", () => {
  test.each(["read", "glob", "external_directory"])("for %s", (action) => {
    expect(check(action, "src/secret/plan.txt")).toBeUndefined();
  });

  test.each(["edit", "shell"])("for a %s already denied", (action) => {
    const evaluation: Evaluation = {
      action,
      resources: ["src/secret/plan.txt"],
      effect: "deny",
    };
    expect(decide(evaluation, scope, guards)).toBeUndefined();
  });
});
