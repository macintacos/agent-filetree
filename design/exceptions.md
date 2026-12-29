# agent-filetree design exceptions

*Audience: coding agents changing how agent-filetree looks, moves, or reads, and the
people who maintain its design direction.*

The `/taste` skill starts every repo from the same defaults, the maintainer's design taste
across projects. agent-filetree departs from those defaults on purpose in the places
below. Each entry names the default it replaces and why, so `/taste review` and a human
reviewer read the departure as intended.

- **Key hints: in one row, not on each control.** The default shows each control's key on
  the control itself. A file tree's rows are its controls, so a key on each would crowd
  every row. The keys for the cursor's row stand in one row above the footer instead, and
  a peek's on its last row, unless `[footer] key_hint` is off. A look's always stand under
  its frame, because they name the way out. The pointer brings the others: the header's
  toggles and the corner show their key while the pointer is on them, and a row's menu
  lists its keys.
- **Hidden controls: on a computer, the header's toggles show only under the pointer.**
  The default keeps a control in view. Five toggles would take 15 of 34 cells from the
  project and its branch. Each one also has a key, which the keys sheet lists. On a
  touchscreen they are always in view.
- **Icons without words: work that went well.** The default pairs an icon with a word. A
  feed line shows the call's glyph alone, because the verb took 12 cells from the name.
  Trouble keeps its word.
- **Motion: the shimmer outlasts `/taste`'s motion timings.** The default gives a routine
  state change 150–300 ms. A shimmer runs for as long as its call does, up to `RUN_CAP`. A
  quick call still gets one full pass, or the motion of a changed file's row in its place,
  because the user glances over from the agent's pane and would miss a short flash.
- **Motion: a touched name glows for eight seconds after its call.** The default gives a
  routine state change 150–300 ms. Nothing moves during the glow. It only fades, at four
  frames a second, so that the files of the last few calls show together.
- **Contrast: what is new in the corner comes up from under the floor.** The default gives
  text a floor of 4.5:1. New words and signs start at `ROW_ARRIVES_FROM` of their strength
  and reach their resting colours within 150 ms.
- **Motion and contrast: a tree on a new root fades in over 360 ms.** The default gives a
  routine state change 150–300 ms, and text a floor of 4.5:1. Each row takes 160 ms, and
  the rest is the delay from the first row to the last, which is what makes the change run
  down the tree. A row's text starts at `ROW_ARRIVES_FROM` of its strength, under the
  floor, and ends at its resting colours.
- **Motion and contrast: a new file's name is missing until the light writes it.** The
  default gives text a floor of 4.5:1. The light writes a name in 220 ms, and the last of
  many new rows waits up to 600 ms more. A moved file's name waits below the floor in its
  new row, for 280 ms at most, while the same name flies at full strength.
- **Colour: the ground under a shimmer is a mixed colour.** The default stays within the
  terminal's ANSI slots. `Shades::light` mixes the call's slot into the row's ground as
  far as the text still reads at 4.5:1, then gives back the saturation the mixing took,
  because yellow turned olive without it.
- **Meta strings: middle dots allowed.** The default refuses `A · B · C` meta strings as
  decorative chrome. The maintainer's own taste allows them, and the header's hint, the
  footer, the corner, a peek's place row and the `started` row of a call's page use them.
- **Themes: from the terminal, not the app.** The default is an app with a light and a
  dark theme. A TUI on ANSI slots gets both from the terminal's theme, so agent-filetree
  ships no theme of its own.
- **Palette overrides: hex values the user sets.** The default stays within the terminal's
  ANSI slots. `[theme.palette]` lets the user replace a slot's colour with a hex value.
  Those colours are the user's choice, not a palette of agent-filetree's own. The
  companion adjusts an override's contrast only in the tree, in the code of a peek and a
  page, and wherever a ground lies.
- **The diff: in the user's diff pager's colours.** The default stays within the
  terminal's ANSI slots. A diff drawn by the user's pager, such as delta, keeps that
  pager's colours and styles, 24-bit colours included, because the user already reads
  diffs in them. The pager's output in the 16 ANSI colours follows `[theme.palette]`, just
  as that output follows the terminal's theme. The pager's colours are the user's choice,
  not a palette of agent-filetree's own. So are the pager's markers and layout: a pager
  set up to mark added and removed lines by colour alone is the user's own setup. The
  built-in diff the companion falls back to keeps its `+` and `-`.
- **Neovim: its whole screen in the user's colours.** The default stays within the
  terminal's ANSI slots, and has one view look like the next. The user's Neovim draws in
  its colour scheme, with its own status line, icons and floating windows, 24-bit colours
  included. That is the point of showing it, so the companion copies the screen as it is.
  `[theme.palette]` reaches only what Neovim draws in the 16 ANSI colours. The frame, the
  line under it and the tree stay the companion's.
- **Comments in code: slot 8.** The companion's greys never use that slot, because in some
  themes it is a hue. In code a hue is right: terminal themes name slot 8 for comments, so
  they look as they do in an editor with the same theme. `Shades` still steps it to 4.5:1.
- **Greys and grounds: the first colours not taken from an ANSI slot.** The default stays
  within the terminal's ANSI slots. No slot is a shade off the background on Alucard, the
  maintainer's light theme, where slot 0 is the background itself. Its slot 8, the usual
  grey, is violet, and close to the blue that means read. So the companion works out three
  greys, `Quiet`, `Dim` and `Faint`, and the ground under a hovered row, the cursor and a
  match, as steps between the background and the text colour the terminal reports. A
  slot's colour with less than 4.5:1 contrast on its ground steps toward the text colour
  until it reaches that ratio. The greys and grounds follow the terminal's theme, so they
  are no palette of agent-filetree's own. On the cursor row a diff pager's background
  gives way to the band, and its text colours step too. The pager's 256-colour text
  (indexes 16–255) keeps its colour, because the companion doesn't ask the terminal for
  those colours, so that text can fall under 4.5:1 on the band.

## Refused

These stay out of agent-filetree:

- **The eyebrow**, a small label above a heading. The code has none. Don't add one.
- **A palette of agent-filetree's own**, fixed hex values independent of the terminal's
  theme.
- **The travelling sheen bar** across a touched row, at the maintainer's request.
