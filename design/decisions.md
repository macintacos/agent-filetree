# agent-filetree design decisions

*Audience: coding agents changing how agent-filetree looks, moves, or reads, and the
people who maintain its design direction.*

Each entry records one design pick: what was asked, what was compared, if anything, what
won, and why. Add new entries at the top, dated.

## 2027-01-01: The tree scrolls to the agent's work

- **Asked:** "shift the viewport to reveal the files that are being acted on as the agent
  acts on them", "smoothly" but "quickly". It should "move to the first batch of files",
  "stop there to show the animation", and move on only when "a certain amount of time has
  passed" with no animation. "I want it to be that the viewport isn't shifting around
  erratically."
- **Won:** the view glides to the agent's newest work when none of it shows. It stays
  until the last light on screen has been out for a second, and for as long as a call runs
  on a file there.
- **To the newest work,** not through each batch it missed. Those files keep their signs,
  and the view would fall further behind a fast agent with each one.
- **A light keeps the view, a glow doesn't.** The glow lasts eight seconds, so if it kept
  the view too, the view would hardly ever move.
- **The agent's file keeps its line** before the cursor's row as folders open, until the
  user takes the tree. This follows from what was asked, that the view stay with the files
  being worked on. The maintainer has not been asked about it by itself.
- **The user comes first:** after a key, a click or a scroll the view is theirs until they
  leave the pane or press `f`. The agent's directory already worked that way.
- **No setting of its own:** `[shimmer] enabled = false` takes away the glide, as it does
  every other. The view still goes to the work.
- **Speed:** the maintainer compared 150, 240 and 360 ms on the preview board and picked
  240.
- **Replaces:** the cost in "The selection stays where the user left it", below, that
  folders opening above the cursor can push the agent's files off screen.
- **Costs:** the cursor can end up off screen. The next key that moves it brings the view
  back to it.

## 2027-01-01: The editor's key is named on every file

- **Asked:** "anywhere where the current "selection" is a file in the project, I should be
  able to open it with `e` and the shortcut should be shown for me".
- **Won:** `e` opens the file the keys are on, in the tree, a peek, a page, a look, the
  feed, a call's page, a text search's hits and a review. The hints name it in each.
- **The key was there and nobody knew:** only a page over a narrow pane named it, last in
  its row. In the feed it opened the tree's file, not the call's.
- **Four hints take short words, not three,** so a 34-column pane still names `next file`
  after it.
- **On a page, `fullscreen` stays ahead of `next change`,** because it is the way to read
  a file that a narrow pane wraps.
- **`$EDITOR` is the default,** and `[editor] command` overrides it. Not `$VISUAL`, which
  can name a program with a window of its own.
- **Only in Rex,** which floats the editor. Outside it, `e` can't work, so nothing names
  it.
- **In a review, `edit` comes before `back` and `next change`,** because someone who taps
  finds the small thing to fix in the diff. `next change` shortens to `next`, so a
  34-column pane names all four.
- **Nothing opens for a file that is gone,** because saving in the editor would create it
  again. The footer says `this file is gone`.
- **Costs:** a 34-column pane no longer names `fullscreen` in the tree. The peek and the
  page still do. In a review's diff with a comment saved, it names neither `back` nor
  `next change`. The `‹` at the top goes to the list, which names `back`.

## 2027-01-01: A review starts from what the user is reading

- **Asked:** "switch to the "touched" view, open the agent filetree in a zoomed in pane,
  and then start commenting / drafting comments / making code suggestions" that end up
  "submitting" to the agent. The prompt should be "concise but clear about what line or
  line ranges i commented on" and "what type of feedback it is (i should be able to choose
  the type of comment im submitting)".
- **Won:** `c` works on a page and in the tree too. It opens the review on the same line
  with the box ready, and keeps what the user types before the box is there. `r` goes to
  the same line without a box. On a phone, the words `comment` and `review` do both.
- **Not a second place to comment:** a box on the page would need its own list, drafts and
  submit. The review has those, so the page leads there.
- **Four types, one key:** `Feedback`, `Issue`, `Question` and `Nit`, which `<Tab>` goes
  through while the user types. A menu before the box would ask for the type before the
  user knows it. `Feedback` is what a comment starts as, so the type costs nothing to
  someone who doesn't pick one.
- **A suggestion is kept apart from the comment's words.** The box shows it as code under
  `suggests`, with no backticks, because a caret that could reach the backticks broke the
  block as the user typed. The prompt writes it as a `suggestion` block, because agents
  know that form from GitHub. It starts as the lines it replaces, so a small fix is a
  small edit.
- **Types aren't told apart by colour.** Each card and row names its type in words. A hue
  for each would compete with the diff's green and red.
- **Short paths:** the prompt names a file from the session's directory, as `@` does. The
  absolute path took most of the line.

## 2027-01-01: A file's diff starts where the branch did

- **Asked:** "the view should show a diff between the current file contents and the
  contents of the file at the beginning of the branch - not compared to the last commit.
  that way i can always see what an agent changed".
- **Won:** a peek, a page and a call's page compare with the commit the review compares
  with, and say so: `diff since main`. A file that the branch committed opens on its diff,
  where it used to open on its lines.
- **The tree's counts stay those since the last commit,** as its colours do, because they
  say what is left to commit. So a row can count fewer lines than the page beside it, and
  the page's `since main` is what tells them apart.
- **Replaces:** `changes since the last commit` and `unchanged since the last commit`,
  which now show only without a branch to compare with.

## 2026-12-30: What git ignores never opens by itself, and lights ignored rows alone

- **Asked:** "only the folder itself should animate if it's currently visible, and only
  the ignored files that are *already visible* should animate. we should not be opening
  these folders automatically in any situation".
- **Won:** a call on an ignored file opens no folder, and lights only its own row or the
  nearest ignored folder's that shows. A closed folder that git doesn't ignore stays dark.
  The companion reads git's ignore rules on disk before each frame decides.
- **Why they opened:** the tree knew only what its last read of git had named, so a
  `.venv` that a command had just made passed for a folder the user cares about.
- **Replaces:** the light on the nearest row of any kind, below, and `@` in a prompt
  opening the folders above a file that git ignores.
- **Costs:** work on an ignored file inside a closed folder that git doesn't ignore shows
  only in the feed and the corner. `zg` still shows it all.

## 2026-12-30: A mode to review a branch in

- **Asked:** "put the agent-filetree into a 'mode' where I can actually review the code
  that an agent has changed", much as the maintainer's own changeset.nvim does, with "a
  sidebar where I can go through the various changes", comments "on one or more lines at a
  time", and a submit that pastes them "into the attached claude code or opencode
  session". "I want the current selection to be a line of text", and "a unified diff in
  the previewer when I'm in that mode, since that's easier to walk through".
