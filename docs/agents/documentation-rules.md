# Documentation rules

Walk this router as a checklist: edit every doc whose exit matches your change.

## Routing

```router
@changing-documentation: Changing documentation
  > docs
docs: Edit every doc the change affects
  agent entry file: rules every change needs > agents-md
  domain terms > context
  what the project is, install, keys, config, troubleshooting > readme
  what each release does, and its release notes > changelog
  the contributor front door > contributing
  the docs index > docs-readme
  design direction: brief, tokens, patterns, departures from the /taste defaults, dated picks > design
  the system map and its modules > architecture
  setup, tasks, private servers, fixtures, cutting a release > development
  config file keys and defaults > config
  every key and what it does > keys
  feature parity rows > parity
  end-to-end hand check > e2e
  settled decisions > adr
  this router, its landscape and the docs gate's paths > documentation-rules
  Rust rules > rust-rules
  TUI rules > tui-rules
  OpenCode integration rules > opencode-integration
  testing rules > testing-rules
agents-md: Edit AGENTS.md
  > done
context: Edit CONTEXT.md
  > done
readme: Edit README.md
  > done
changelog: Edit CHANGELOG.md
  > done
contributing: Edit CONTRIBUTING.md
  > done
docs-readme: Edit docs/README.md
  > done
design: Edit design/
  > done
architecture: Edit docs/ARCHITECTURE.md
  > done
development: Edit docs/DEVELOPMENT.md
  > done
config: Edit docs/config.md
  > done
keys: Edit docs/keys.md
  > done
parity: Edit docs/parity.md
  > done
e2e: Edit docs/e2e.md
  > done
adr: Edit docs/adr/
  > done
documentation-rules: Edit docs/agents/documentation-rules.md
  > done
rust-rules: Edit docs/agents/rust-rules.md
  > done
tui-rules: Edit docs/agents/tui-rules.md
  > done
opencode-integration: Edit docs/agents/opencode-integration.md
  > done
testing-rules: Edit docs/agents/testing-rules.md
  > done
done!: Docs current
```

## The doc landscape

Each bullet says what the doc covers, who reads it, what belongs in it, and which docs
change with it. Its pointer file says when and how to edit it.

- **`AGENTS.md`**: the entry file coding agents load first. It holds the rules every
  change needs, the verify commands, and the routing to rule files. A rule that applies to
  one area belongs in that area's rule file instead. Adding a rule file adds its exit to
  `AGENTS.md`'s `## Routing` too. See [agents-md](references/agents-md.md).
- **`CONTEXT.md`**: the domain glossary, read by agents and contributors. It holds the
  project's own terms, one or two sentences each, and the words to avoid. Code, docs and
  ADRs that use a new term change with it. See [context](references/context.md).
- **`README.md`**: the front page and user guide, for anyone landing on the repo or
  installing the companion. It holds what agent-filetree is, install and plugin
  registration, the try-it route, every key, every config key, and troubleshooting. A new
  install step, key action or config key changes it alongside `docs/keys.md` or
  `docs/config.md`, and so does a change to a message its Troubleshooting quotes. See
  [readme](references/readme.md).
- **`CHANGELOG.md`**: what each release does, read by people installing or upgrading. It
  holds one section per version, which the release workflow publishes as that version's
  GitHub release notes. A new version in `Cargo.toml` changes it, alongside `version` in
  `plugins/claude/.claude-plugin/plugin.json`. See [changelog](references/changelog.md).
- **`CONTRIBUTING.md`**: the contributor front door, for anyone about to change the repo.
  It holds the setup commands, the everyday tasks and links into `docs/`. A changed setup
  command or everyday task changes it alongside `docs/DEVELOPMENT.md`, and so does moving
  a doc it links to. See [contributing](references/contributing.md).
- **`docs/README.md`**: the index of `docs/`, read by contributors and agents looking for
  the right doc. It holds one row per reader task, each linking the doc that serves it.
  Adding a doc under `docs/` that serves a new task changes it. See
  [docs-readme](references/docs-readme.md).
- **`design/`**: agent-filetree's design direction, for coding agents changing how the
  companion looks, moves, or reads, and the people who maintain that direction. Its entry
  file, `design/README.md`, routes to the other files in it. Its `tokens.md` changes when
  a token in `crates/agent-filetree/src/theme.rs` it names is renamed or moved, and its
  `patterns.md` changes with the `ui/` modules it names. See
  [design](references/design.md).
- **`docs/ARCHITECTURE.md`**: the system map, read by contributors and agents before they
  change a component. It holds one section per component, naming its module or the phase
  it lands in. A new crate or plugin changes it, and so does `docs/adr/` when a decision
  reshapes a component. See [architecture](references/architecture.md).
