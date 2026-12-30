# agent-filetree design

*Audience: coding agents changing how agent-filetree looks, moves, or reads, and the
people who maintain its design direction.*

`design/` holds agent-filetree's design direction: how the companion looks, moves, and
reads in the terminal split beside a coding agent. It covers every surface the companion
draws:

- the tree, its rows, their badges and a row's menu
- the header with its toggles, the switch under it, and the footer with its corner
- the hints above the footer, in a peek and under a look
- the activity feed, and the view of one of its calls
- a file's peek, page, framed preview and look
- the review, with its list, its diff, its comments and the box they are typed in
- the keys sheet, the `g/` palette, the jump picker, and the name search's prompt

These files use six words: for how a file or a branch's changes show, for a key named on
screen, and for where the agent's state shows:

- **Peek:** a few lines of a file, unfolded under its row.
- **Page:** the whole file or its diff, over the tree or in a frame beside it.
- **Look:** a page across the whole Rex window. On screen it is called `fullscreen`.
- **Review:** everything the branch changed as one diff, beside a list of its files.
- **Hint:** a key named on screen beside what it does, as in `w next file`.
- **Corner:** the footer's right end, which says what the agent is doing. A ground's own
  corners are always called round corners.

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
  building or changing a row, badge, feed line, frame, prompt, list, menu, header, toggle, footer, or corner > patterns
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