- **Won:** `r` opens every change of the branch as one diff, beside a list of its files
  and comments, across the whole window. The maintainer saw it on the preview board as a
  mock first, then running.
- **One diff, not one for each file:** `j` and `]c` go on from one file into the next, so
  the user never has to open one. The list is for going to a file out of turn.
- **Lines only:** the cursor is a whole line, and a selection is lines of one file. There
  is no caret outside the box a comment is typed in.
- **The box opens in the diff,** under the lines it is about, so they stay in sight while
  the user types. `<CR>` starts a new line there, and `<C-s>` saves, because a comment
  often takes more than one line. Leaving the box never loses text: it stays as a draft.
- **`r` for the key:** it was free, and the pair `]r` and `[r` goes through the comments.
  In a review, `c`, `d` and `S` are the review's own, though `d` means something else in
  the tree.
- **Submit pastes and stops.** The user reads the prompt and sends it, because a review is
  often followed by one more sentence. `u` brings the comments back.
- **Comments on `Hover`, not in a border:** a border around each would cut the diff up. A
  step of ground shows where one starts and ends, and the sign says it without colour.
- **Costs:** the review covers the agent's pane, so its line names what the agent does.
  The base comes from git alone, not from the pull request, and no key picks another.

## 2026-12-30: A folder's files come out of it

- **Asked:** "nice animations too when folders are expanded and files are revealed", and
  "when an agent acts on the file, the folder should still animate opening and the files
  should animate coming out of the folder. subtle but quick."
- **Won:** the new rows come out from under their folder in 280 ms while the rows below
  make way. Each starts faint in the folder's icon column and slides to its indent. When
  the agent's call opened the folder, its icon and name light in the call's colour as the
  files come out.
- **Why the folder lights too:** the light on the file alone starts lower down, so a
  glance at the folder missed what opened it.
- **Why it never waits:** the first row is there in the first frame, and a scroll or a
  move of the cursor ends the moving. A folder closes at once.
- **Limit:** past six places at once the rows only come up where they stand.

## 2026-12-30: What git ignores lights quietly, and opens nothing

- **Asked:** "while we shouldn't open folders or files that are gitignored to animate
  operations that are affecting them, we can still show activity / animations on the
  folder or file itself if it's already visible", "but it should be subdued, since ignored
  files are subdued".
- **Won:** a call on an ignored file lights the nearest row that already shows, at half a
  light's strength, with fainter signs and no lasting hue in the name.
- **Replaces:** ignored files stayed dark. `zg` and `[activity] gitignored` still make
  them open folders, and now light them at full strength.

## 2026-12-30: Every call has its own light, and signs move to the right end

- **Asked:** "I just saw a session where a file had a read and a write within a short
  period of time and all I saw was that the icon of the file updated, I didn't see an
  animation", and "I want to leave the actual folder or filetype icons where they are
  instead of replacing them", with the action's icons "in the gutter on the right" so that
  "we can show more than one".
- **Why lights were missed:** a call's light was dropped when the next call on the file
  started. An edit's glow for its line count also took the place of the light crossing the
  name, as soon as git had counted the edit. In 150 recorded sessions, 1,140 of 14,150
  calls that followed another on the same file cut its light short. Among edits that
  followed an edit, 70% cut the earlier light short.
- **Won for the lights:** each call's light crosses the whole name. Lights on one row
  start 0.45 seconds apart, and none waits more than 0.9 seconds. A light starts when its
  row can first be seen. In Claude Code it starts while Claude still writes the call,
  which takes a median of 6.8 seconds with its write tool.
- **Won for the icons:** the type or folder icon stays and takes the light's colour, then
  the badge's while the change is of this turn. Up to three signs stand at the right edge,
  one for each kind of thing done, the newest at the edge and the older ones fainter.
- **Why one for each kind and not for each call:** ten edits would push out the eye that
  says the file was read first.
- **Replaces:** the sign in the icon's place, from the 2026-12-23 overhaul, and the one
  pencil that summed up a closed folder.
- **Costs:** up to nine cells at the right end of a touched row. The older signs are the
  first to go when the name needs the room.

## 2026-12-29: The companion draws every diff itself

- **Asked:** "I don't think just dropping delta into the previewer is going to work for
  what I want. I want a previewer that we can fully customize over time", and whether that
  takes a Rust library.
- **Compared:** the companion's own diff, which already drew narrow pages and peeks;
  `ratatui-diff`, a ready-made widget; and the user's git pager, which drew pages of 60
  columns or more.
- **Won:** the companion's own diff at every width. `syntect` and `two-face` colour its
  code, as they do a file's, so it needed no new library.
- **Why:** a pager hands back finished rows, so the companion can't tell a line's number
  or where a change starts in them, and can't restyle them. A ready-made widget brings its
  own look too. In the companion's own diff, `]c` steps through the changes and `42G` goes
  to a line at every width.
- **Costs:** a user who set up delta no longer sees its look here. The companion doesn't
  mark which words changed inside a line, as delta does.

## 2026-12-29: Fullscreen is the companion's page again

- **Asked:** embedding Neovim in fullscreen "was not a great move", so "switch us back to
  the old previewer", and "feel free to adjust the keybindings, since we have more freedom
  without clashing with a user's neovim configuration".
- **Won:** a look shows the file's page in its frame, for every file and every editor, as
  it did before Neovim. A changed file opens on its diff. `e` still opens the user's own
  editor.
- **Keys:** every key works the same in a look as on any other page, so `<Space>`, `q` and
  `<Esc>` end it, and `<Tab>` goes to the tree and back. The second keys that only Neovim
  needed are gone: `]f`, `[f`, `<C-w>z`, `<C-w>a` and `<C-w>t`.
- **Hints:** the line under a look names the page's keys, with `]c next change` while the
  page has one below its cursor. With the keys in the tree, it names only `d` and `back`.
- **Replaces:** the pick below, which no release had.

## 2026-12-29: Fullscreen is the user's own Neovim

- **Asked:** "maybe for the large preview, instead of having a custom editor, we could
  embed neovim so that the user can have an experience that they're familiar with", with
  "the filetree on the right" and its "animated activity while the user is looking at the
  larger preview".
- **Won:** a look draws the user's Neovim in its frame, with their config and colours. The
  companion runs it with no terminal and draws the screen it describes, so the tree goes
  on moving beside it, in the same pane.
- **Keys:** Neovim gets every key but a few, because a user who knows it expects the rest
  to work. The companion keeps `]c` and `[c` for changes, `]f` and `[f` for the agent's
  files, and `<C-w>` keys for the tree, the touched files, the agent and the way out.
  Those are where Neovim already keeps its own steps and window moves. `<Space>` and
  `<Tab>` stay Neovim's, because `<Space>` is a common leader key.
