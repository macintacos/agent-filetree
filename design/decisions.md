# agent-filetree design decisions

*Audience: coding agents changing how agent-filetree looks, moves, or reads, and the
people who maintain its design direction.*

Each entry records one design pick: what was asked, what was compared, what won, and why.
Add new entries at the top, dated.

## 2026-12-23: A key for dotfiles, with no seventh toggle

- **Asked:** how a user shows or hides dotfiles while the companion runs, where
  claude-code-filetree has an eye button (EXC-2518). This was picked while planning the
  change, with no mockup.
- **Compared:** a seventh toggle in the title row, or a key alone.
- **Won:** the `H` key alone. The footer then reads `dotfiles shown` or `dotfiles hidden`,
  and `[tree] show_dotfiles` sets how they start.
- **Why:** the 2026-12-09 entry "Toggles in the title row, one palette for keys, grep and
  jump", below, gave the title row six toggles, and a seventh would take two more cells
  from the root's name. Neo-tree and nvim-tree, two Neovim file trees, also use `H` for
  this.

## 2026-12-23: The feed's text when only unlisted kinds ran

- **Asked:** what an empty feed reads when the agent has made calls but `[activity] kinds`
  lists none of their kinds (EXC-2518). This was picked while planning the change, with no
  mockup.
- **Compared:** no other wording was tried.
- **Won:** `Only other kinds, hidden`, muted. When `O` also hides an edit of a listed
  kind, the feed reads `Only outside edits, hidden` instead.
- **Why:** the feed's two existing texts would be false. `No activity yet` denies calls
  the agent made, and EXC-2518 asks that `Only outside edits, hidden` not appear for lines
  the kinds filter hides.

## 2026-12-23: Lines named in replies in the jump picker

- **Asked:** where the companion lists the lines an agent's replies name (EXC-2507). This
  was picked while planning the change, with no mockup.
- **Compared:** a third list in the jump picker, a list drawn in the tree, or a region of
  its own.
- **Won:** the jump picker, on `gr`.
- **Why:** in a narrow split, a list in the tree or a region of its own would take rows
  from the tree and the feed. A region would also need its own keys, focus and scrolling,
  while the picker already has its keys and a filter line.

## 2026-12-23: Search spacing in the palettes only

- **Asked:** where claude-code-filetree's search spacing setting, a blank row above and
  below its search bar, applies here, and whether it is on by default (EXC-2519). This was
  picked while planning the change, with no mockup.
- **Compared:** spacing the palettes alone, or the footer's `/` prompt too; and on by
  default, as in claude-code-filetree, or off.
- **Won:** `[palette] spacing`, off by default. On, it spaces the filter line of the `?`,
  `g/`, `zi` and `go` palettes. The name search's `/` prompt takes no blank rows.
- **Why:** a palette's filter line sits above its results, as claude-code-filetree's
  search bar sits above its tree. The `/` prompt is in the one-row footer, so blank rows
  around it would shift the tree each time the prompt opened. Off keeps the look the
  maintainer already picked for the palettes, and leaves two more rows for results.

## 2026-12-23: A long file's line count in red

- **Asked:** how the tree flags a file with more lines than `[tree] long_file_lines`
  (EXC-2519). This was picked while planning the change, with no mockup.
- **Compared:** only the colour claude-code-filetree uses, red. No other style was tried.
- **Won:** red on the count in the Lines column, for a file strictly over the limit. A
  folder's total stays muted, and a git-ignored file stays dimmed.
- **Why:** the count is already on the row, so the flag takes no room, and a reader who
  can't see the colour still has the number. Red also means deleted, as in the `-n` count
  of deleted lines. That count has its own column and a minus sign, which tell the two
  apart.

## 2026-12-23: The upstream before the git call

- **Asked:** which gives way on a narrow branch row, the upstream's name that
  `[branch_row] upstream` turns on or the agent's last git call (EXC-2519). This was
  picked while planning the change, with no mockup.
- **Compared:** the upstream gets the room first, or the git call does.
- **Won:** the upstream. It shows whole when it fits beside the branch, the arrows and the
  dirty count, and otherwise not at all. The git call then shows whole if it still fits.
- **Why:** the user asked for the upstream by turning the setting on. Whether it shows
  depends only on the pane's width and the branch's state, so it never comes and goes as
  the agent's calls arrive and age. An upstream too long for the row leaves its room to
  the git call.

