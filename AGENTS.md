# agent-filetree

agent-filetree is a terminal file-tree companion that sits in a split beside OpenCode and
shows what the agent is reading, editing and running. It is a Rust binary built on an
agent-agnostic core, fed by an OpenCode adapter, two OpenCode plugins and a Claude Code
plugin, written in TypeScript.

## Rules for every change

- **Never touch the user's shared OpenCode service.** The shared OpenCode service is the
  long-running server the user's own sessions connect to, found through its default
  service file. Run every test, spike and manual check against a private `opencode serve`
  instance instead, started without `--service`; `mise run try sandbox` starts one. Never
  run an `opencode` CLI whose version differs from the shared service's, even with
  `--server` pointed at a private instance: in a spike, the shared service was replaced
  while a newer `opencode run --server` targeted a private server (cause unconfirmed).
- **Keep fixtures scrubbed.** A recorded fixture must hold no home paths, user names,
  hostnames or other personal details, because the repo is public. `mise run preflight`'s
  scrub step fails when one slips through; put your own names and hostnames in
  `.scrub-patterns` at the root of the main checkout, which is gitignored.
- **Keep parity rows current.** List the `docs/parity.md` rows your PR satisfies in its
  body. A PR that ships a deferred row, or changes what a row does, also updates that
  row's Final and Owner cells, and for a setting its Decision cell, so the checklist stays
  the record of what ships.

## Hot files

The MVP epic, EXC-2448, lands as stacked PRs, each based on the one below it, so files
many features touch are where rebases conflict.

- **Register keys and config in the feature's own module.** Each feature adds its own key
  bindings and its own config section where the feature lives, rather than editing a
  central table. The one exception is the keys sheet, whose order is curated: a new action
  also takes a row in `SHEET` in `crates/agent-filetree/src/app/help.rs`.
- **Append to `docs/ARCHITECTURE.md`; don't rewrite it.** Keep each edit small: add or
  extend your component's section, and leave the other sections as they are.

## Acceptance checks

Split each acceptance check between automated tests and human checks. Cover everything a
test can reach with a test. List what only a person can confirm, such as how the tree
looks or how a key feels, in the PR body under "What to test".

## Verifying changes

Run `mise run preflight` before you hand a change back. It runs `setup`, then checks every
doc is on the doc landscape and every crate and plugin is named in `docs/ARCHITECTURE.md`,
scrubs every fixture under `tests/fixtures/` for personal data, applies every formatter,
and runs `lint` and `test`. Commit what the formatter changed. The tasks also run alone:

- `mise run setup`: builds `xtask`, installs the pinned tools, registers the git hooks,
  and fetches the Rust and Bun dependencies. It needs only mise and rustup. It skips
  itself while its inputs are unchanged; `mise run --force setup` reruns it.
- `mise run lint`: runs every linter, and no formatter, through hk, the repo's git-hook
  and lint runner.
- `mise run format`: applies every formatter, including rumdl's Markdown reflow.
- `mise run test`: the single test entry point, through `xtask test`. It runs the Rust and
  Bun suites; `mise run test <target>` runs one, and `mise run test --help` lists them.

Every task forwards to `crates/xtask`, the repo's internal CLI, through one
`exec cargo run -q --locked -p xtask -- <subcommand> "$@"` line each; `try`'s forwarder
first `cd`s to the repo and passes the caller's directory, so it runs by path from
`$OPENCODE_SANDBOX_DIR`. Add a test suite as a Rust test or an `xtask test` target, never
as a new `*-test` task; `docs/ARCHITECTURE.md` § Internal CLI says how to port a task.

The `try` task, and the `opencode` and `claude` test targets, are local only and outside
`preflight` and CI, because they need OpenCode or Claude Code and model credentials. Each
`try` subcommand takes `-t`/`--target <harness>`, which defaults to `opencode`; `try tui`
also takes `claude`:

- `mise run try sandbox`: starts a throwaway private OpenCode server, alone or around a
  command.
- `mise run try turn`: runs one cheap-model turn inside the sandbox.
- `mise run try tui -t claude`: builds the companion, then starts an interactive Claude
  Code in the caller's directory with `plugins/claude` loaded through `--plugin-dir` and
  the build first on its `PATH`. It fails outside Rex.
- `mise run test opencode`: checks one turn emits tool events on the private server's SSE
  stream, runs three guard turns (a guarded edit and an edit in the guard directory are
  denied; a shell command naming a guarded path asks, and its refused call must end), then
  runs the companion's live test through `--service-file` on a fifth turn, its
  context-send test on a sixth, and on a seventh checks that a guard the companion writes
  denies the agent's edit and reaches the companion as a denied activity. Bare
  `mise run test` skips it.
- `mise run test claude`: validates `plugins/claude`, runs one `claude -p` turn with it in
  a throwaway `CLAUDE_CONFIG_DIR`, and checks the pane's state file names the turn's
  session and the hook's session file holds its Activity, then starts a companion on the
  turn's pane and checks it folds the turn's Activity, then runs two guard turns (a
  guarded Write and a Write in the guard directory are denied and logged as `denied`) and
  checks a companion following the first receives its denial, then a third whose refused
  shell command naming a guarded path sends no end record and must be closed by its turn's
  end. Last, the companion writes context for a fixed session, and a turn in that session
  must name the selected file. It needs `claude` and `CLAUDE_CODE_OAUTH_TOKEN` or
  `ANTHROPIC_API_KEY`. Bare `mise run test` skips it.