- **Unsaved edits:** Neovim outlives the look, the first `q` warns, and swap files keep
  what a crash would lose.
- **Replaces:** the page and the git pager in a look, for text and for users whose editor
  is Neovim. `d` still shows the pager's diff there. The page over a narrow pane stays,
  because 34 columns don't hold a Neovim with its status line and gutter.
- **Why inside the companion:** `e` already opens the editor in a pane of its own, which
  floats over the window and so hides the tree.
- **Costs:** a Neovim process for each companion that has opened a look, and a short wait
  the first time, while the page shows.
- **Superseded:** by "Fullscreen is the companion's page again", above.

## 2026-12-29: The keys that help are on screen

- **Asked:** "there needs to be more affordances in the UI to help the user understand",
  as "tastefully made" helper labels. "I know the "?" menu is there, but that should be a
  last resort."
- **Won:** one quiet row above the footer that names about three keys for what is under
  the cursor, the same on a peek's last row, and more of them under a look. A press on one
  runs it.
- **Replaces:** "`?` is the footer's only key hint", from the brief, and the exception
  that kept keys off the screen.
- **Why about three:** the row has to be read at a glance in 34 columns. It names the next
  steps from here, and the keys sheet has the rest.
- **Costs:** a row of the tree in a pane of 16 rows or more. `[footer] key_hint` gives it
  back.

## 2026-12-29: All files, or the touched ones

- **Asked:** "allow a user to switch between views that show all of the files in the
  filetree or to only show the files that were "touched" by the agent in this session".
- **Won:** a switch under the header, `all  touched 5  T`, that names both views, how many
  files the second holds, and the key. It works in the tree and in a look.
- **Why there:** the row was blank most of the time, and a view that hides files has to
  say so where the user looks for them.

## 2026-12-29: A peek on the terminal's own background

- **Asked:** previews look "barebones", and don't "pick up the user's color scheme at
  all", with "the background of the mini preview" the likeliest fault.
- **Won:** no ground under a peek. A line in the accent down its left side joins it to its
  row, and only changed lines have a ground.
- **Code colours:** each part of code takes the slot that terminal themes tune for it:
  strings yellow, functions green, types cyan, keywords magenta, numbers blue, and
  comments slot 8.
- **Replaces:** the `Hover` ground under a peek, and two-face's `ansi` colours.

## 2026-12-28: The corner changes quickly and quietly

- **Asked:** "the activity line at the bottom, i want the animations there to be subtle
  but quick and tasteful".
- **Compared:** on paper, against the rule that a frequent change barely moves. The corner
  changes several times a minute.
  - **Each sign flies** from its old place to its new one. A command's words push the
    signs up to 20 cells, so they would cross the footer twice for each command.
  - **A light crosses** the new words, as on a touched row. The tree already says which
    file is worked on, and two lights would compete.
  - **What is new comes up in place,** and the older signs slide one slot at most.
- **Won:** the last. A new sign and new words come up from the ground, an older sign
  slides out from behind the new one, and an icon that stays turns to its new colour. All
  of it takes 150 ms, on the curve of a jump.
- **Left still:** the seconds. A count that grows a digit shifts the signs by a cell,
  without a slide.

## 2026-12-28: The tree stays lit with the agent's last calls

- **Asked:** "i want the tree to light up with activity while an agent works".
- **Won:** a glow where the light has been. Once a call ends, its files' names keep 40% of
  the light's ground, which fades over eight seconds.
- **Why:** a light that goes out with its call leaves the tree dark between calls. A glow
  shows the last few calls together, and moves nothing.
- **Adds to:** "Courier, the motion of a changed file", below. Each change keeps its own
  motion, and the glow follows it.
- **Costs:** a pane on screen draws four frames a second while a name glows.

## 2026-12-28: Gitignored files stay quiet

- **Asked:** "you can ignore updates to gotignored files, and give an option to the user
  to show those updates or something".
- **Won:** activity on them lights nothing, opens nothing and leaves no badge. `zg` turns
  it on until the companion quits, and `[activity] gitignored` for good.
- **Replaces:** the light, the badge and the opened folders that such a file got, as any
  other did.
- **Why:** a build writes hundreds of files that nobody reviews.

## 2026-12-28: The selection stays where the user left it

- **Asked:** "the activity updates in the tree should not affect the location of the
  current selection. the current selection should be predictable, where the user last left
  it".
- **Won:** only the user's own input moves the cursor. Folders open around it, and its row
  keeps its line on the screen. `f` goes to the agent's file. A file named with `@` in a
  prompt is shown, and the cursor stays.
- **Replaces:** "The cursor belongs to the agent until the user takes it", below, for the
  cursor. The agent's directory still moves the tree only while the user leaves it alone.
  Such a move places the cursor on what the user last selected or the nearest folder above
  it, else on the first row. When the tree comes back, so does the cursor.
- **The pointer gives way:** when the agent changes the rows, the cursor's row keeps its
  line even while the pointer rests on another. The pointer's row keeps its line only when
  the cursor is off screen, or when the user changes the rows.
- **Costs:** with the cursor below the agent's files, folders that open above it push
  those files up, sometimes off screen. The corner then names the file, and `f` goes
  there.

## 2026-12-28: A sign for each tool

- **Asked:** "nicer indicators when different types of operations are being run, like wrk
  tasks or rex commands or rex-tools commands or git commands or grep or sed or codegraph
  or whatever", "using icons and color to convey meaning". Later, for the bottom of the
  tree, "a collapsed icons and whatnot for git commands and sed and awk and whatever
  else".
- **Won:** each common tool has an icon. It shows on the row of a file while the tool
  works on it and until its glow fades, in the feed, and in the corner, where the turn's
  last four calls stand in a strip, the newest last. `[theme.tools]` adds signs for the
  user's own tools.
- **Colour:** a sign takes the colour of the badge its call leaves, because that says what
  happened to the file. Otherwise it is cyan, the working colour. `git`, `gh` and `rex`
  have a colour of their own.
- **Replaces:** the badge or the file's own icon on the row of a running call.
- **Why:** the shape says which tool, and the colour still says what it did.

## 2026-12-28: Sift, how a folder opens for the agent

- **Asked:** "show more activity, revealing folder structure if necessary (minimum
  necessary to just show the files that are being read / written / updated / deleted /
  whatever".
- **Compared:** three animated mockups on the preview board, in Van Helsing and Alucard.
  - **Unfold:** every folder above a touched file opens whole, so its neighbours show too.
  - **Sift:** a folder opens to its touched files alone, and a quiet row counts the rest.
  - **Trail:** folders stay closed, and each lists the touched files under it by path.