## 2026-12-23: Palette overrides by slot

- **Asked:** what a `[theme.palette]` key names, and how an override reaches the screen
  (EXC-2517). This was picked while planning the change, with no mockup.
- **Compared:** keys by ANSI slot, such as `cyan` and `bright_black`; keys by role, such
  as `accent` and `muted`; or setting the terminal's own palette with OSC 4, the escape
  sequence that redefines a slot.
- **Won:** keys by slot, under the 16 names terminal themes use. The companion redraws
  each overridden slot after its views have drawn.
- **Why:** every view already draws in a slot, so an override means "draw this slot as if
  the terminal had this colour". Several roles share a slot today, so role keys would
  first need about 20 style constants turned into runtime values. With OSC 4, a crash
  would leave the user's shell recoloured.

## 2026-12-22: The feed's outside glyph

- **Asked:** how a feed line shows that its edit names a file outside the session's
  project (EXC-2506). This was picked while planning the change, with no mockup.
- **Compared:** recolouring the kind's glyph; drawing the path yellow, as the tree draws a
  link that leads out of the root; a word, such as `outside`; or a glyph of its own before
  the path, in the default text colour.
- **Won:** the glyph before the path: an external-link icon with a Nerd Font, `↗` in the
  Plain set and `!` in the Text set.
- **Why:** the kind's glyph already says by its colour what the call did, so a recoloured
  one would hide a denied edit's red. Yellow already means edited in the feed. A word
  takes more of the path's room, which is short because the companion takes only 35% of
  the window by default. A glyph costs two cells and gives no colour a second meaning.

## 2026-12-22: The title row's hover tips

- **Asked:** what the 2026-12-09 entry "Toggles in the title row, one palette for keys,
  grep and jump", below, leaves open about the hover tips (EXC-2624). These were picked
  while planning the change, with no mockup.
- **Compared:**
  - **Several keys**, when a user binds more than one to what a click does: the tip shows
    all of them, or only the first.
  - **Wording**, for the toggles other than sort: what a click does, or the toggle's name
    and state.
  - **Outside a git repository**, where there is no branch row: the tip covers the row
    under the title row, or the tree moves down to make room.
  - **A tip against the pane's right edge**, when a click changes its length: its start
    moves so the new wording fits, or it stays put.
  - **After a key clears the tip:** the next pointer move brings it back, or only leaving
    the toggle and returning does.
- **Won:**
  - **Several keys:** all of them, joined by spaces as the `?` palette joins them. An
    unbound toggle's tip has no parentheses.
  - **Wording:** what a click does, such as `expand every folder (zR)`,
    `close folders the agent opened (zA)` and `hide the preview (P)`.
  - **Outside a git repository:** the tip covers the row, even when that row is an open
    palette's filter line, where the filter's text cursor still shows, or the top border
    of a preview beside the tree.
  - **Against the right edge:** the tip's start moves, by at most the change in its
    length: one cell for auto-collapse at 48 columns.
  - **After a key:** the next move brings the tip back, even within the same toggle.
- **Why:**
  - **Several keys:** EXC-2624 asks for the toggle's keys, and by default what a click
    does has one.
  - **Wording:** the 2026-12-09 entry asks for what a click does from the toggle's state
    now.
  - **Outside a git repository:** the cover lasts only while the pointer rests on a
    toggle, and any key clears it, so typing always uncovers the filter line.
  - **Against the right edge:** "never moves" in the 2026-12-09 entry is about following
    the pointer and animating, and the tip does neither.
  - **After a key:** bringing the tip back only after the pointer leaves the toggle would
    need the companion to remember which toggle a key dismissed.

## 2026-12-22: The cursor band

- **Asked:** what "Toggles in the title row, one palette for keys, grep and jump", below,
  leaves open about the cursor row's band (EXC-2623). These were picked while planning the
  change, with no mockup.
- **Compared:**
  - **A diff pager's background on the cursor line:** it stays, or it gives way to the
    band.
  - **Dimmed text**, such as an ignored row's: it stays dim on the band, or it doesn't.
  - **Step size**, for a text colour with less than 4.5:1 contrast on the band: 1% or 2%
    of the way to the foreground at a time.
  - **A marked cursor row:** the mark's fill over the band, or the band over the mark.
