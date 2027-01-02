# Documentation rules

Walk this router as a checklist: edit every doc whose exit matches your change.

## Routing

```router
@changing-documentation: Changing documentation
  > docs
docs: Edit every doc the change affects
  agent entry file: rules every change needs > agents-md
  domain terms > context
  what the project is, and the install steps > readme
  the recommended setup, or a walkthrough's steps > guide
  an action's default keys > reference
  an action's default keys > config
  a click, a sign, a corner message, a flag or a file's path > reference
  what a part of the companion does > behaviour
  other ways to install, upgrading, the installer, a plugin, troubleshooting > install
  what each release does, and its release notes > changelog
  the contributor front door > contributing
  the docs index > docs-readme
  design direction: brief, tokens, patterns, departures from the /taste defaults, dated picks > design
  the system map and its modules > architecture
  setup, tasks, private servers, fixtures, cutting a release > development
  config file keys and defaults, remapping, plugin options > config
  feature parity rows > parity
  end-to-end hand check > e2e
  settled decisions > adr
  this router, its landscape and the docs gate's paths > documentation-rules
  Rust rules > rust-rules
  TUI rules > tui-rules
  OpenCode integration rules > opencode-integration
  testing rules > testing-rules
  an agent skill: when it loads, or what an agent does differently from the doc it links > agent-skills
agents-md: Edit AGENTS.md
  > done
context: Edit CONTEXT.md
  > done
readme: Edit README.md
  > done
guide: Edit docs/guide.md
  > done
reference: Edit docs/reference.md
  > done
behaviour: Edit docs/behaviour.md
  > done
install: Edit docs/install.md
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
agent-skills: Edit .agents/skills/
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
- **`README.md`**: the front page, for anyone landing on the repo. It holds what
  agent-filetree is, a link to the guide, the requirements and the install steps, and
  links to everything else. A changed requirement or install step changes it, alongside
  `docs/install.md`. See [readme](references/readme.md).
- **`docs/guide.md`**: the user guide, for someone who has never used the companion. It
  holds the recommended setup and a walkthrough of each common task, with its pictures in
  `docs/images/`. A change to a key, a message or a default that a step names changes it,
  alongside the page that holds the fact. See [guide](references/guide.md).
- **`docs/reference.md`**: the facts a user looks up. It holds every key action in groups,
  counts, the mouse, the signs and colours, the corner's messages, the command line and
  the files. A new or changed key action, click, sign, message or flag changes it,
  alongside `docs/behaviour.md` when what it does changes too. See
  [reference](references/reference.md).
- **`docs/behaviour.md`**: what each part of the companion does, for users it surprises
  and for agents about to change it. It holds the rules of following, the tree, marks, the
  peek, the page, the look, the searches, the feed, the header and the footer. A change to
  what any of them does changes it. See [behaviour](references/behaviour.md).
- **`docs/install.md`**: the rest of installing, for users the README's steps don't fit.
  It holds installing without mise, `PATH`, upgrading, what `setup` does, each plugin and
  registering it by hand, what the Claude Code hook records, and troubleshooting. A change
  to `agent-filetree setup`, a plugin's registration or a message its Troubleshooting
  quotes changes it. See [install](references/install.md).
- **`CHANGELOG.md`**: what each release does, read by people installing or upgrading. It
  holds one section per version, which the release workflow publishes as that version's
  GitHub release notes, and the first section can be `## Unreleased` instead. A change a
  user would notice adds an entry. A new version in `Cargo.toml` changes it too, alongside
  `version` in `plugins/claude/.claude-plugin/plugin.json`. See
  [changelog](references/changelog.md).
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
  runs. A change to `.github/workflows/release.yml`, `.github/workflows/ci.yml`,
  `xtask release-notes`, `xtask release`, `scripts/bump_version.py`, or `check_release` in
  `crates/agent-filetree/src/setup.rs` changes it when § Cutting a release describes what
  changed. A new or renamed mise task changes it, the `## Verifying changes` list in
  `AGENTS.md`, `CONTRIBUTING.md` § Everyday tasks when the task is one, and its § Try your
  change when it is `try`. See [development](references/development.md).
- **`docs/config.md`**: the config file reference, read by users tuning the companion and
  by agents adding a setting. It holds every section, key and default, remapping and the
  key notation, the kinds of call, and both plugins' options. A feature that adds a config
  key or a key action, or changes the default of either, changes it, and so does a plugin
  option that is added, renamed or changes its default. See
  [config](references/config.md).
- **`docs/parity.md`**: the parity checklist against claude-code-filetree, the Claude Code
  file tree this project ports, read by reviewers and by anyone shipping or changing a
  row. It holds one row per feature and setting, with its final status and owner. A PR
  that ships a deferred row, or changes what a row does, edits it as its pointer file
  says. See [parity](references/parity.md).