- **Won:** Sift: "This one reads the clearest to me I think".
- **Asked of the build:** "we should make sure to collapse folders so that many shared
  parents can be condensed to a single line". Folders that lead to one place share a row,
  the one at the top included.
- **A shared row closes whole:** closing `crates/core` closes both folders, so the row
  becomes `crates`, and opening that shows all of `crates`.
- **Searches open folders too,** for their first ten files. This replaces "Searches by the
  agent" in "What a fresh look at the built redesign changed", below. That entry kept them
  closed because an opened folder moved the row under the cursor, which now stays put, and
  showed every file in it, which Sift doesn't.
- **Costs:** a sifted folder hides files until the user opens the row that counts them. On
  a shared row, that count covers the last folder alone, so nothing says how much the
  folders before it leave out. The user sees that only by closing the row and opening it
  again.

## 2026-12-27: Courier, the motion of a changed file

- **Asked:** which library could follow the agent's activity and "animate them as theyre
  being manipulated? i think itd look really cool". No library was needed, because the
  tree already hears each call and draws its own light. The question became what a
  created, deleted, moved and edited file's row should do.
- **Compared:** three recordings on the preview board, in Van Helsing and Alucard. In
  each, one light does all four.
  - **Quill:** the light is a pen. It writes a new name, strikes a deleted one, and writes
    a moved one again in its new row.
  - **Ember:** every change is heat. A row flares and cools, and a thin bracket joins a
    moved file's two rows.
  - **Courier:** the light carries the file. A moved name flies to its new row.
- **Won:** Courier, with Quill's pen: "I also like some aspects of Quill too, I like the
  animations and whatnot but maybe they could be a little quicker? and more thought out?".
  The second version took the pen for new and deleted files, cut every stroke to under a
  quarter of a second, and had a bigger edit glow stronger instead of longer.
- **Why:** where a file went is the one change that a badge can't show. A light that
  already crosses the name for a running call can write it, strike it and carry it, so
  nothing new appears on the row.
- **Asked of the build:** "not sure why only one creation worked and the others didn't.
  please make sure that the icons are appropriately sized for the text they're next to".
  The recording drew one new file in full and left the rest plain. Every new file is now
  written in, in turn. The icon that flies is the file type's own, the one its old row
  shows. It is drawn with the same blank after it as every icon in the tree, because the
  terminal sizes an icon by that blank. The new row shows the created sign once the file
  lands.
- **Costs:** a flying name covers the name of each row it passes for one frame. A plain
  `mv a b` doesn't say whether `b` is a folder, so the companion looks at the disk for it.
- **Left alone:** a deleted file's row still goes to the end of its folder's files, and a
  commit's light still crosses its rows from the top down.

## 2026-12-26: A swipe stays on what it started on

- **Asked:** "distinguish between the start and end of a drag operation so that separate
  panes don't just start scrolling as the user's thumb travels across the screen".