- **Won:**
  - **A diff pager's background:** gives way, and the pager's text colours step as a
    slot's do, except 256-colour text (indexes 16–255).
  - **Dimmed text:** not dim on the band.
  - **Step size:** each step is 2% of the distance from the original colour to the
    foreground.
  - **A marked cursor row:** keeps the mark's fill, so bold alone tells it from other
    marked rows.
- **Why:**
  - **A diff pager's background:** delta fills whole added and removed lines, so keeping
    its fill would hide the cursor. The pager's text colours were picked for the
    background they lost, so they step to stay readable. The companion doesn't ask the
    terminal for the 256-colour indexes, so it can't step those.
  - **Dimmed text:** dimming would take an ignored row's text back under 4.5:1.
  - **Step size:** EXC-2623 lists the stepped colours it expects, and only 2% steps
    reproduce them.
  - **A marked cursor row:** the 2026-12-09 entry "Toggles in the title row, one palette
    for keys, grep and jump" says a mark keeps its fill.

## 2026-12-22: The `g/` and `zi` palettes

- **Asked:** what "Toggles in the title row, one palette for keys, grep and jump", below,
  leaves open about the `g/` and `zi` palettes (EXC-2621). These were picked while
  planning the change, with no mockup.
- **Compared:**
  - **`<CR>` on a hit:** leaving the hits open, as the old list did, or closing the
    palette.
  - **Keys in `zi`:** a list that takes `j`, `k` and `q` until `/` starts the filter, as
    in the `?` palette, or a filter that always has the keys.
  - **The cursor row while the `g/` query has the keys:** drawn on a hit, or not drawn.
  - **Notices**, such as `invalid regex`: at the right end of the query line, or on a line
    of their own under the hits.
- **Won:**
  - **`<CR>` on a hit:** closes the palette, after revealing the file and opening the
    preview at the hit's line.
  - **Keys in `zi`:** the filter always has them, so `j`, `k` and `q` are text.
  - **The cursor row:** not drawn while the query has the keys.
  - **Notices:** on their own line, which the hits always leave free.
- **Why:** an open palette would cover the tree and the preview that `<CR>` just moved.
  The cost is that `j<CR>j<CR>` no longer steps through the hits. EXC-2621 asks for a jump
  picker filtered by typing, and `/` has to be typable in a path. With no cursor row under
  the query, a highlighted row always means `<CR>` acts on that hit, not on the query. The
  query line drops its right end when the query is long, so a bad regex there could go
  unseen.

## 2026-12-22: The title row's toggles

- **Asked:** what "Toggles in the title row, one palette for keys, grep and jump", below,
  leaves open about the toggles (EXC-2622). These were picked while planning the change,
  with no mockup.
- **Compared:**
  - **Preview and feed glyphs:** pane icons, or an eye for the preview and an RSS icon for
    the feed.
  - **Click target:** the glyph alone, or the glyph and the blank cell after it.
  - **Folds glyph:** what a click does, or whether folders are open now.
  - **Folds, with a folder left open inside a closed one:** it counts as open, or it
    doesn't.
- **Won:**
  - **Glyphs:** one for each of the 13 states, in each glyph set. With a Nerd Font, sort
    is letters, a branch or a clock; folds is the collapse-all or expand-all icon;
    auto-collapse is a timer; the preview is a right sidebar; the feed is a bottom panel;
    and details is an information sign. Each on/off toggle uses its icon's off form when
    off. In the Text set, sort is `N`, `G` or `M`, folds is `-` or `+`, and the four
    on/off toggles are `A`, `P`, `F` and `I`, lower case when off.
  - **Click target:** both cells.
  - **Folds glyph:** what a click does, minus to collapse all and plus to expand all.
  - **Folds, with a folder left open inside a closed one:** it doesn't count as open, so
    the toggle offers expand all.
- **Why:** the eye already means a read, and the pane icons show where each region sits.
  One cell is a small target, and taking the blank one leaves no cell between toggles that
  ignores a click. EXC-2622 says the folds toggle offers one action or the other. A folder
  open inside a closed one shows nothing, so offering expand all matches the screen.

## 2026-12-22: The `?` palette

