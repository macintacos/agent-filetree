# agent-filetree design brief

*Audience: coding agents changing how agent-filetree looks, moves, or reads, and the
people who maintain its design direction.*

## The direction

agent-filetree is a terminal file tree that sits in a split beside a coding agent,
OpenCode or Claude Code, and shows what the agent reads, edits and runs. It is a tool to
operate, not to read: the user glances over from the agent's pane to see what is happening
now.

Every screen leads with what the agent touches now. In the tree, a coloured name at rest
means the agent changed the file this turn, and the signs at the right end of its row say
what the agent did to it. The footer's corner says what the tree can't show, such as a
running command, and shows the signs of the tools it last used. Repo state, such as line
counts, the branch and ages, is present but recedes.

Design for 34 columns by 41 rows first. The maintainer keeps the pane about that size. It
must also hold from 28 to 48 columns and at 16 rows.

## Principles

- **Let a coloured name mean the agent did it.** In the tree a name takes a hue only for
  the agent's work, and so does what a row ends with, apart from a conflict and a broken
  link, which need the user.
- **Let the icon before a name always say what the row is.** The agent's work changes its
  colour and never its shape, because the user finds a file by its icon. What was done
  goes to the right end, where there is room for more than one sign. No type is red,
  because red says trouble. A folder's icon is filled and blue, so the folders stand out
  from the files while their names stay the brightest text.
- **Show every operation as it happens.** The lights are what the user watches, so each
  call gets one. It starts once the harness has named the file and the row shows, and a
  quick call after another never swallows the first one's light.
- **Let what git ignores stay in the background.** Work on it opens nothing, and lights
  quietly on ignored rows alone.
- **Take every hue from the terminal's ANSI slots, and work out the greys.** The
  terminal's theme then supplies every colour, in dark and light, unless the user's
  `[theme.palette]` replaces a slot's, and agent-filetree ships no theme of its own. The
  greys and the grounds under rows are steps between the terminal's own background and
  text, because no slot is a reliable grey in every theme
  ([`exceptions.md`](exceptions.md)). The tokens stay in
  `crates/agent-filetree/src/theme.rs`.
- **Keep text bright.** Names take the terminal's own text colour, and the facts beside
  them a grey at 8:1. Among the greys for text, only `Dim` goes down to 4.5:1: for what
  git ignores, a file deleted in an earlier turn, a key that can't run and a search option
  that is off. Shapes keep 3:1. Each holds on whatever ground it lies.
- **Move only to show state, where a menu or a folder's rows came from, where a jump or a
  scroll went, or that the tree went to another folder.** While a call runs, a soft light
  crosses the touched row's icon and name again and again. It takes the colour of the
  badge the call leaves, else the tool's own colour, else cyan, the working colour. No bar
  crosses the row. When the call ends, the same light shows what it did: it writes a new
  name, strikes a deleted one, carries a moved one to its new row, and glows stronger for
  a bigger edit. A folder's files come out from under it, and it lights up when the
  agent's call opened it. A jump glides the view and the cursor to where it went. The view
  glides to the agent's newest work when none of it shows, then stays until that work has
  been still for a second. The wheel moves the view with the hand that turns it, and a
  fast scroll slows to its rest. A tree in another folder fades its rows in once, from the
  top down. What is new in the footer's corner comes up in place.
- **Keep the last few calls lit.** A touched name glows where the light has been, and the
  glow fades over eight seconds, so a glance shows where the agent has just worked.
- **Leave the selection to the user.** Only their own input moves the cursor. As folders
  open for the agent, a file it works on keeps its line of the screen first while the tree
  is the agent's, and the cursor's row does otherwise. The view scrolls to the agent's
  work only while the user leaves the tree alone.
- **Open a folder no further than the agent went.** It shows the touched files, and one
  quiet row counts the rest. Folders that lead to one place share a row.
- **Let a tool's shape say which tool it is, and its colour what it did.** A sign takes
  the colour of the badge its call leaves.
- **Never let a press land on a row the user didn't aim at.** A loss of focus leaves what
  the user is about to press alone. A new call keeps one row on its line: the agent's file
  first while the tree is the agent's, and the cursor's row otherwise. Other rows can move
  under the pointer, so a press just after that goes to the row the user saw.
- **Show a control where the pointer is.** The header's toggles appear under the pointer
  and leave with it, so a narrow pane rests on content.
- **On a touchscreen, show each control and make it look like a button.** A finger has no
  hover, so a control that waits for one can't be found. The header's toggles, `?`, the
  corner's icon, the switch, each hint, and the chevron and `⤢` of a page over the tree
  each lie on a ground of their own, and the toggles have words too. The menu's button is
  on the cursor's row. A tap close to a small control presses it.
- **On a phone, let the finger move the cursor and a tap act on it.** A row is thinner
  than a fingertip, so nobody has to hit one. A swipe moves the cursor of the tree or of a
  row's menu one row for each row the finger crosses, the way the finger goes. A tap
  anywhere on the tree acts on the row under that cursor. Two taps open that row's menu,
  and two more close it. While the menu is open, a tap anywhere in the pane runs its item.
  On the tree, only that row's peek, with its hints or its `⤢`, and its `⋮` have taps of
  their own. What has no cursor to act on, such as a page, moves with the finger. With no
  menu open, a swipe moves only what it started on, whatever the finger crosses. A mouse
  never gets any of this, on an iPad either.
- **Use vim keys everywhere, and give each action a pointer.** `?` opens the keys sheet,
  which groups every key, filters them and runs the one pressed.
- **Name the next few keys where the user is looking.** Nobody should need the keys sheet
  to find the way to a bigger view or back out of one. A quiet row names three or so keys
  that help with what is under the cursor, and changes with it. It never names a key that
  would do nothing. The keys sheet is for everything else.
- **Give the name the room.** In a narrow pane, drop counts, folders and words before you
  cut a name.
- **Say trouble in words.** A denial, a failure or a missing agent gets a word beside its
  glyph. Work that went well needs only its glyph. The Plain and Text glyph sets draw when
  `[theme] glyphs` asks for them. Its `auto` value picks Text when the locale isn't UTF-8
  or `TERM` is `dumb` or `linux`, and Nerd otherwise.
- **Frame only what stands beside the tree.** A page beside or below the tree, and a look,
  take a box-drawing frame, and the feed takes a rule above it. A frame around anything in
  a narrow pane costs two columns of code, so the page over the pane, the header, the
  footer and the lists have none. A peek takes one line down its left side, which joins it
  to its row.
- **In the tree, make only what is live bold**: the row a running call touches, the
  focused cursor's row and the control under the pointer. The ground under the last two
  tells them from the first. A long file's line count is the one exception. Elsewhere bold
  is also for what is live or under the cursor or the pointer, a page's name, the keys
  sheet's headings and a menu's picked item.
- **Join meta strings with middle dots**, as in `cargo test · 14s`.
- **Never let colour be the only signal.** Every badge and every activity kind has a glyph
  of its own, and a match and a mark each have a shape.
