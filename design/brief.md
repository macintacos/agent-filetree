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
  every colour, in dark and light, unless the user's `[theme.palette]` replaces a slot's,
  and agent-filetree ships no theme of its own. Each redesign gives every slot one meaning
  on its own surface; `decisions.md` lists the collisions still open. The tokens stay in
  `crates/agent-filetree/src/theme.rs`. The cursor band is an exception: no slot fits it,
  so it is worked out from the colours the terminal reports
  ([`exceptions.md`](exceptions.md)).
- **Move only to show state.** While a call runs, a light ripples across the touched row's
  icon and name in the colour of the badge the call leaves, or the working colour, cyan,
  for a call that leaves none, with no bar crossing the row.
- **Use vim keys everywhere.** `?` is the footer's only key hint. It opens the `?`
  palette, which lists every key action, filters them and runs one.
- **Pair each Nerd Font glyph with a word.** The title row's toggles are the exception:
  they go without words, because six would crowd out the root's name. The Plain and Text
  glyph sets draw when `[theme] glyphs` asks for them. Its `auto` value picks Text when
  the locale isn't UTF-8 or `TERM` is `dumb` or `linux`, and Nerd otherwise.
- **Keep rows compact, with one-cell gutters.**
- **Frame only a separate pane.** The preview, and inspect in its place, take box-drawing
  frames, and the feed takes a rule above it. The tree and the palettes have no frame.
- **Spend bold on three elements: the lit row, the cursor row and the title row's hovered
  toggle.** The band under the last two tells them from the lit row.
- **Join meta strings with middle dots**, as in `main ⇡1 · 2 changed` and
  `following · Claude Code`.
- **Never let colour be the only signal.** Every badge and every activity kind has a glyph
  of its own.