- **Asked:** what "Toggles in the title row, one palette for keys, grep and jump", below,
  leaves open about the `?` palette (EXC-2620). These were picked while planning the
  change, with no mockup.
- **Compared:**
  - **Frame:** a frame, or none.
  - **Height:** one that follows the filter, or the full height between the branch row and
    the footer.
  - **60 to about 74 columns**, where the longest description meets its group: dropping
    the group, or cutting the description.
  - **Feed-only keys**, such as `inspect`'s: always runnable, or grey unless the feed
    holds the keys.
  - **`<CR>` in the filter:** only leaving the filter, or running the entry under the
    cursor.
- **Won:**
  - **Frame:** none.
  - **Height:** the full height.
  - **60 to about 74 columns:** the description is cut, and the group stays.
  - **Feed-only keys:** dark grey, and `<CR>` does nothing on them, unless the feed holds
    the keys.
  - **`<CR>` in the filter:** runs the entry in one press.
- **Why:** the palette isn't a separate pane, so it takes no frame, and a height that
  followed the filter would jump at each letter. EXC-2620 drops the group only below 60
  columns. Running an entry does what pressing its key does, except that `quit` always
  quits, and `inspect`'s key opens inspect only in the feed. The maintainer asked for
  `<CR>` to run an item, and typing already puts the cursor on the first match.

## 2026-12-21: The diff in inspect

- **Asked:** how inspect's details and its diff share a short pane, and what inspect says
  of a path the tree can't show (EXC-2617). These were picked while planning the change,
  with no mockup.
- **Compared:** for the layout, details pinned above a diff that scrolls, or one column
  that scrolls whole. For a path the tree can't show, the preview's
  `not in a git repository`, or a notice of inspect's own.
- **Won:** one scrolling column of the details, the rule and the diff. A path the tree
  can't show reads `outside the tree`, and inspect doesn't ask for its diff.
- **Why:** at 80×24 inspect has six rows and a plain edit's details take five, so pinned
  details would leave room for the rule and no diff. One column also makes long details
  reachable. `not in a git repository` would be false for a file in another repository, or
  for one in this repository above the tree's root. Reading that diff would also run the
  pager the other repository's config names.

## 2026-12-21: Feed rails and labels

- **Asked:** how rails and labels behave where "Activity feed", below, leaves room
  (EXC-2615). These were picked while planning and reviewing the change, with no mockup.
- **Compared:** a label dropped whole in a narrow pane, as the old tag was, or cut; a
  label on the first line its rail crosses, or on the subagent's own first line; a lane
  that frees at a subagent's last line, or only once the subagent also stops looking
  active; and which comes first, the label or a denied call's reason.
- **Won:** the label sits on the subagent's own first line on screen, and a narrow pane
  cuts it. A denied or failed call's reason comes before the label. A lane frees once its
  subagent's last line is above the next one's first and it no longer looks active. `╰`
  goes on the line after the last call. Where rails share a lane, `╭` shows over `├`, then
  `│`, then `╰`.
- **Why:** the companion takes 35% of the window by default, where the old rule would hide
  `general-purpose` on every line, and the label now has only one line to show on. A label
  on another agent's line would credit it with the wrong call. Two subagents that have
  each made one call would share a lane if only the last line counted. A reason is the
  only thing on its line that says what went wrong, while the title rule also names each
  subagent's type where it fits.

## 2026-12-09: Toggles in the title row, one palette for keys, grep and jump

- **Asked:** What replaces the footer's key hints, how the `?` overlay lets a user find
  and run a key, where clickable toggles for common behaviour live and how a user learns
  what one does, how the cursor row draws, and what colour a search match takes. This
  supersedes § Key hints (footer hints that follow focus).
- **Compared:** Three captured builds. A put `?` and six glyph toggles in the footer and
  flowed the `?` list into columns. B put the toggles in the title row and opened `?`,
  `g/` and `zi` in one palette at the top. C put labelled switches in the footer and
  raised every list from it as a sheet, filtered in the footer. On B, the cursor row drawn
  as reverse video against a soft band.
