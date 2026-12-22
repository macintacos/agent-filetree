# agent-filetree design exceptions

*Audience: coding agents changing how agent-filetree looks, moves, or reads, and the
people who maintain its design direction.*

The `/taste` skill starts every repo from the same defaults, the maintainer's design taste
across projects. agent-filetree departs from those defaults on purpose in the places
below. Each entry names the default it replaces and why, so `/taste review` and a human
reviewer read the departure as intended.

- **Key hints: `?` in the footer, not on each control.** The default shows each control's
  key on the control itself. A file tree's rows are its controls, so a key on each would
  crowd every row. The footer shows `?` alone, which opens every key in the `?` palette.
  The title row's toggles carry no key either, because six would crowd out the root's
  name. The direction (EXC-2618) adds a hover tip, not built yet, that shows a toggle's
  key.
- **Motion: the touch ripple outlasts `/taste`'s motion timings.** The default gives a
  routine state change 150–300 ms. A ripple runs as long as its call runs, one pass each
  `theme::RIPPLE_PASS`, up to `RIPPLE_CAP`, and a quick call still lights for a full pass,
  two when it hands back, because the user glances over from the agent's pane and would
  miss a short flash.
- **Meta strings: middle dots earned back.** The default refuses `A · B · C` meta strings
  as decorative chrome. The maintainer's own taste earns them back, and the title row, the
  branch row and inspect's `started` row use them.
- **Themes: from the terminal, not the app.** The default is an app with a light and a
  dark theme. A TUI on ANSI slots gets both from the terminal's theme, so agent-filetree
  ships no theme of its own.
- **The diff: in the user's diff pager's colours.** The default stays within the
  terminal's ANSI slots. A diff drawn by the user's pager, such as delta, keeps that
  pager's colours and styles, 24-bit colours included, because the user already reads
  diffs in them. These colours are the user's choice, not a palette of agent-filetree's
  own. So are the pager's markers and layout: a pager set up to mark added and removed
  lines by colour alone is the user's own setup. The built-in diff the companion falls
  back to keeps its `+` and `-`.

## Refused

These stay out of agent-filetree:

- **The eyebrow**, a small label above a heading. The code has none: the feed's
  `── Activity ──` rule titles a region and is not a label above a heading. Don't add one.
- **A palette of agent-filetree's own**, fixed hex values independent of the terminal's
  theme.
- **The travelling sheen bar** across a touched row, at the maintainer's request.
