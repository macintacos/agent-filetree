# agent-filetree design

*Audience: coding agents changing how agent-filetree looks, moves, or reads, and the
people who maintain its design direction.*

`design/` holds agent-filetree's design direction: how the companion looks, moves, and
reads in the terminal split beside a coding agent. It covers every surface the companion
draws:

- the tree, its rows and their badges
- the activity feed, and inspect, the view of one of its calls
- the file preview
- the `?` and `g/` palettes, the jump picker, and the name search's prompt
- the title row and its toggles, the branch row and the footer

[`CONTEXT.md`](../CONTEXT.md) defines the domain terms these files use, such as activity,
kind and badge. The rules for rendering, keys and snapshots are in
[`docs/agents/tui-rules.md`](../docs/agents/tui-rules.md).

## Routing

Walk the `router` fence from `@designing` as a checklist, not a single path: load every
file whose exit matches your change before you design or draw that part.

```router
@designing: Designing agent-filetree
  > decide
decide: Load every file whose exit matches what the change decides
  anything a user sees, presses, or waits on > brief
  a colour, style, glyph, or motion timing > tokens
  building or changing a row, badge, feed line, frame, prompt, title row, toggle, or footer > patterns
  a choice that departs from the /taste defaults, or seems to > exceptions
  why a choice was made, or recording a new pick > decisions
brief: Load design/brief.md
  > design
tokens: Load design/tokens.md
  > design
patterns: Load design/patterns.md
  > design
exceptions: Load design/exceptions.md
  > design
decisions: Load design/decisions.md
  > design
design!: Design the change
```

## Updating design/

Follow these rules whether or not you use `/taste`. `/taste` is the maintainer's Claude
Code design skill; its `init`, `mockup`, `review` and `redesign` commands read and write
these files.

- **Put a new value in `crates/agent-filetree/src/theme.rs` first, then point `tokens.md`
  at it.** `tokens.md` holds pointers, so a value copied there drifts from the code. A
  value picked but not yet in code is listed in `tokens.md` as pending until it lands.
- **Name the module that builds each pattern in `patterns.md`.** Build a new element by
  extending that module's pattern, so the companion keeps one way of doing each thing.
- **Record a departure from the `/taste` defaults in `exceptions.md`, with the default it
  replaces and why.** Without the entry, `/taste review` reports the departure as a miss.
- **Record a design pick in `decisions.md`, dated, newest first.** A pick is any choice
  between compared options, from `/taste mockup`, a review, or a change.
- **Give a new file in `design/` an exit in this router, and update the `design/` bullet
  in [`docs/agents/documentation-rules.md`](../docs/agents/documentation-rules.md).**