- **`docs/e2e.md`**: the end-to-end hand check, run by the user before merging a stack and
  edited by agents changing a key, message or behaviour a step names. It holds one step
  per user-visible area, each an action and what to look for. A change to a key, feed
  verb, footer text or toast a step names changes it, alongside the user doc that holds
  the fact. See [e2e](references/e2e.md).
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
- **`docs/agents/opencode-integration.md`**: rules for the OpenCode adapter and plugin,
  read by agents changing either. It holds the event model, path resolution, plugin
  loading, context and private servers. See [agent-rules](references/agent-rules.md).
- **`docs/agents/testing-rules.md`**: rules for tests and fixtures, read by agents writing
  either. It holds the scrub, snapshot and test-server rules. A new mise task for tests
  also changes `docs/DEVELOPMENT.md`. See [agent-rules](references/agent-rules.md).
- **`.agents/skills/`**: the repo's agent skills, loaded by Claude Code and OpenCode when
  a request matches a skill's description. It holds one folder per skill, each for a job
  an agent does from start to finish, such as `release`. A skill links the doc that holds
  its steps, so a change to the steps changes that doc, and renaming or moving the linked
  section changes the skill. See [agent-skills](references/agent-skills.md).

## The maintenance rule

Put a new doc where its readers look. A contributor guide goes in `docs/`, a decision
record in `docs/adr/`, an agent rule file in `docs/agents/`, and an agent skill in
`.agents/skills/`. `design/` sits at the repo root, because the `/taste` skill reads it
there. A new area's rules start in `AGENTS.md` and move to a rule file once they need one.

Adding, removing or renaming a doc updates, in the same change, its exit and bullet here,
its pointer file under `references/` (the shared `references/agent-rules.md` for a rule
file), and for a rule file its `AGENTS.md` exit. A doc under `docs/` that serves a new
reader task also gets a row in `docs/README.md`. `mise run preflight` fails until the
bullet and pointer exist. It doesn't read either `router` fence, so add the exit here and
the `AGENTS.md` `Load` step by hand.

## One home for each fact

A fact about the companion lives in one user doc, and the others link to it. Choose the
page by what the reader is doing:

- learning the companion, or following steps: `docs/guide.md`
- looking something up, in a table or a list: `docs/reference.md`
- asking why it did that, or what happens when: `docs/behaviour.md`
- changing a setting: `docs/config.md`
- installing, upgrading or fixing an install: `docs/install.md`
- deciding whether to try it: `README.md`

The guide is the exception that repeats: a step names its key and what the reader sees.
`main.rs`'s `the_guide_names_each_key_by_its_default` checks those keys. Before you add a
fact, search the other pages for it, with `git grep -n "<the words>" README.md docs/`.

## The docs gate

The `docs gate` PR check keeps the user docs in step with the code. `xtask docs-gate`
(`crates/xtask/src/commands/docs_gate.rs`) reads the PR's changed paths. It fails when one
is user-visible and none of the pages that describe it changed, and names those pages. Its
`USER_VISIBLE` table is the source of truth, and a path is reported under the first entry
it matches. It gates:

- CLI flags and the version: `crates/agent-filetree/src/cli.rs`,
  `crates/agent-filetree/src/version.rs`. Described in `docs/reference.md`
- config keys and defaults: `crates/agent-filetree/src/config.rs`,
  `crates/agent-filetree/src/launch.rs`, `crates/agent-filetree/src/preview.rs`,
  `crates/agent-filetree/src/tree/filter.rs`. Described in `docs/config.md`
- the OpenCode plugin, `/filetree`, its keybind and plugin options:
  `plugins/opencode/*/*.ts`. Described in `docs/reference.md`, `docs/behaviour.md`,
  `docs/config.md`, `docs/install.md`
- the Claude Code plugin, `/filetree`, its options, its hooks, its Focus mod and its
  marketplace entry: `plugins/claude/*.ts`, `plugins/claude/hooks/*`,
  `plugins/claude/.claude-plugin/plugin.json`, `.claude-plugin/marketplace.json`.
  Described in `docs/reference.md`, `docs/behaviour.md`, `docs/config.md`,
  `docs/install.md`
- the installer, what `agent-filetree setup` checks, asks and writes:
  `crates/agent-filetree/src/setup.rs`, `crates/agent-filetree/src/setup/*.rs`. Described
  in `docs/install.md`, `README.md`
- what the badges, the feed and the cursor row show:
  `crates/agent-filetree/src/ui/tree_view.rs`,
  `crates/agent-filetree/src/ui/tree_view/*.rs`, `crates/agent-filetree/src/ui/feed.rs`,
  `crates/agent-filetree/src/ui/inspect.rs`, `crates/agent-filetree/src/ui/lanes.rs`,
  `crates/agent-filetree/src/ui/ground.rs`, `crates/agent-filetree/src/shell/written.rs`,
  `crates/agent-filetree/src/corners.rs`, `crates/agent-filetree/src/theme.rs`,
  `crates/agent-filetree/src/theme/*.rs`, `crates/core/src/store.rs`. Described in
  `docs/reference.md`, `docs/behaviour.md`, `docs/config.md`