`mise run build` installs the companion with cargo, and `mise run try tui` builds the
companion, then opens an OpenCode TUI on the user's shared service with the reporter
loaded and the build first on its `PATH`. Both are for the user. Never run `build` without
`CARGO_INSTALL_ROOT` pointing at a scratch dir, because it replaces the user's installed
companion. `R` in a companion runs `build` too, so press it only in one started with that
set. Never run the OpenCode `try tui` except against the sandbox, from
`$OPENCODE_SANDBOX_DIR`, as `docs/DEVELOPMENT.md` § Try it shows:
`mise run try sandbox -- sh -c 'cd "$OPENCODE_SANDBOX_DIR" && exec "$0" tui --server "$OPENCODE_SANDBOX_URL"' "$PWD/.mise/tasks/try"`.
Run `try tui -t claude` only in a scratch Rex block, on a throwaway `CLAUDE_CONFIG_DIR`
seeded past onboarding, never on the user's own Claude Code config: write
`{"hasCompletedOnboarding":true}` to `<dir>/.claude.json`, then
`rex split -b "$REX_BLOCK" --focus=false --interactive --env CLAUDE_CONFIG_DIR=<dir> -- "$PWD/.mise/tasks/try" tui -t claude`.
Without `ANTHROPIC_API_KEY` or `CLAUDE_CODE_OAUTH_TOKEN` that session has no login, so it
can open `/filetree` but cannot run a turn.

Never run `agent-filetree setup` against the user's own config, because it registers
plugins there. Run it with a scratch `HOME`, and with `XDG_CONFIG_HOME`,
`OPENCODE_CONFIG_DIR` and `CLAUDE_CONFIG_DIR` unset, because each one overrides `HOME`.

## Routing

Walk the `router` fence from `@changing` as a checklist, not a single path: load every
file whose exit matches your change before you edit that area.

```router
@changing: Changing the repo
  > touch
touch: Load every file whose area the change touches
  Rust: crates, module seams, clocks and I/O > rust
  TUI: rendering, keymap, theme, snapshots > tui
  UI design: how agent-filetree looks, moves, or reads > design
  OpenCode: events, plugins, private servers > opencode
  tests: fixtures, snapshots, fake servers > testing
  any doc: which one to update, and how > documentation
rust: Load docs/agents/rust-rules.md
  > edit
tui: Load docs/agents/tui-rules.md
  > edit
design: Load design/README.md
  > edit
opencode: Load docs/agents/opencode-integration.md
  > edit
testing: Load docs/agents/testing-rules.md
  > edit
documentation: Load docs/agents/documentation-rules.md
  > edit
edit!: Edit the repo
```

## Keeping docs current

When your change makes a doc wrong or incomplete, update that doc in the same change.
`docs/agents/documentation-rules.md` says which doc covers what and how to edit each one.
A new rule goes in this file until its area needs a rule file of its own. Add that file's
exit to `## Routing` in the same change. `mise run preflight` fails when a doc is missing
from the map.

When your change lands a piece a doc names as forthcoming, run
`git grep -n <your issue id>` and rewrite each mention to describe what now exists.

### The docs gate

Six pages are the user docs. Each fact about the companion lives in one of them, and the
others link to it:

- `README.md`: what the companion is, and the install steps.
- `docs/guide.md`: the recommended setup and the walkthroughs.
- `docs/reference.md`: every key, click, sign, corner message, flag and file.
- `docs/behaviour.md`: what each part does, exactly.
- `docs/config.md`: every setting, its default, and the plugins' options.
- `docs/install.md`: other ways to install, upgrading, the installer, each plugin, and
  troubleshooting.

The `docs gate` PR check fails a PR that changes a user-visible path but none of the pages
that describe it, and its message names those pages. Update every one your change makes
wrong, then follow each step of `docs/guide.md` that uses what you changed: the gate can't
tell when a walkthrough is out of date. A change needs a user doc when it changes any of
these:

- a key binding, a palette (`?`, `g/`, or the jump picker's `zi`, `go` and `gr`), a row's
  menu or the header's toggles
- a config key or default, or a CLI flag
- either OpenCode plugin: `/filetree`, its keybind, plugin options or the guard file
  format
- the Claude Code plugin: `/filetree`, its options, its hooks, its mod or its marketplace
  entry
- the installer: what `agent-filetree setup` checks, asks and writes
- what the badges, the feed and the cursor row show
- the header, the footer or its corner, or the look's line
- a file's peek and page, with its diff: which pager draws it, its timeout, what of its
  output shows, the order of a folder's files, and the notices drawn for it

A file that starts drawing, keying or configuring something a user doc describes joins the
`USER_VISIBLE` table in `crates/xtask/src/commands/docs_gate.rs` in the same change.

Apply `docs-not-needed` only when the change leaves every user doc accurate (a refactor, a
test-only edit inside a gated file, a typo no doc quotes), with
`gh pr edit <number> --add-label docs-not-needed`, and say in the PR body why every doc is
still accurate. To check a branch before pushing, run
`git diff --name-only origin/main... | cargo run -q --locked -p xtask -- docs-gate`. For a
stacked PR, use its base branch in place of `main`. To simulate the label, set `PR_LABELS`
to a JSON array of label names, such as `PR_LABELS='["docs-not-needed"]'`; unset means no
labels. Which paths count:
[`docs/agents/documentation-rules.md` § The docs gate](docs/agents/documentation-rules.md#the-docs-gate).