- **Won:** B.
  - **Title row:** the root's name, then sort, folds, auto-collapse, preview, feed and
    details as glyph click targets that stay visible with a prompt open; the session
    labels give way first. Details is a new toggle on `I`.
  - **Hover:** when the pointer rests on an icon, the row under the title row shows what a
    click does from its state now and its key, such as `sort: name → git (og)`. The tip
    starts under the icon, never moves, and clears when the pointer leaves.
  - **Footer and palette:** the footer's hint is `?` alone. `?`, `g/` and `zi` open one
    palette under the branch row: a filter line, then one row per result with a cursor.
    For `?`, each key names its group at the right. `<CR>` runs, and `<Esc>` clears the
    filter, then closes. The name search keeps its footer prompt.
  - **Cursor row:** every cursor row is bold on a band a tenth of the way from the
    terminal's background to its foreground, both read from the terminal at start-up. A
    colour that falls under 4.5:1 on the band steps toward the foreground. A mark, a flash
    or a match keeps its fill. Reverse video is the fallback when the terminal doesn't
    answer.
  - **Match colour:** a match is reverse video.
- **Why:**
  - "I would rather just show "?" as a shortcut for showing the shortcuts, allowing users
    to search through shortcuts, and provide icons that a user can click on (with the
    mouse) to enable / disable common functionality (changing behavior, sorting, expanding
    / collapsing folders, showing details, stuff like that)." and ""/" to search within
    the overlay, and pressing "enter" on an item executes it".
  - "I think I like the titlebar the most, but when hovering with the mouse, it would be
    nice if there was some kind of auxiliary text that would describe what clicking on it
    would do."
  - On the cursor row: "it should look relatively subtle - right now in van helsing for
    example, the current selection is white, which just looks garrish. it should be closer
    to the background color, and then compensate the other colors for the background and
    foreground to match".
  - No ANSI slot sits near Alucard's ground, so the band is the first colour not taken
    from a slot. Default text reads at 14.6:1 on it in Van Helsing and 12.5:1 in Alucard.
  - Reverse video leaves yellow meaning edited; on the Ripple tree, black on yellow
    vanished on an edited name.

## 2026-12-09: Activity feed

- **Asked:** how dense a feed line is, how a call is inspected, and where the last git
  call shows. Artifacts: <https://claude.ai/artifact/Ft2TGHjx6B4kcWM7KvuaCQ> ("Ledger
  activity feed"), <https://claude.ai/artifact/V6JGpkK7smL8koLHNAUfzF> ("Dense activity
  feed") and <https://claude.ai/artifact/PDwDush88MBHyktxAt2dvU> ("Lanes activity feed"):
  real captures of a scratch build following a demo Claude Code session, in Van Helsing
  and Alucard, with each field's source and each colour's contrast.
- **Compared:** "Ledger" (today's line in the tree's colours, inspect on `l`); "Dense"
  (numbers, duration and subagent columns, inspect that follows the cursor); and "Lanes"
  (clock times and a rail per subagent, inspect on `<Space>`).
- **Won:** Lanes, with relative ages in place of its clock times. Each line starts with
  today's age (`1m`, `16m`), or the pending glyph while the call runs. A gutter of lanes
  gives each subagent a rail of its own (`╭ ├ │ ╰`), labelled once with its type, up to
  three lanes. Kind glyphs take their call's badge colour, cyan only while it runs, and
  denials are red like failures. `<Space>` peeks: inspect opens in the preview's place,
  follows the cursor, and gives the call's start time and duration. `<Esc>` closes it, and
  `l` still reveals. The last git call moves to the branch row as `· committed 16m ago`.
- **Why:** the maintainer asked for "being able to navigate through the history of the
  session and even "inspect" different items in the feed", "information dense but also
  clear", and for all of it to "require 0 involvement from the agent; the filetree is
  operating completely independently, as an "observer"". Lanes make parallel subagent work
  read as parallel, all from hook payloads and the event stream. On the line's time, the
  maintainer said: "I think I like almost all of Lanes, but with relative timestamps (like
  "1m", "5m", etc). I think that would probably read the best." The clock time stays in
  inspect. Moving git to the branch row ends the doubled commit, because nothing under the
  feed can be read as a feed line.

## 2026-12-09: Tree shimmer and badges

