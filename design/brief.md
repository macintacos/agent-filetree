# agent-filetree design brief

*Audience: coding agents changing how agent-filetree looks, moves, or reads, and the
people who maintain its design direction.*

## The direction

agent-filetree is a terminal file tree that sits in a split beside a coding agent,
OpenCode or Claude Code, and shows what the agent reads, edits and runs. It is a tool to
operate, not to read: the user glances over from the agent's pane to see what is happening
now.

Every screen leads with what the agent touches now. Lit filenames, badges and the activity
feed come first. Repo state, such as git status, sizes, ages and diff counts, is present
but recedes.

## Principles

- **Take every colour from the terminal's ANSI slots.** The terminal's theme then supplies
  every colour, in dark and light, and agent-filetree ships no theme of its own. Each
  redesign gives every slot one meaning on its own surface; `decisions.md` lists the
  collisions still open. The tokens stay in `crates/agent-filetree/src/theme.rs`.
- **Move only to show state.** A touched filename shimmers: its own letters light and fade
  in its kind's colour, with no bar crossing the row. Today a sheen, a four-cell band,
  crosses the row instead, until the tree-and-badges redesign (EXC-2603) replaces it.
  Nothing else animates.
- **Use vim keys everywhere.** `?` lists every key. The overlays redesign (EXC-2618) makes
  it the footer's only hint, opening a palette that filters and runs keys.
- **Pair each Nerd Font glyph with a word.** The Plain and Text glyph sets stand in on a
  terminal without a Nerd Font or without UTF-8.
- **Keep rows compact, with one-cell gutters.**
- **Frame only a separate pane.** The preview and the `?` overlay take box-drawing frames,
  the feed takes a rule above it, and the tree has no frame.
- **Spend bold on one element: the lit row.**
- **Join meta strings with middle dots**, as in `main ⇡1 · 2 changed` and
  `following · Claude Code`.
- **Never let colour be the only signal.** Every badge and every activity kind has a glyph
  of its own.
