# agent-filetree

agent-filetree is a terminal file-tree companion that sits in a split beside OpenCode and
shows what the agent is reading, editing and running.

## Verifying changes

Run `mise run check` before you hand a change back.

## Routing

Walk the `router` fence from `@changing` as a checklist, not a single path: load every
file whose exit matches your change before you edit that area.

```router
@changing: Changing the repo
  > touch
touch: Load every file whose area the change touches
  Rust: crates, module seams, clocks and I/O > rust
  TUI: rendering, keymap, theme, snapshots > tui
  OpenCode: events, plugins, private servers > opencode
  tests: fixtures, snapshots, fake servers > testing
  any doc: which one to update, and how > documentation
rust: Load docs/agents/rust-rules.md
  > edit
tui: Load docs/agents/tui-rules.md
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
exit to `## Routing` in the same change. `mise run docs-map` fails when a doc is missing
from the map.