- **`docs/DEVELOPMENT.md`**: setup, mise tasks, private OpenCode servers, fixtures and
  cutting a release, for contributors. It holds the commands and environment a contributor
  runs. A change to `.github/workflows/release.yml` or `xtask release-notes` changes it. A
  new or renamed mise task changes it, the `## Verifying changes` list in `AGENTS.md`,
  `CONTRIBUTING.md` § Everyday tasks when the task is one, and `README.md` when it is
  `try`. See [development](references/development.md).
- **`docs/config.md`**: the config file reference, read by users tuning the companion and
  by agents adding a setting or key action. It holds every section, key and default, and
  the key notation, and the Claude Code plugin's options. A feature that adds a config key
  or a key action changes it, and so does a plugin option that is added, renamed or
  changes its default. See [config](references/config.md).
- **`docs/keys.md`**: the keymap reference, read by users looking up a key and by agents
  adding a key action. It holds every key action in groups, and the keys of counts, the
  search prompt, the palettes, the feed, the mouse and OpenCode's toggle, what naming a
  file in a prompt does, and the count in OpenCode's sidebar. A feature that adds or
  changes a key action changes it alongside `docs/config.md`, and so does one that changes
  the keys of a prompt, a palette, a list or mode, or the mouse. See
  [keys](references/keys.md).
- **`docs/parity.md`**: the parity checklist against claude-code-filetree, the Claude Code
  file tree this project ports, read by reviewers and by anyone shipping or changing a
  row. It holds one row per feature and setting, with its final status and owner. A PR
  that ships a deferred row, or changes what a row does, edits it as its pointer file
  says. See [parity](references/parity.md).
- **`docs/e2e.md`**: the end-to-end hand check, run by the user before merging a stack and
  edited by agents changing a key, message or behaviour a step names. It holds one step
  per user-visible area, each an action and what to look for. A change to a key, feed
  verb, footer text or toast a step names changes it, alongside `docs/keys.md` or
  `README.md` for a key. See [e2e](references/e2e.md).
- **`docs/adr/`**: architecture decision records, read by anyone questioning why the
  project is built this way. It holds one numbered file per settled decision. A new ADR
  can change `docs/ARCHITECTURE.md` and the rule file the decision governs. See
  [adr](references/adr.md).
- **`docs/agents/documentation-rules.md`**: this router and landscape, read by agents
  changing any doc. It holds one exit and one bullet per doc, and the paths the docs gate
  checks. Adding, removing or renaming a doc changes it, and so does a change to the
  `USER_VISIBLE` table or `USER_DOCS` list in `crates/xtask/src/commands/docs_gate.rs`.
  See [documentation-rules](references/documentation-rules.md).
- **`docs/agents/rust-rules.md`**: rules for the Rust crates, read by agents changing
  `crates/`. It holds module seams, clocks and I/O, and the UI loop. A change to a seam
  also changes `docs/ARCHITECTURE.md`. See [agent-rules](references/agent-rules.md).
- **`docs/agents/tui-rules.md`**: rules for the terminal UI, read by agents changing
  rendering, keys, theme or views. It holds the rendering, keymap, theme and snapshot
  rules. A new snapshot rule also changes `docs/agents/testing-rules.md`. See
  [agent-rules](references/agent-rules.md).
- **`docs/agents/opencode-integration.md`**: rules for the OpenCode adapter and plugins,
  read by agents changing either. It holds the event model, path resolution, plugin
  loading, guards, context and private servers. See
  [agent-rules](references/agent-rules.md).
- **`docs/agents/testing-rules.md`**: rules for tests and fixtures, read by agents writing
  either. It holds the scrub, snapshot and test-server rules. A new mise task for tests
  also changes `docs/DEVELOPMENT.md`. See [agent-rules](references/agent-rules.md).

## The maintenance rule

Put a new doc where its readers look. A contributor guide goes in `docs/`, a decision
record in `docs/adr/`, and an agent rule file in `docs/agents/`. `design/` is the
exception: it sits at the repo root, because the `/taste` skill reads it there. A new
area's rules start in `AGENTS.md` and move to a rule file once they need one.

Adding, removing or renaming a doc updates, in the same change, its exit and bullet here,
its pointer file under `references/` (the shared `references/agent-rules.md` for a rule
file), and for a rule file its `AGENTS.md` exit. A doc under `docs/` that serves a new
reader task also gets a row in `docs/README.md`. `mise run preflight` fails until the
bullet and pointer exist. It doesn't read either `router` fence, so add the exit here and
the `AGENTS.md` `Load` step by hand.

## The docs gate