- **Measured:** the turns of the wheel recorded from the maintainer's phone for the entry
  on [a finger](#2026-12-26-a-finger-on-a-phone). Rex sends nothing when a finger lands or
  lifts. While a thumb stayed down, each turn came at most two rows and one column from
  the last, even after it had stopped for 1.7 seconds. It skipped a row only when it was
  fast, with 31 ms between the turns. A flick's later turns all come on its last cell.
- **Compared:** three rules for when a swipe is over, checked against that recording: time
  alone, place alone, and both. By time alone, a swipe in the feed right after a flick of
  the tree would move the tree, because the flick's last turn came only a moment before.
  By place alone, a fast thumb would start another swipe in the middle of its own.
- **Won:** both. A turn is part of the last swipe when it comes within 50 ms of its last
  turn, or within 2 seconds and under the same fingertip, which is three cells to each
  side and one row above and below. A tap ends a swipe. The whole swipe moves what is at
  the first cell it came to where something scrolls.
- **Why:** the thumb's path is long on a small screen, and a pane that starts to move
  under it takes the user away from what they were reading.
- **Costs:** a thumb that lifts and lands within that fingertip inside 2 seconds goes on
  with its last swipe.
- **Left alone:** a mouse and a trackpad, whose pointer stays put while they scroll.

## 2026-12-26: Buttons in view on a touchscreen

- **Asked:** "when the agent filetree is being viewed on a touch device", "more of the
  buttons need to be visible", such as those at the top, "since there isn't a hover state
  like there is when I'm on a desktop with a mouse". The layout could change to suit.
- **Measured:** the panes the maintainer uses. On the iPad the tree has 38 columns and 46
  rows, with cells of 10 by 19 points. On the iPhone a pane has 44 columns, and 15 rows
  over the keyboard, with cells of 8 by 16 points. Apple asks for targets of 44 points.
- **Compared:** the toggles always in the header row, against a bar of buttons under it.
  In the header each is three cells wide and one row tall, about 30 by 19 points on the
  iPad, and the branch has no room.
- **Won:** the bar. A button is six to eight cells wide and two rows tall, and a tap on
  the row below presses it too. That makes about 60 by 57 points on the iPad. Over the
  iPhone's keyboard there is no blank row, and a button is about 60 by 32 points. `?`, the
  corner's icon, and a page's chevron and `⤢` lie on grounds of their own, and a tap close
  to one presses it.
- **Why:** a finger can't look for a control by hovering, and an icon alone doesn't say
  what it does. The words cost nothing where the button is already as wide as a fingertip.
- **Costs:** two rows of the tree, on touchscreens only.
- **Left alone:** the layout on a computer. There are no new buttons for what only keys
  do, such as search.

## 2026-12-26: A trackpad scroll slows to its rest

- **Asked:** scrolling with the Mac's trackpad "feels less polished compared to how it
  works with the touchpad [the phone] now". It "should feel like it has a little inertia"
  and "should feel more smooth".
- **Measured:** what Rex sends for the maintainer's trackpad. It sends one turn of the
  wheel for each row the fingers travel, and macOS's own momentum is part of that, so
  three rows a turn ran three times too fast.
- **Compared:** three builds, tried on that Mac. "Follows your fingers" scrolls a row a
  turn and stops when the turns stop. "Short coast" scrolls a row a turn too. During a
  fast scroll it draws the view a few rows short of where it rests, and it closes that
  distance as the scroll slows. "Fast, long coast" goes further for each turn and slows
  for longer.
- **Won:** "Short coast", which "felt the most natural". What is left to show shrinks to
  about a third every 90 ms, so the view rests about 0.2 seconds after the last turn. On
  the trackpad, macOS's momentum can send that turn after the fingers lift. The tree and a
  page do this. The feed and the lists scroll a row a turn too, and show it at once.
- **Why:** a row a turn keeps the view with the fingers, and the rows still to show make a
  fast scroll look continuous. A slow one shows each row at once, so nothing feels late.
- **Costs:** a mouse whose wheel clicks from notch to notch now scrolls a row for each
  turn Rex sends, not three.

## 2026-12-26: A finger on a phone

- **Asked:** in Rex on the phone, better "accuracy and feel of scrolling the agent
  filetree with my thumb", and, if possible, "two-finger taps to show menus, three to open
  the preview, etc." After trying a tree that scrolled with the thumb: "instead of
  scrolling, using your thumb to swipe up and down actually moved the current selection",
  with a tap "tapping the selection that is currently highlighted". Then the same in a
  row's menu, and all of it "unique to a touch device".
- **Measured:** what Rex's iPhone app sends for each gesture, with a guided test on the
  maintainer's phone. It sends one turn of the wheel for each row the thumb crosses.
  Nothing arrives for two fingers or a sideways swipe, and three fingers arrive as one
  tap.
- **Compared:** two builds, tried on that phone. In "Thumb moves highlight", the highlight
  goes the way the thumb goes. In "Thumb moves rows", the rows follow the thumb and the
  highlight stays near the middle of the screen.
- **Won:** "Thumb moves highlight". A tap anywhere on the tree opens or closes the
  highlighted row, and a double tap opens its menu. In the menu, a swipe moves the
  highlight, a tap anywhere runs the highlighted item, and a double tap closes the menu.
  The highlighted row also keeps the `⋮`, on a target six cells wide.
- **Why:** a row is about 16 points high on that phone, and Apple asks for 44, so a tap
  aimed at a row often hits its neighbour. Of the gestures that arrive, only the double
  tap was left for the menu, and the same one closes it.
- **Then changed:** at first a tap acted at once and a second undid it. In use, "the
  initial tap does the operation instead of waiting to see if the user actually wanted the
  menu". So a tap now waits 250 ms for a second, because the maintainer's two came 100 to
  200 ms apart. The tree's row lights up at once, and the menu's highlight goes out, so
  the wait doesn't look like a missed tap.
- **Left alone:** a mouse's clicks. Rex says which app the pane is used from, and only a
  phone's counts as touch.

## 2026-12-26: A jump glides

- **Asked:** "smooth animations" to "scroll the view and also to move the current
  selection".
- **Won:** a jump of more than a row draws the view and the cursor on their way for 150
  ms, fast and then slower. Scrolling and a single step of `j` or `k` show at once.
  Nothing else was built to compare.
- **Why:** the glide says where a jump went. The user's hand already moves a scroll, and a
  step is pressed over and over, so gliding either would only make it late. A key pressed
  during a glide acts at once, because only the drawing glides.
- **Later:** a trackpad's fast scroll trails too; see "A trackpad scroll slows to its
  rest" above.

## 2026-12-25: Saying where the tree went

- **Asked:** when the tree "moves into a sub-directory to help with following the agent",
  the maintainer wants it "to be more clear that that has happened". They suggested "a
  visual indication at the top" of "where we are in relation to the root of the project",
  and "a subtle, quick animation" when the whole tree is redrawn.
- **Compared:** the path in the header after the project's name, on paper. Then, in
  screenshots at 34 columns, tall and short: the path under the header with an open
  folder's icon, against the path alone, each with and without a blank row below it.
- **Won:** the path alone, under a header that keeps the project's name, with the blank
  row below it where the pane has one. The new tree fades in from the top row down in 360
  ms, from a quarter of its strength.
- **Why:** the header named only the new folder, so nothing tied `core` to the project it
  is in. In the header, `agent-filetree/crates/core` leaves a 34-column pane no room for
  the branch. With the icon, the path read as one more folder in the tree. The rows start
  faint rather than blank, so no name is missing while they fade in.

## 2026-12-25: More room around a lit row

- **Asked:** on the ground of the hovered, highlighted or selected row, "increase padding
  around the row very slightly so that has a tiny bit more room", and "if possible",
  slightly more line height to make space for it.
- **Compared:** a thin strip of the ground drawn into the rows beside it, as pictures
  under their text; a blank row between all rows; and Rex's own line height. Then the
  strip at two sizes in Rex: a tenth of a cell, and a sixth.
- **Won:** the strip, a tenth of a cell high, which is 4 pixels where a cell is 38 pixels
  high. The round corners move out with it. Rows keep their line height.
- **Why:** a terminal gives every row one height, and a program in it can't change that.
  Rex has a setting for it, but the setting applies to every pane, the agent's included. A
  blank row between rows would show half as many files. The maintainer tried a sixth after
  a tenth, then went back to a tenth. A sixth also reaches behind more of the letters in
  the rows beside it.
- **Sides:** three quarters of a column at each end, up from half, after the maintainer
  asked for "a tiny more padding on the left and right". It leaves about as much room
  beside the text as above and below it, and takes no more columns.

## 2026-12-23: A brighter tree, with coloured icons and no lines

- **Asked:** after the overhaul, the maintainer found that "the colors look too dim". They
  asked for colour on the file icons, and for text in "a brighter white", "except for
  ignored files, which can stay on the dimmer side". They also asked to drop the
  "descender lines that come down from the chevron", and to "replace the chevron with a
  folder icon".
- **Compared:** first solid and outlined folder icons, each in the text colour and in
  blue. The outline in the text colour was built, and the maintainer turned it down: "I
  like folder icons that are filled, I don't like the outline". Then filled icons alone,
  in Van Helsing and Alucard, in four fills: blue, a softer blue, the facts' grey and the
  text colour.
- **Won:** filled folders in blue, from a pair of shapes that stay filled when open. Most
  file types take the colour of a slot, the rest the text colour, and none is red. Names
  take the terminal's text colour, the facts beside them the 8:1 grey the names had, and
  ignored names keep 4.5:1.
- **Why:** blue separates folders from files at a glance and is less bright than the
  names. In the text colour the filled shapes drew the eye before the agent's work did.
  Grey ones looked dim again, and the softer blue only looked duller. Blue also means
  read, and folders once left it for that reason, when their names were blue too. Now only
  the icon is, and a read file shows an eye, so the shape tells them apart. Red means
  trouble, so a red file type would look like a failure.

## 2026-12-23: The narrow-pane overhaul

- **Asked:** a redesign of every surface for the narrow split the companion runs in, with
  nothing out of bounds. The maintainer named an activity feed that starts closed behind a
  small control at the bottom right and opens on `A`, hover states, intuitive movement and
  deeper Rex integration.
- **Compared:** four lanes each drew their own area at 34 by 41 cells, in Van Helsing and
  Alucard, against pictures of the companion before the change. The areas were the tree's
  rows, the header with the footer and feed, movement, and Rex.
- **Won:** the picks in the entries below, dated the same day.
- **Why:** each entry gives its own reasons. The maintainer left the picks to an
  unattended session, so none had their yes before it was built, except where an entry
  quotes them.

## 2026-12-23: The activity light is a glow that passes under the name

- **Asked:** a more attractive animation for a row the agent is working on: "come up with
  a better design for that animation using /taste".
- **Compared:** the hard two-cell block before, and three mockups recorded side by side in
  both themes: a soft glow under the letters, a current through the letters alone, and a
  whole name that breathes.
- **Won:** the glow. The maintainer first leaned to the current, then picked the glow: "it
  looks easier to see at a glance while still feeling playful".
- **Why:** the block jumped a cell at a time, hid the letters under it, and took a second
  to pass whatever the name's length. The glow has no hard edge, keeps one speed on every
  name, and leaves the letters readable. The current almost vanished on names of three
  letters.
- **Settled since:** the light reaches six cells to each side, against the mockup's four,
  so a name of three letters glows and dims as one. The code and the docs call it the
  shimmer, after the `[shimmer]` config section.

## 2026-12-23: A menu is raised above its row

- **Asked:** a menu that looks "more seemless", on a background that "doesn't have the
  same color as the file it was expanded from", so that it looks intentional.
- **Compared:** one ground for both, as before; a menu raised a step above its row; and a
  row that takes the strongest ground and heads its menu.
- **Won:** the raised menu, the maintainer's pick. The row stays quiet, the menu's body is
  a step above it, and the picked item is a pill inside the body, a step above that. The
  row and the menu share one outline.
- **Why:** the menu is what the user reads next, so it comes forward and the row steps
  back. On a light theme the same steps made a heavy grey block, so they are smaller
  there.

## 2026-12-23: Slightly round corners, drawn as pictures

- **Asked:** round corners on the lit rows, "subtle", never "semicircles", and only if Rex
  can draw them.
- **Compared:** half-circle and wedge glyphs, which round the whole end of a row; and
  small pictures at three sizes, shown to the maintainer in Rex.
- **Won:** the pictures at the middle size, 10 of a cell's 38 pixels.
- **Why:** no glyph has a corner that is only slightly cut. The pictures go out in the
  same update as their frame, so a corner never trails its row, and an idle pane sends
  none. A terminal without Kitty graphics keeps square corners and gets no picture.

## 2026-12-23: Expanding a preview zooms the pane

- **Asked:** use Rex to "temporarily zoom the filetree window so that you can see the file
  in its totality", and put the pane back when the preview is dismissed.
- **Compared:** a page that only the keyboard could take to the whole window, as before; a
  peek on the menu's raised ground; and one more step on `l`, with a control for the
  pointer.
- **Won:** the step and the control. `h` goes back to whatever the window covered.
- **Why:** `l` already went from the row to the peek and from the peek to the page, so the
  window is the same key once more. The peek keeps its ground, because the raised one was
  a heavy block in light themes and darkened the diff.

## 2026-12-23: Half a column of room at each end of a row

- **Asked:** "a teeny bit of padding around the row that was selected so that text at the
  edges doesn't appear to be clipped".
- **Compared:** no room, as before; half a column at both ends; a whole column; and half a
  column at the right end alone.
- **Won:** half a column at both ends, drawn with half blocks. The maintainer picked it
  from samples in their own terminal.
- **Why:** it costs 2 of 34 columns. Across this repository's 492 names, 9 more lose their
  counts at 34 columns, and no more names are cut.
- **Superseded:** in its width, by "More room around a lit row", above.

## 2026-12-23: A faint line beside what each open folder holds

- **Asked:** how rows show that they belong to one folder. The maintainer first asked for
  folder icons beside the chevrons, then withdrew that: "scratch the folder icon, it's not
  necessary. keep the descending lines idea though" and "keep the chevrons".
- **Compared:** lines at 1.3, 1.6, 1.8 and 2:1 in both themes, one cell a level against
  two, and three reaches for a call's colour: its own row, a half step above and below,
  and the folder's whole line.
- **Won:** a line from every open folder's chevron at 1.8:1, one cell a level under 44
  columns, and colour beside the row being worked on alone.
- **Why:** "the descending line can be relatively faint, but still visible", and its
  colour "should be localised to the files / folders that the activity is happening in",
  without "the whole thing lighting up like a christmas tree". At 1.3:1 the lines vanish
  on a dark ground. Half steps put an edit's yellow beside files nothing was touching, and
  in a folder of five files they lit most of the line. Two cells a level left 120 of this
  repository's names with no room for their counts at 28 columns, against 39.
- **Settled since:** "A brighter tree, with coloured icons and no lines", above, took out
  the lines and put folder icons in the place of the chevrons.

## 2026-12-23: Hue means the agent did it

- **Asked:** which rows of the tree take colour.
- **Compared:** the tree before, where git status, badges, ignored files and instruction
  files each had a colour, and a tree where only the agent's work has one.
- **Won:** only the agent's work. Everything else is one of three greys, `Rest`, `Quiet`
  and `Faint`, worked out from the terminal's colours. "A faint line beside what each open
  folder holds", above, adds a fourth, `Line`. A name takes its colour only for a change
  made this turn. An older change keeps a coloured badge beside a grey name. `conflict`
  and a broken link stay red, because both need the user.
- **Why:** in the picture before the change, a yellow `M` ran up every folder above an
  edited file, and 68% of the tree's coloured pixels sat on the agent's rows. In the new
  picture 93% do. This closes the slot collisions the 2026-12-09 "Palette" entry left open
  in the tree.
- **Settled since:** "A brighter tree, with coloured icons and no lines", above, gave each
  file type's icon a colour, and names the terminal's text colour. A coloured name still
  means that the agent did it.

## 2026-12-23: One right end for each row, and no columns

- **Asked:** where a row's git state, counts, badges and locks go at 34 columns.
- **Compared:** the four aligned columns before, and a right end each row fills for
  itself.
- **Won:** the right end. Line counts come first, then on a closed folder the badge of
  what changed inside, then a lock and a mark's check. The badge of a file takes its
  icon's place. Git's status letter loses its column and shows only where git counts no
  lines. Groups drop from the right end until the name fits, and a name still too long is
  cut in its middle. Size, lines and age start hidden, and `I` shows them.
- **Why:** aligned columns reserve room in every row for the widest one. Across 4,136
  tracked files in three repositories, that cut 57% of the names at 34 columns, against
  10% with nothing at the right. A cut in the middle keeps the end of the name, which
  tells two long names apart.

## 2026-12-23: A one-row header, with its toggles under the pointer

- **Asked:** what the top of a narrow pane shows.
- **Compared:** the title row and the branch row before, and one row with the project, its
  branch and one count.
- **Won:** one row. Five toggles take the branch's place while the pointer is on it, and
  the row below says what a click does. In a linked worktree the project is the main
  checkout's folder name. The session and the last git call leave the row. The pointer
  brings back what the row had to cut.
- **Why:** six toggles without words took 12 cells, the session text never fitted at 34
  columns, and a worktree's folder repeated its branch. This replaces the 2026-12-09
  "Toggles in the title row" pick and the 2026-12-22 "The title row's toggles".

## 2026-12-23: The activity starts closed, behind the corner

- **Asked:** the maintainer doubted that the activity feed was needed, and asked for it to
  start closed, with an icon at the bottom right and `A` to show and hide it.
- **Compared:** an icon alone, and an icon with words beside it when the tree can't show
  what the agent does.
- **Won:** the icon with words. A running command, a denied edit, a failure the agent
  stopped on and a missing agent get words. A file does not, because its row is already
  lit. `[feed] shown` opens the feed at start. An open feed takes at most a third of the
  pane, up to `feed.height`, 12 rows.
- **Why:** a closed feed gives the tree 38 of 41 rows, and 14 of 16 in a short pane. A
  command has no row in the tree, so with the feed closed the corner is the only place it
  shows.

## 2026-12-23: Feed lines say what happened with a glyph, and trouble in words

- **Asked:** how a feed line fits 34 columns.
- **Compared:** age, glyph, verb and target, which left the target 16 cells, and glyph,
  name, folder and age.
- **Won:** the second. The age moves to the right end. Only trouble gets a word, in red,
  such as `denied` or `exit 101`. The `── Activity ──` title becomes a bare rule. A rail
  ends on its subagent's last call, where it used to end on the line after.
- **Why:** the glyph already says edited, read or ran, so the verb spent 12 cells to say
  it twice. A rail that ended on the next line gave another agent's call to the subagent.
  This replaces the 2026-12-09 "Activity feed" line and the end of a rail in the
  2026-12-21 "Feed rails and labels".

## 2026-12-23: The cursor belongs to the agent until the user takes it

- **Asked:** how the tree follows the agent without moving under the user.
- **Compared:** a timer that gave the cursor back after a while, and a hand-over the user
  controls.
- **Won:** the cursor starts on the agent's file and follows it. Any key, click or wheel
  turn takes it. `f`, or moving to another pane, gives it back. While the user has the
  cursor and the agent works off screen, the footer says which way and offers `f`. On a
  terminal that reports no focus, 30 seconds without input gives it back.
- **Why:** a timer moves the cursor while the user is reading. Leaving the pane is a clear
  sign that they have finished.

## 2026-12-23: Press lights a row, release acts, and one click opens a folder

- **Asked:** hover states and intuitive movement between rows.
- **Compared:** acting on press with a double-click to open, and acting on release with
  one click.
- **Won:** release. The row under the pointer takes a fainter ground than the cursor's. A
  press puts it on the band, and letting go elsewhere cancels it. One click opens or
  closes a folder. Its icon does so without moving the cursor. A right-click or `m` opens
  the row's menu, a drag marks rows, and the wheel scrolls without moving the cursor.
- **Why:** this is what a file tree in an editor does. Rows can also move while an agent
  works, so a press goes to the row the user saw for 200 ms after a shift.

## 2026-12-23: Look at a file: the row, the pane, the window

- **Asked:** how to read a diff from a pane 34 columns wide, and how the tree could feel
  built into Rex.
- **Compared:** the framed preview under or beside the tree, and three steps that each
  take more room.
- **Won:** the three steps. `l` opens a *peek*, a few lines under the file's row. `l`
  again, or `<CR>`, opens the *page*, the whole pane. `<Space>` is the *look*: Rex zooms
  the pane to fill the window, the tree keeps its width and place, and the file takes the
  rest, with a line that says what the covered agent is doing. `h` steps back.
- **Why:** half of a 34-column pane is too narrow for a diff and leaves too little tree. A
  peek keeps the file among its neighbours. A look gives the user's own pager the width it
  is set up for, without opening or moving a pane.
- **Superseded:** in what draws a look's diff, by "The companion draws every diff itself",
  above. The three steps still hold.

## 2026-12-23: The companion draws a narrow diff itself

- **Asked:** how a diff reads in 34 columns, where a pager's lines run off the edge.
- **Compared:** the user's pager at any width; line numbers beside the code, or in the
  line above each hunk; signs alone, or signs on a green and a red ground.
- **Won:** under 60 columns of text the companion's own diff, with signs, grounds and
  syntax colours, and the numbers above each hunk. Each level of indent takes two columns,
  and a long line breaks where code breaks. From 60 columns of text the user's pager.
- **Why:** at 34 columns delta's lines run past the edge, and its line numbers, when they
  are on, take 10 of the 34. With the file's own indent, a method body had ten columns
  left and broke inside its names. The maintainer asked for their own diff tool, and gets
  it wherever it has room, which in a narrow pane is one `<Space>` away.
- **Superseded:** from 60 columns, by "The companion draws every diff itself", above.

## 2026-12-23: What a fresh look at the built redesign changed

- **Asked:** what still looked wrong once every pick above was built. Two reviewers who
  had built none of it drove the app in both themes at 28, 34 and 48 columns: one the
  whole tree, and one how a file opens.
- **Compared:** the build against the reviewers' fix for each finding. For the hover, the
  ground at 5%, 6% and 7% of the way to the text colour.
- **Won:**
  - **Hover:** 7%. The name under the pointer brightens in the feed as in the tree.
  - **Jumps:** a file's folder comes on screen with it, when both fit.
  - **Searches by the agent:** they open no folder, and light the nearest one on screen.
  - **Commits:** one light runs down the files, 120 ms a row and 1.2 s at most.
  - **Empty lists:** they don't open, and the footer says why. `g/` keeps the tree on
    screen until its first hits, and lists the files the agent changed first.
  - **A row's menu:** the row and the menu share the hover ground, and one band shows what
    `<CR>` runs. "A menu is raised above its row", above, replaces this.
  - **The corner:** a failure in the middle of a turn shows for five seconds, and a click
    on its words opens the activity at that call. When a turn ends, the corner says how
    many files it changed. A kept search no longer takes the corner's words.
  - **The header:** once the cursor's folder has scrolled off, its path shows in the blank
    row below.
  - **The page:** a level of indent takes two columns and a line breaks where code breaks.
    An open page keeps the agent's words in the corner. A step keeps the old page until
    the new one can draw.
  - **A diff's grounds:** each stands 1.35:1 off what it lies on, and the cursor's band
    steps over the green or red instead of hiding it.
  - **A call's page:** its title is the call's name, its outcome comes first, and its diff
    says that it holds every change since the last commit.
- **Left out:** `/` searches names in the tree from a page too, not the page's text.
- **Why:** at 5% the hover was 1.10:1 against the background and hard to find. At 7% it
  still reads apart from the band in both themes. A file without its folder doesn't say
  which `mod.rs` it is, and a search that opened folders moved the row under the cursor.
  Files that light up in step look like a selection. With the activity closed, a test that
  failed while the agent went on left no trace. With a page open, neither did a denied
  edit.
- **Settled since:** "A brighter tree, with coloured icons and no lines", above, made
  names rest in the text colour, so only a dimmed name in the tree still brightens under
  the pointer.

## 2026-12-23: The keys that moved

- **Asked:** which keys the new actions take.
- **Compared:** new keys for the new actions alone, and moving old ones where the new
  action needs the better key.
- **Won:** `A` shows and hides the activity, as the maintainer asked, so clearing the
  agent's context moves to `gc`. `<Space>` is the look, so Quick Look moves to `gq`. `ga`
  goes to the agent's pane, `f` to its file, `w` and `b` step through the files it
  changed, and `{` and `}` through a folder's rows. `F` is free.
- **Why:** the look is for every file, and Quick Look adds only what macOS can draw. `gc`,
  `gq` and `ga` were unbound.

## 2026-12-23: A sheet of keys that presses them

- **Asked:** how `?` reads in a narrow pane.
- **Compared:** the palette before, one action a row in code order, and a sheet of grouped
  keys.
- **Won:** the sheet. Related keys share a row, such as `j k  down, up`, under headings
  that put the keys a new user needs first. No text is over 18 cells. Pressing a listed
  key closes the sheet and runs it, and `/` filters it to one action a row.
- **Why:** at 34 columns the palette's text started at column 17, so `go to the first row`
  was cut, and 37 of 58 actions fitted on the screen with nothing marked as the place to
  start.

## 2026-12-23: Search moves as you type, and lists put the name first

- **Asked:** how `/`, `g/`, `zi`, `go` and `gr` read in a narrow pane.
- **Compared:** for `/`, moving on `<CR>` or as the user types. For the lists, a path then
  its text on one line, or the name first with its folder in grey after it. For a match,
  reverse video or an underline in cyan.
- **Won:** `/` moves as the user types, and `<Esc>` puts the tree back as it was. `g/`
  groups its hits under each file. The other lists put the name first. A match is cyan and
  underlined in a list, and underlined on a lighter patch in the tree. An option such as
  the regex shows at the right end and can be clicked.
- **Why:** a `g/` hit showed its whole path, so the matching text fell off the edge. Every
  row of a list holds a match, and reverse video on each was too loud.

## 2026-12-23: The editor floats over the window

- **Asked:** where `e` opens the editor in Rex.
- **Compared:** a split below the companion, and a floating pane over the window.
- **Won:** the floating pane, at 94% of the window. The focus returns to the tree when it
  closes. `t`, the shell, still opens below.
- **Why:** a split below a narrow pane gives the editor 34 columns.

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
- **Settled since:** the header has five toggles, because the activity's moved to the
  corner. `H` is still a key alone.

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
- **Settled since:** `?` opens the keys sheet, whose filter line the setting spaces too.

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
- **Superseded:** in its colour, by "Hue means the agent did it", above. The count is
  bold, in the grey of the other counts.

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
- **Superseded:** in its place, by "A one-row header, with its toggles under the pointer",
  above. The upstream still comes before the git call, in the row under the header while
  the pointer is on it.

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
- **Superseded:** by "A one-row header, with its toggles under the pointer", above. The
  tip fills the row under the header and ends at the right edge. Its wording stays.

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
- **Settled since:** "Hue means the agent did it", above, replaced dimmed text with greys
  worked out for each ground, and a mark now has a check and the band under the cursor. No
  pager draws a diff now, by "The companion draws every diff itself", above, so what this
  says of a pager's colours no longer applies.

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
- **Superseded:** in how a row reads, by "Search moves as you type, and lists put the name
  first", above. The four picks here still hold.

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
- **Superseded:** by "A one-row header, with its toggles under the pointer", above. The
  feed's toggle is the footer's corner. The other glyphs, and what the folds toggle counts
  as open, still hold.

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
- **Superseded:** by "A sheet of keys that presses them", above. It keeps the full height,
  the missing frame, the grey keys and `<CR>` in the filter.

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
- **Settled since:** inspect is the page of a feed line, by "Look at a file: the row, the
  pane, the window", above. The one column and `outside the tree` still hold. The rule is
  now the words `changes since the last commit`. No diff runs a pager now, by "The
  companion draws every diff itself", above, so only the first reason for
  `outside the tree` still applies.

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
- **Settled since:** `╰` goes on the subagent's own last call, and a pane under 42 columns
  has one lane. See "Feed lines say what happened with a glyph, and trouble in words",
  above.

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
- **Superseded:** by the 2026-12-23 entries above on the header, the keys sheet, the lists
  and colour. The band's strength still holds, and so does `?` as the footer's only hint.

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
- **Superseded:** in the line's order and its verb, by "Feed lines say what happened with
  a glyph, and trouble in words", above, and in where the last git call shows, by "A
  one-row header, with its toggles under the pointer". The rails, relative ages and glyph
  colours still hold.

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
- **Superseded:** in how names rest, by "Hue means the agent did it", above. A name rests
  in its badge's colour only for a change made this turn. The ripple itself went for the
  soft light of "The activity light is a glow that passes under the name", above.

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
- **Superseded:** under 60 columns, by "The companion draws a narrow diff itself", and at
  any width by "The companion draws every diff itself", both above.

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
- **Settled since:** "Hue means the agent did it", above, closed the collisions in the
  tree. Folders, ignored names, the branch and git's letters are grey, commits rest in the
  text colour, and a search match is no longer yellow. Text on the hover ground or the
  band steps to at least 4.5:1. On the terminal's own background a colour still draws as
  the theme has it, so Alucard's light slots keep the contrast listed here. "A brighter
  tree, with coloured icons and no lines" then made folder icons blue again, but not their
  names.

## 2026-12-09: Brief

- **Asked:** what every screen leads with. No artifact.
- **Compared:** "What the agent touches now", "Agent activity and repo state, equally",
  and "The repo's state first".
- **Won:** what the agent touches now. Lit filenames, badges and the activity feed lead;
  repo state recedes.
