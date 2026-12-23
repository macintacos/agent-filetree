# agent-filetree design brief

*Audience: coding agents changing how agent-filetree looks, moves, or reads, and the
people who maintain its design direction.*

## The direction

agent-filetree is a terminal file tree that sits in a split beside a coding agent,
OpenCode or Claude Code, and shows what the agent reads, edits and runs. It is a tool to
operate, not to read: the user glances over from the agent's pane to see what is happening
now.

Every screen leads with what the agent touches now. In the tree, colour means the agent
did it: lit filenames and badges stand out against a grey tree. The footer's corner says
what the tree can't show, such as a running command. Repo state, such as line counts, the
branch and ages, is present but recedes.

Design for 34 columns by 41 rows first. The maintainer keeps the pane about that size. It
must also hold from 28 to 48 columns and at 16 rows.

## Principles

- **Let hue mean the agent did it.** In the tree only the agent's work takes a colour,
  apart from a conflict and a broken link, which need the user. Names, counts and icons
  the agent left alone take a grey.
- **Take every hue from the terminal's ANSI slots, and work out the greys.** The
  terminal's theme then supplies every colour, in dark and light, unless the user's
  `[theme.palette]` replaces a slot's, and agent-filetree ships no theme of its own. The
  greys and the grounds under rows are steps between the terminal's own background and
  text, because no slot is a reliable grey in every theme
  ([`exceptions.md`](exceptions.md)). The tokens stay in
  `crates/agent-filetree/src/theme.rs`.
- **Keep text at 4.5:1 and shapes at 3:1**, on whatever ground they lie.
- **Move only to show state, or where a menu came from.** While a call runs, a soft light
  crosses the touched row's icon and name again and again. It takes the colour of the
  badge the call leaves, or cyan, the working colour, for a call that leaves none. No bar
  crosses the row.
- **Never move what the user is about to press.** The wheel, a new call and a loss of
  focus leave the row under the pointer where it is, or the press goes to the row the user
  saw.
- **Show a control where the pointer is.** The header's toggles appear under the pointer
  and leave with it, so a narrow pane rests on content.
- **Use vim keys everywhere, and give each action a pointer.** `?` is the footer's only
  key hint. It opens the keys sheet, which groups every key, filters them and runs the one
  pressed.
- **Give the name the room.** In a narrow pane, drop counts, folders and words before you
  cut a name.
- **Say trouble in words.** A denial, a failure or a missing agent gets a word beside its
  glyph. Work that went well needs only its glyph. The Plain and Text glyph sets draw when
  `[theme] glyphs` asks for them. Its `auto` value picks Text when the locale isn't UTF-8
  or `TERM` is `dumb` or `linux`, and Nerd otherwise.
- **Frame only what stands beside the tree.** A page beside or below the tree, and a look,
  take a box-drawing frame, and the feed takes a rule above it. A frame around anything in
  a narrow pane costs two columns of code, so the peek, the page over the pane, the
  header, the footer and the lists have none.
- **In the tree, make only what is live bold**: the row a running call touches, the
  focused cursor's row and the control under the pointer. The ground under the last two
  tells them from the first. A long file's line count is the one exception. Elsewhere bold
  is also for what is live or under the cursor or the pointer, a page's name, the keys
  sheet's headings and a menu's picked item.
- **Join meta strings with middle dots**, as in `cargo test · 14s`.
- **Never let colour be the only signal.** Every badge and every activity kind has a glyph
  of its own, and a match and a mark each have a shape.