- **Asked:** how a touched row's icon and name shimmer, how long, and which colour each
  badge, shimmer and resting name takes, within the tree-and-badges interview's answers
  (Q1–Q8); then how strong the light should be. Artifacts:
  <https://claude.ai/artifact/VUtBvk35BLkY7UPinBgzoh> ("Glint tree shimmer"),
  <https://claude.ai/artifact/1azen6o6yrJqYWqqn97gYU> ("Ink tree shimmer", revised),
  <https://claude.ai/artifact/LB6HBeGZg7GEJExECohX54> ("Comet tree shimmer") and
  <https://claude.ai/artifact/YA1eQQPeKPq2KGoS4tbrFG> ("Ripple tree shimmer": three
  strengths; the version first compared and the live version are in its history): real
  captures of scratch builds following a Claude Code session, in Van Helsing and Alucard,
  at their real timings.
- **Compared:** "Glint", "Ink" and "Comet"; then Ink revised so nothing on a lit row dims,
  against "Ripple", a light in the same colour crossing the name three times in 3 s.
  Ripple was picked and made live. Its light, the bright variant of the colour, was too
  faint, so three strengths of it were compared side by side: 1 · White head (a bold white
  head, the bright variant either side, five cells), 2 · Beam (a two-cell white head, and
  the whole name bold while the call runs) and 3 · Block (Beam with the head as a two-cell
  block of the colour on the name's letters).
- **Won:** "Ripple", live, at strength 3 · Block. A light crosses the icon and name once a
  second from the call's start until it succeeds, fails or is denied, at least once,
  finishing the pass in progress. Its head is a two-cell block of the call's colour behind
  the name's letters (reverse video), white over the icon and the space after it, with a
  bright-variant cell and then a bold colour cell either side; the whole name is bold
  while the call runs, and the last pass hands back the weight. The name then rests in its
  badge's colour for as long as the badge shows: read blue, edited yellow, created green,
  deleted red, committed and pushed the default text colour. A search, shell or other call
  ripples cyan and never rests: one more pass hands the name back to the colour it had, as
  it does after any ripple whose colour differs from the row's badge. `RIPPLE_CAP` (2 min)
  stops a call whose end never arrives. Nothing dims. Folders and git's `R` leave blue.
  The sheen and `SHIMMER_FADE` go.
- **Why:** "I think I like the ripple the most. however, I want to make sure that the
  color remains after the animation is completed. And honestly - it shouldn't be static.
  the ripple shimmer should continue as the agent is accessing / manipulating the folder
  or file in question. it should only stop shimmering when the agent has completed its
  operation on the related file or folder, and the color should remain when its complete
  (no longer shimmering, but the folder and file should remain the main color of the
  shimmer, if that makes sense)". Then: "The ripple now seems really way too subtle, it
  needs to be more obvious that it's happening. it's almost there though, I like the
  direction we're going". On Van Helsing a colour and its bright variant are ΔE 2 to 7
  apart, and a white head only ΔE 14 to 15 from yellow and cyan, so only a block of the
  colour stands out from an edit's yellow and a search's cyan.
- **Open:** a search names its folder at its start, but shell and other calls name no
  paths in their start, so they ripple only once they end; cyan means both the accent and
  a call in progress on the tree; the feed's kind glyphs and the header's magenta branch
  beside its yellow dirty count; the guarded lock's 4.1:1 on Alucard; whether the block
  reads as the rejected bar.

## 2026-12-09: File and diff preview

- **Asked:** what the preview is for, which view it opens in, and how its diff looks. An
  interview with no mockups: the maintainer ruled them out once the diff became the user's
  own diff pager.
- **Compared:** git's diff against only the agent's own changes, or the agent's hunks
  marked; diff first against the view last left on; a diff the companion draws against the
  user's diff pager.
- **Won:** the diff the user's git shows, drawn by the pager their git config names, such
  as delta, in the preview and in the feed's inspect view. Without one, the built-in diff
  stays as it is. A file with changes opens in the diff view, and a file with none in the
  file view; `d` still switches.
- **Why:** the maintainer uses the preview "mostly checking what the agent changed in a
  file. if I want to view the file directly, I'll open it from there in my editor of
  choice", asked to "just show me the diff", and then said "the diff view should be
  whatever diff tool is used in the user's gitconfig. I don't think we need to come up
  with mockusp for this". A diff that looks the way the user reads diffs everywhere else
  needs no new design of its own.

## 2026-12-09: The whole direction

- **Asked:** whether to accept the direction as one summary: the brief, the palette, the
  motion, the keys, and what is kept from today.
- **Compared:** "Accept it" and "Accept with changes".
- **Won:** "Accept it", with no changes.

## 2026-12-09: Touch motion

- **Asked:** not asked; the maintainer requested it: "I want the filenames themselves to
  shimmer as they're being worked on (color-coded shimmers of course) - I don't like the
  way that there's a bar that "travels" across the file row or something".
- **Compared:** the maintainer's request against today's sheen, with no A/B.
- **Won:** a touched file's name shimmers on its own letters, in its kind's colour. The
  sheen band (`theme::sheen_style`, `SHEEN_*`, `sheen` in `ui/tree_view.rs`) goes.
- **Why:** the maintainer's own request. Not built yet: the tree-and-badges redesign
  (EXC-2603) builds it.

## 2026-12-09: Key hints

- **Asked:** where key hints live. No artifact.
- **Compared:** "Footer hints follow focus", "Keep '? help q quit'", and "Hints on each
  region's frame".
- **Won:** footer hints that follow focus, on the tree, the feed, the preview or a prompt;
  `?` still lists every key.
- **Superseded:** by "Toggles in the title row, one palette for keys, grep and jump",
  above (EXC-2618). `?` becomes the footer's only hint and opens a palette of every key.

## 2026-12-09: Palette

- **Asked:** where the colours come from. Artifact:
  <https://claude.ai/artifact/DJhKPnVabjFoTu1FsihxyC> ("agent-filetree palette"): real
  captures of the companion following a Claude Code session in a scratch repo, rendered in
  the maintainer's own terminal themes, Van Helsing (dark) and Alucard (light), with each
  slot's roles and its contrast under the Web Content Accessibility Guidelines (WCAG) and
  the Accessible Perceptual Contrast Algorithm (APCA).
- **Compared:** "ANSI slots, de-collide per surface"; "ANSI slots exactly as today", which
  records today's mapping and accepts its overlaps; and "Its own truecolor palette", fixed
  hex values independent of the terminal's theme.
- **Won:** ANSI slots, de-collided per surface. The palette stays the ANSI-named styles in
  `theme.rs`, so no new values were picked.
- **Considered and not shown:** a palette that took hue away from activity that changes
  nothing, lighting reads, searches and shell calls in bold default text. It was built and
  captured, then dropped before the maintainer saw it, because it breaks the maintainer's
  "color-coded shimmers" request.
- **Open:** these collisions, where one slot means two things, are for the per-surface
  redesigns to resolve:
  - **Cyan** is the accent (marks, the focused border, the keys in `?`, the instruction
    glyph), and also the Pushed badge and the `@@` hunk header of the built-in diff the
    preview falls back to. The File and diff preview entry keeps that diff as it is, its
    cyan `@@` and bold file path included, beside the accent frame.
  - **Blue** is folders, and also the Read badge, the read shimmer and git's `R`, so a
    file being read briefly looks like a folder.
  - **Yellow** is change (a modified file, an edit, the write shimmer, the branch's dirty
    count). It also marks warnings, a link out of the root, and the `/` search match's
    background.
  - **On Alucard, yellow and magenta are both pink:** its yellow slot is `#c025ba` and its
    magenta `#c70f6f`, so a modified `M` looks like a commit, the branch or the search
    shimmer.
  - **Light red**, the git shimmer, sits beside red: deletions, errors and denials.
  - **Magenta and light magenta:** the branch and commits are magenta, and a guarded lock
    is light magenta, which most themes draw as a lighter shade of the same hue.
  - **Contrast on Alucard** (background `#f7f5f2`): light red (`#f81622`, the git shimmer)
    is 3.8:1, and light magenta (`#e41380`, a guarded lock and the guard count) is 4.1:1,
    both under the 4.5:1 text floor. Red, yellow, blue and cyan sit at 4.6:1, just above
    it. Every slot the companion uses clears 4.5:1 on Van Helsing (background `#0b0d0f`).
- **Settled since:** the search match no longer takes yellow; see "Toggles in the title
  row, one palette for keys, grep and jump", above.

## 2026-12-09: Brief

- **Asked:** what every screen leads with. No artifact.
- **Compared:** "What the agent touches now", "Agent activity and repo state, equally",
  and "The repo's state first".
- **Won:** what the agent touches now. Lit filenames, badges and the activity feed lead;
  repo state recedes.