The `docs gate` PR check keeps the user docs in step with the code. `xtask docs-gate`
(`crates/xtask/src/commands/docs_gate.rs`) reads the PR's changed paths and fails when one
is user-visible and no user doc changed. Its `USER_VISIBLE` table is the source of truth,
and a path is reported under the first entry it matches. It gates:

- CLI flags: `crates/agent-filetree/src/cli.rs`
- config keys and defaults: `crates/agent-filetree/src/config.rs`,
  `crates/agent-filetree/src/launch.rs`, `crates/agent-filetree/src/preview.rs`,
  `crates/agent-filetree/src/tree/filter.rs`
- the OpenCode plugins, `/filetree`, its keybind, plugin options and the guard file
  format: `plugins/opencode/*/*.ts`, `crates/core/src/guard.rs`
- the Claude Code plugin, `/filetree`, its options, its hooks, its Focus mod and its
  marketplace entry: `plugins/claude/*.ts`, `plugins/claude/hooks/*`,
  `plugins/claude/.claude-plugin/plugin.json`, `.claude-plugin/marketplace.json`
- the installer, what `agent-filetree setup` checks, asks and writes:
  `crates/agent-filetree/src/setup.rs`, `crates/agent-filetree/src/setup/*.rs`
- what the badges, the feed and the cursor row show:
  `crates/agent-filetree/src/ui/tree_view.rs`,
  `crates/agent-filetree/src/ui/tree_view/*.rs`, `crates/agent-filetree/src/ui/feed.rs`,
  `crates/agent-filetree/src/ui/inspect.rs`, `crates/agent-filetree/src/ui/lanes.rs`,
  `crates/agent-filetree/src/ui/ground.rs`, `crates/agent-filetree/src/corners.rs`,
  `crates/agent-filetree/src/theme.rs`, `crates/agent-filetree/src/theme/*.rs`,
  `crates/core/src/store.rs`
- the header, the footer and its corner: `crates/agent-filetree/src/ui.rs`,
  `crates/agent-filetree/src/ui/command.rs`, `crates/agent-filetree/src/ui/corner.rs`,
  `crates/agent-filetree/src/ui/footer.rs`, `crates/agent-filetree/src/ui/header.rs`,
  `crates/agent-filetree/src/ui/pointer.rs`, `crates/agent-filetree/src/ui/search.rs`
- the look's line, under its preview: `crates/agent-filetree/src/ui/look.rs`
- a file's peek and page, and its diff, which pager draws it, its timeout, what of its
  output shows, the order of a folder's files, and the notices drawn for it:
  `crates/agent-filetree/src/git_diff.rs`, `crates/agent-filetree/src/preview/pager.rs`,
  `crates/agent-filetree/src/preview/ansi.rs`,
  `crates/agent-filetree/src/preview/diff.rs`,
  `crates/agent-filetree/src/preview/patch.rs`, `crates/agent-filetree/src/ui/code.rs`,
  `crates/agent-filetree/src/ui/expander.rs`, `crates/agent-filetree/src/ui/page.rs`,
  `crates/agent-filetree/src/ui/peek.rs`, `crates/agent-filetree/src/ui/trail.rs`
- the keymap, the palettes, the row's menu, the header's toggles, and each feature's keys
  and config section: `crates/agent-filetree/src/keymap.rs`,
  `crates/agent-filetree/src/ui/help.rs`, `crates/agent-filetree/src/ui/grep.rs`,
  `crates/agent-filetree/src/ui/jump.rs`, `crates/agent-filetree/src/ui/menu.rs`,
  `crates/agent-filetree/src/ui/excerpt.rs`, `crates/agent-filetree/src/ui/palette.rs`,
  `crates/agent-filetree/src/ui/toggles.rs`, `crates/agent-filetree/src/app.rs`,
  `crates/agent-filetree/src/app/**`

A file that starts drawing, keying or configuring something a user doc describes joins its
surface's entry, or a new entry, in the same change.

The user docs are the gate's `USER_DOCS`: `README.md`, `docs/keys.md` and
`docs/config.md`. A new user page joins that list. `AGENTS.md`, `docs/DEVELOPMENT.md` and
every other doc on the landscape is for agents or contributors, so changing one doesn't
satisfy the gate.

`*.test.ts` files never count, and nor does a path outside the table: integration tests,
snapshots, fixtures, or a dependency-only bump (`Cargo.toml`, `Cargo.lock`, `mise.toml`,
`mise.lock`, a plugin's `package.json` or `bun.lock`). The gate sees only paths, so a
test-only edit to a gated Rust file's inline `mod tests` trips the gate and takes the
`docs-not-needed` label.

To check a branch before pushing, run
`git diff --name-only origin/main... | cargo run -q --locked -p xtask -- docs-gate`; for a
stacked PR, use its base branch in place of `main`.