- which files a tool call lights: `crates/agent-filetree/src/ignore_rules.rs`,
  `crates/agent-filetree/src/shell.rs`, `crates/agent-filetree/src/shell/*.rs`,
  `crates/agent-filetree/src/tool_paths.rs`,
  `crates/agent-filetree/src/claude/hook/tool.rs`,
  `crates/agent-filetree/src/opencode/adapter.rs`. Described in `docs/behaviour.md`,
  `docs/config.md`
- the header with its switch, the keys named on screen, the footer and its corner:
  `crates/agent-filetree/src/ui.rs`, `crates/agent-filetree/src/ui/command.rs`,
  `crates/agent-filetree/src/ui/corner.rs`, `crates/agent-filetree/src/ui/footer.rs`,
  `crates/agent-filetree/src/ui/header.rs`, `crates/agent-filetree/src/ui/keys.rs`,
  `crates/agent-filetree/src/ui/pointer.rs`, `crates/agent-filetree/src/ui/search.rs`,
  `crates/agent-filetree/src/ui/switch.rs`. Described in `docs/reference.md`,
  `docs/behaviour.md`
- the look's line, under its preview: `crates/agent-filetree/src/ui/look.rs`. Described in
  `docs/behaviour.md`
- a file's peek and page, and its diff, how it's drawn, the order of a folder's files, and
  the notices drawn for it: `crates/agent-filetree/src/git_diff.rs`,
  `crates/agent-filetree/src/git_status/since.rs`,
  `crates/agent-filetree/src/preview/diff.rs`,
  `crates/agent-filetree/src/preview/highlight.rs`,
  `crates/agent-filetree/src/preview/patch.rs`, `crates/agent-filetree/src/ui/code.rs`,
  `crates/agent-filetree/src/ui/expander.rs`, `crates/agent-filetree/src/ui/page.rs`,
  `crates/agent-filetree/src/ui/peek.rs`, `crates/agent-filetree/src/ui/trail.rs`.
  Described in `docs/behaviour.md`, `docs/config.md`
- the review, what it compares, its list, its diff, its comments and the text it hands
  over: `crates/agent-filetree/src/review.rs`, `crates/agent-filetree/src/review/*.rs`,
  `crates/agent-filetree/src/ui/review.rs`, `crates/agent-filetree/src/ui/review/*.rs`.
  Described in `docs/reference.md`, `docs/behaviour.md`, `docs/config.md`
- the keymap, the palettes, the row's menu, the header's toggles, and each feature's keys
  and config section: `crates/agent-filetree/src/keymap.rs`,
  `crates/agent-filetree/src/ui/help.rs`, `crates/agent-filetree/src/ui/grep.rs`,
  `crates/agent-filetree/src/ui/jump.rs`, `crates/agent-filetree/src/ui/menu.rs`,
  `crates/agent-filetree/src/ui/excerpt.rs`, `crates/agent-filetree/src/ui/palette.rs`,
  `crates/agent-filetree/src/ui/toggles.rs`, `crates/agent-filetree/src/app.rs`,
  `crates/agent-filetree/src/app/**`. Described in `docs/reference.md`,
  `docs/behaviour.md`, `docs/config.md`

A file that starts drawing, keying or configuring something a user doc describes joins its
surface's entry, or a new entry, in the same change.

The user docs are the gate's `USER_DOCS`: `README.md`, `docs/guide.md`,
`docs/reference.md`, `docs/behaviour.md`, `docs/config.md` and `docs/install.md`. A new
user page joins that list and the entry of each surface it describes. `docs/guide.md` is
in no entry, because its steps repeat facts that live elsewhere, so changing it alone
doesn't satisfy the gate: the message asks you to check it as well. `AGENTS.md`,
`docs/DEVELOPMENT.md` and every other doc on the landscape are for agents or contributors,
so changing one doesn't satisfy the gate either.

`*.test.ts` files never count, and nor does a path outside the table: integration tests,
snapshots, fixtures, or a dependency-only bump (`Cargo.toml`, `Cargo.lock`, `mise.toml`,
`mise.lock`, a plugin's `package.json` or `bun.lock`). The gate sees only paths, so a
test-only edit to a gated Rust file's inline `mod tests` trips the gate and takes the
`docs-not-needed` label.

To check a branch before pushing, run
`git diff --name-only origin/main... | cargo run -q --locked -p xtask -- docs-gate`; for a
stacked PR, use its base branch in place of `main`.
