# Keys

The companion takes vim-style keys. Press `?` to see them all on
[the keys sheet](#the-keys-sheet). You can remap every action in the config file: see
[Key actions](config.md#key-actions) for how, and [key notation](config.md#key-notation)
for how keys are written.

Each table gives an action's default keys, what it does, and the action's name, which is
its key under `[keymap]`.

## Move

| Keys | Does | Action |
| --- | --- | --- |
| `j` | move down | `down` |
| `k` | move up | `up` |
| `gg` | go to the first row | `top` |
| `G` | go to the last row | `bottom` |
| `<C-d>` | half a page down | `half_page_down` |
| `<C-u>` | half a page up | `half_page_up` |
| `<C-e>` | scroll down | `scroll_down` |
| `<C-y>` | scroll up | `scroll_up` |
| `}` | next row at this level | `next_sibling` |
| `{` | previous row at this level | `prev_sibling` |

## Tree

| Keys | Does | Action |
| --- | --- | --- |
| `h` | go back, collapse, or go to parent | `close_node` |
| `l` | expand, or peek, then page, then window | `open` |
| `<CR>` | the file's page, or open and close a folder | `open_page` |
| `-` | root one folder up | `navigate_up` |
| `f` | follow the agent | `go_to_agent_file` |
| `w` | next file the agent changed | `next_changed` |
| `b` | previous file the agent changed | `prev_changed` |
| `]c` | next change, then the next changed file | `next_change` |
| `[c` | previous change, then the file before | `prev_change` |
| `m` | menu for this row | `menu` |
| `_` | follow the agent's directory, or stop | `follow_agent` |
| `zi` | jump to a recent folder | `jump` |
| `go` | jump to a file edited outside | `jump_outside` |
| `gr` | go to a line the agent named | `references` |
| `e` | edit over the window | `edit` |
| `t` | shell in a split below | `shell` |
| `gx` | open with the default app | `default_app` |
| `gq` | Quick Look | `quick_look` |
| `I` | show or hide details: size, lines, age | `toggle_details` |
| `H` | show or hide dotfiles | `toggle_dotfiles` |
| `ga` | go to the agent's pane | `go_to_agent` |

## Folds

| Keys | Does | Action |
| --- | --- | --- |
| `zc` | close the fold | `fold_close` |
| `zo` | open the fold | `fold_open` |
| `za` | toggle the fold | `fold_toggle` |
| `zR` | expand all | `expand_all` |
| `zM` | collapse all | `collapse_all` |
| `zA` | toggle auto-collapse | `toggle_auto_collapse` |

## Sort

| Keys | Does | Action |
| --- | --- | --- |
| `on` | sort by name | `sort_by_name` |
| `og` | sort by git status | `sort_by_git_status` |
| `om` | sort by modified | `sort_by_modified` |

## Peek and page

| Keys | Does | Action |
| --- | --- | --- |
| `<Space>` | show the file across the window, or go back | `look` |
| `P` | keep a peek open under the cursor | `toggle_preview` |
| `d` | switch between the diff and the file | `toggle_diff` |
| `<Tab>`, `<C-w>w` | switch tree and page, or activity | `switch_region` |

## Search

| Keys | Does | Action |
| --- | --- | --- |
| `/` | search names | `search` |
| `n` | next match | `search_next` |
| `N` | previous match | `search_prev` |
| `g/` | search contents | `grep` |
| `<C-r>` | in / and g/: toggle regex | `search_regex` |
| `<C-f>` | in / and g/: only this folder | `search_folder` |

## Marks

| Keys | Does | Action |
| --- | --- | --- |
| `v` | mark or unmark the row | `mark` |
| `V` | start a marked range | `mark_range` |
| `J` | extend the range down | `extend_down` |
| `K` | extend the range up | `extend_up` |
| `<Esc>` | clear the marks, end the search, or close the file | `clear_marks` |
| `y` | copy the relative path | `yank_relative` |
| `Y` | copy the absolute path | `yank_absolute` |
| `a` | send to the agent as context | `send_context` |
| `gc` | clear the agent's context | `clear_context` |
| `@` | add the path to the prompt | `insert_path` |
| `x` | guard or unguard from edits | `toggle_guard` |

## Feed

| Keys | Does | Action |
| --- | --- | --- |
| `A` | show or hide the activity | `toggle_feed` |
| `<C-w>+` | grow the feed | `feed_taller` |
| `<C-w>-` | shrink the feed | `feed_shorter` |
| `<C-w>j` | enter or leave the feed | `enter_feed` |
| `<Space>` | in the feed: the call's page | `inspect` |
| `O` | in the feed: hide outside edits | `hide_outside` |

## General

| Keys | Does | Action |
| --- | --- | --- |
| `?` | show the keys | `help` |
| `q`, `<C-c>`, `<C-x>d` | quit | `quit` |

## Counts

Type digits before an action's keys to give it a count, such as `5j` or `10G`. A count
starts with `1` to `9`, so `0` alone is a key.

Counts apply to the Move actions, `n` and `N`, `J` and `K`, and `<C-w>+` and `<C-w>-`;
other actions ignore them. A count moves `j`, `k`, `J` and `K` that many rows, and makes
`<C-e>` and `<C-y>` scroll that many rows. A count sends `gg` and `G` to that row, so
`10G` goes to row 10; on [a page](#the-page) it sends them to that line of the file
instead. On `<C-d>` or `<C-u>`, a count scrolls that many rows for that press only.
`<Esc>` after typed keys or a count cancels them instead of clearing the marks.

## Following the agent's files

The cursor starts on the file the agent is working on, or the last one it touched, and
goes to each file it reads or changes, opening the folders above it. It goes to a file the
agent creates as soon as the file has a row, usually a quarter of a second later. A search
moves nothing and opens nothing, because it names no one file.

When the tree jumps to a file, for the agent or for you, its folder's row shows too,
whenever the pane is tall enough for both. `f`, `w`, `b`, `n`, `N`, a name search, a hit
in `g/` or `gr`, a line in the activity and a file named with `@` all jump. `j` and `k`
scroll a row at a time.

- **You take over** with any key, click or wheel turn. The agent then neither scrolls the
  tree nor opens a folder in it. These leave the cursor to the agent: resting the pointer
  on a row, opening `?`, clicking a folder's icon, and showing, hiding or resizing the
  feed. Moving inside the feed with a key, or clicking one of its lines, takes the cursor.
- **You hand it back** with `f`, which also goes to the agent's file, or by leaving the
  pane. When you leave with a peek, a page, the feed, a list, marks or a search still up,
  the cursor stays yours, so you can read a file while you talk to the agent. The cursor
  goes back at once when a call is running on a file, and otherwise at the next file it
  touches.
- In a terminal that doesn't report when a pane loses focus, the cursor goes back after 30
  seconds without input.

While the cursor is yours, the feed is closed and the agent works on a file off screen,
[the footer's corner](#the-corner) points at it, as in `↑ ✎ session.rs  f`. Click it, or
press `f`, to go there. When the last file the agent touched has no row, because it is
gone or hidden, `f` goes to the newest one that has. When none has, `f` says
`no agent file here`.

The agent also waits while a mouse button is down, and for two seconds after the pointer
moves over the tree.

`w` and `b` step through the files the agent changed, in the tree's order and round again
from the last to the first, opening the folders above each. They step through the files it
read when it has changed none. An open page follows along.

## The menu for a row

`m` opens a menu for the cursor's row, and a right-click opens it for the row under the
pointer. So does a click on the `⋮` that row shows at its right end; a second click on it
closes the menu. The menu lists what else you can do there, each with its key: open or
close, edit, show a file across the whole window, Quick Look on macOS, give it to the
agent, name it in the prompt, guard it, copy its path, or open a shell there. While rows
are marked, the four that take marks say how many they act on.

The menu opens out of its row, downward or, near the bottom of the pane, upward. It takes
keys and clicks from its first frame. Its row lies on a faint ground, the menu a step
above that, and the strongest patch marks the item `<CR>` runs. A peek under the row folds
until the menu closes.

The row's facts, such as its line counts, move two cells left to make room for the `⋮`.
Where the name needs that room, the facts go first, then two more cells from the name's
middle, never from its end. While a menu it opened is up, the footer says
`right-click or m opens it`, until you have opened one either way.

On [a page](#the-page), `m` opens the menu under the page's header, for its file, and the
first item closes the page. Closing the menu leaves you on the same line.

Press an item's key, click it, or press `<CR>` on it to run it. `<Esc>`, `q`, `m` or a
click elsewhere closes the menu.

## Naming a file in a prompt

Name a file with `@` in a prompt you send to the agent, such as `fix @src/main.rs`, and
the tree reveals the file and puts its cursor on it. A peek that `P` keeps open moves to
it too. When the prompt names several, the tree reveals each and the cursor goes to the
first. It stays there for five seconds before it
[follows the agent](#following-the-agents-files) again.

- It works with paths you type, paths the `@` key adds, and OpenCode's own `@` completion.
- A relative path starts from the session's directory. In Claude Code it starts from the
  agent's current directory, then the project's.
- Put double quotes around a path with a space, as in `@"my notes.md"`. The `@` key does
  this for you.
- A line range after the path, such as `#12-20`, is ignored.

The tree stays where it is when:

- The file doesn't exist, or is outside the tree's root.
- The tree [hides the file by its name](config.md#config-keys). The footer says nothing.
- You pressed a key or used the mouse in the companion in the last 5 seconds.
- A palette or the search prompt is open, or the feed or a page has the keys.
- You sent the prompt more than 10 seconds ago, as when the companion opens later.
- A subagent got the prompt, because the agent wrote it.

## What a tree row shows

A colour in the tree means the agent did it, except red, which also marks a merge conflict
and a broken link. Everything else is grey.

- **The icon** is the file's type until the agent touches the file, then the badge of what
  it did: read, edited, created, deleted, committed or pushed. A folder keeps its chevron.
- **The name** takes the badge's colour when the agent edited, created or deleted the file
  in its latest turn. A deleted file keeps a row, struck through. An ignored one is
  slanted.
- **The right end** shows `denied` when a guard stopped an edit there in the agent's
  current turn, else the lines added and deleted since the last commit, `conflict` while a
  merge is stopped there, or git's letter for a changed file whose lines aren't counted. A
  lock marks a guard, and a check a [mark](#marks). A closed folder shows the sum of its
  files' counts, and the badge of what the agent did inside: a pencil when it changed
  files in more than one way.
- **The row you point at**, with the cursor or the mouse, says one more thing when its
  right end is empty: `ignored`, `untracked`, or how long ago the agent touched it, else
  how long ago it changed.

`I` adds the age of every row, its lines from 44 columns and its size from 52. While a
call runs on a file, or inside a closed folder, the row that would show an age shows how
long the call has run instead, as in `14s`, in cyan. A name too long for the pane loses
its middle, and what doesn't fit beside a whole name goes, counts first.

A faint line runs down from every open folder, beside everything inside it. The line of
the cursor's folder is stronger while the tree has the keys. While a call runs on a file,
or inside a closed folder, the line beside that row takes the call's colour. With
[`theme.glyphs`](config.md#config-keys) set to `text`, or when the terminal doesn't report
its colours, only the cursor's folder has a line, and it stays grey.

A project without a row to show says `empty folder`, or `only hidden files`.

## A file's peek and page

A file opens the way a folder does, a step at a time. `l` unfolds a peek under its row,
`l` again gives the file the whole pane, and a third `l` [the whole window](#the-look).
`h` goes back a step each time.

The `⤢` at the end of a peek's last row and of a page's header goes straight to the whole
window. It is a different sign in a Nerd Font, and `<>` with
[`theme.glyphs`](config.md#config-keys) set to `text`. It shows only where the window has
more room than the pane, as [the look](#the-look) says.

### The peek

The peek takes a third of the tree's height, 4 to 12 rows, and fewer when it has less to
show. The cursor passes over it. Its rows are, from the top:

- The calls the agent made on the file, oldest first, each as its badge and how long ago.
  The oldest leave when the pane is narrow, and the whole row in a pane of few rows. When
  the last call was denied or failed, the next row says why in red, as in
  `edit denied · guarded`.
- The lines around a change, starting with the first, or the start of a file with no
  changes. A long line is cut. An empty file says `empty file`, and one that isn't text
  says so with its size, as in `binary · 10 KB`.
- Where that is, as in `line 41 · 1 of 2 changes`, or how many lines follow.

One peek is open at a time, so opening another closes the first. `]c` and `[c` step it
through the file's changes. `P` keeps one open under the cursor as it moves, and `P` again
stops that. While the cursor follows the agent, the kept peek shows each edit as it lands.

### The page

The page covers everything but the footer and, while it's open, [the activity](#the-feed).
Its header takes the place of the project's: the file's name, the lines added and deleted,
and the file's place among those `w` visits. Its folder and the calls on it come next. A
pane of 16 rows or fewer shows only the header.

- The Move keys move the page's cursor and scroll it, and `j` and `k` take a wrapped line
  as one. The footer gives the line it is on, as in `line 8`, and `e` edits the file
  there.
- `42gg` and `42G` go to line 42 of the file, or in a diff without that line to the
  nearest one it shows. A folder's diff goes by the file the cursor is in, and a diff the
  pager draws by its rows.
- `]c` and `[c` go to the next and previous change, then on to the next and previous
  changed file. In a diff the pager draws they go from file to file.
- `w` and `b` go to the next and previous changed file. The page's last row names the next
  one, and a click on it goes there.
- The page on screen stays until the next one is ready. When that takes over 200 ms, the
  next one's header shows over `loading…`.
- `l`, `<Space>` or a click on the `⤢` shows the file across the window.
- `h`, `<Esc>`, `q` or `<Tab>` goes back to the tree, which has kept its scroll, or to the
  peek the page came from. A changed file's peek then shows its diff, at the change
  nearest the line you were on.
- `m`, `?`, `g/`, `gr`, `zi` and `go` open over the page, and closing one leaves you on
  the same line. `/` searches the names in the tree, not the page's text, and `<Esc>` from
  it returns to the page.
- `A`, or a click on [the corner's](#the-corner) icon, opens the activity below the page,
  which keeps its line. `<C-w>j` moves the keys to the activity, and again back to the
  page. `<Space>` on a line there opens [the call's page](#a-calls-page), and going back
  from that shows the file's page again.

From 100 columns the page sits in a frame beside the tree, or below it when
[`preview.position`](config.md#config-keys) is `"below"`. The frame's title says what the
header of a page over the pane does, then `diff` when the page shows one. `<Tab>` hands
the keys to the tree and leaves the page there, where it shows the file under the cursor.
`<Tab>` or `<CR>` goes back in, and so does a click on the page. `<Esc>` closes the page,
from the tree too, and `h` does from the page.

`<CR>` on a folder opens and closes it; `d` on a folder opens the page of its whole diff.
A page beside the tree shows that diff too when the cursor is on a folder. A folder
without changes says `unchanged since the last commit`, and one git ignores says
`ignored by git`.

### The diff and the file

A file git reports changed, or the agent changed since its last commit, opens on its diff,
and any other file on its own lines. `d` switches the one on screen, and a page stays on
its line. The next file the cursor lands on picks its own view again.

The diff is what `git diff HEAD` shows, untracked files included. In a peek, and on a page
narrower than 60 columns, the companion draws it itself: added and deleted lines lie on a
green and a red ground, and a grey line above each group of changes says where it is, as
in `line 48 · impl Sessions`. The second part is the function or type around it, when git
finds one, without words such as `pub` and `async`. On a page of 60 columns or more each
line has its number beside it instead, except a deleted one, which has no line in the file
now. The cursor's band keeps the green or the red of the line under it. Where the terminal
doesn't report its colours, the lines' text is green and red instead.

A file whose changes the agent has committed opens on its lines, under `committed 2m ago`.

A page wraps a long line at a space, or beside its punctuation when no space fits, and
starts the rest two columns further in. In a peek, and on a page narrower than 60 columns,
each level of indentation takes two columns, however many the file uses, and a group of
changes leaves out the indentation that all its lines share. The file itself doesn't
change.

On a page of 60 columns or more, the diff runs through the pager `git diff` would use,
such as delta, so it looks as it does in your terminal. The pager is the first of these
that is set:

1. `GIT_PAGER`, as set when the companion started.
2. Your git config's `pager.diff`, when it holds a command.
3. Your git config's `core.pager`, then `PAGER`.

The companion draws a wide diff too when:

- Your git config sets `pager.diff` to `false`. This wins even over `GIT_PAGER`.
- No pager is set, or it is `less`, `more` or `cat`.
- The pager fails or runs for over 5 seconds. The page then names the pager, such as
  `delta timed out`.

A pager that timed out on a file or folder doesn't run on it again until you restart the
companion, and the page keeps naming it there. Other files and folders still go through
the pager. A pager that failed runs again when you next open that diff or it changes.

The pager reads the page's width from `COLUMNS`, and runs again when you resize the
terminal. The companion keeps the pager's text, colours and styles, except on the cursor's
line. There a soft band replaces the pager's background, and most text colours that would
be hard to read on the band change. On a terminal that doesn't report its colours, that
line shows the pager's colours in reverse video instead. Where the pager uses the
terminal's 16 ANSI colours, your [palette overrides](config.md#palette-overrides) replace
them on every line. The companion drops every other escape sequence, such as a hyperlink.
While a slow pager runs, the page shows its name, such as `delta…`, until the diff
appears. The page shows the first 1 MiB of a diff and of the pager's output.

A folder's diff lists its changed files in path order. Set
[`preview.diff_groups`](config.md#config-keys) to `"kind"` to put tests, builds and
generated files last, whether the pager or the companion draws the diff. A diff over 1 MiB
then loses those files first. Names match exactly, so `Tests` doesn't count. The files
that go last are:

- Any file under a folder named `test`, `tests`, `__tests__`, `__snapshots__`, `dist`,
  `build` or `out`, at any depth in the repo.
- Files ending in `.lock` or `.snap`.
- `package-lock.json`, `npm-shrinkwrap.json`, `pnpm-lock.yaml`, `bun.lockb` and `go.sum`.
- Files with `.min.`, `.test.` or `_test.` in their name, such as `app.min.js`,
  `app.test.ts` and `store_test.go`.

On a page, `n` and `N` still move the tree's cursor, and the page follows it.

## The look

In a narrow pane a line of code doesn't fit, so the look lends the file the whole Rex
window. The tree keeps its width, its side and its scroll, and the file fills the rest.

There are two ways in:

- `l` on the file's page, or a click on the `⤢` of its page or its peek. The page has the
  keys, on the line you were on, and `h` goes back to what you came from.
- `<Space>`, from anywhere. In the tree the keys stay there, so moving the cursor changes
  the file you see. `l`, `<CR>` or `<Tab>` moves them to the file, and `h` moves them back
  to the tree. On a page, `<Space>` does what `l` does.

Going back always puts the panes back as they were. A pane you had zoomed yourself stays
zoomed. These end the look:

- `<Space>`, `<Esc>`, `q` or a click on the `⤡` in the frame's title.
- `P`, which then keeps a peek open or stops.
- Something deleting the file you are looking at.
- Anything that makes the pane narrow again, such as zooming out in Rex.

The line under the file says what the agent in the covered pane is doing, or what it needs
from you. `ga` goes to its pane, which ends the look. A click on a key in that line
presses it.

There is no `⤢`, `l` does nothing on a page, and `<Space>` opens the file's page in the
pane instead, when:

- The companion isn't running in Rex, or its pane floats.
- The pane is the only one in its window.
- The window would leave the file fewer than 60 columns.

In a pane you zoomed yourself there is no `⤢` either, and `<Space>` shows the file beside
the tree.

## Search prompt

`/` opens the name search's prompt in the footer. In it:

- Type to edit the query. The cursor goes to the first match at or below where it was when
  you pressed `/`, opening the folders above the match. A file git ignores is found while
  its row is in the tree. `<BS>` deletes a character, and on an empty query closes the
  prompt.
- `<C-r>` switches between literal text and a regex.
- `<C-f>` limits the search to the folder the cursor was in when you pressed `/`, or lifts
  the limit.
- `<CR>` keeps the search and the cursor on its match. `n` and `N` then step through the
  rest, and the footer's left end shows the search and how many names match, as in
  `/ses 4`. `<Esc>` in the tree ends it.
- `<Esc>` or `<C-c>` clears the search and puts the cursor, the scroll and the folders
  back as they were. When you pressed `/` on a page, it returns to that page.

The right end of the line shows both options, then how many names match. While you type, a
grey `.*` stands for the regex and a grey folder for the folder limit. An option that is
on shows as `regex` or `in src/`, in colour. Click either to turn it on or off. In a
narrow pane the grey ones go first, and the count stays longest.

A click on a row or an activity line, or a drag, keeps the search and does what it always
does.

## Content search

`g/` opens a query line under the header. The tree stays on screen below it until a search
finds something, then the hits cover it, under the name of each file. The files the agent
changed this session come first, then the rest in the tree's order. A hit shows its line
number and the line, with what matched underlined. When the match is too far right to fit,
the line starts later, after a `…`. The query line's right end shows the same two options
as the `/` prompt, then the count, such as `7 in 3 files`. The keys start in the query
line. There:

- Type to edit the query. `q` and `?` are text here. Typing doesn't filter the hits of an
  earlier search.
- `<C-r>` switches between literal text and a regex.
- `<C-f>` limits the search to the folder under the tree cursor, or lifts the limit.
- `<CR>` runs the search and moves the keys to its hits. On an invalid regex it does
  nothing, and on an empty query it closes the palette.
- `<BS>` deletes a character, and on an empty query closes the palette. Deleting the last
  one also drops the hits, so the tree shows again.
- `<Esc>` or `<C-c>` clears the query and any hits, and turns the regex and the folder
  limit off. On an empty query it closes the palette.

As soon as a search starts, its hits have the keys, even while more arrive. A file that
arrives late takes its place in the order, and the cursor stays on its hit:

- The Move keys move between hits, passing over the file names. `<Down>` and `<Up>`, or
  `<C-n>` and `<C-p>`, also move a row, unless you bind them to an action.
- `<CR>` closes the palette, reveals the hit's file in the tree and opens its page at the
  line. On a hit the tree can't show, such as a file deleted since the search, the palette
  stays open and the cursor stays where it is, though the folders above the file may open.
  When the tree [hides the file by its name](config.md#config-keys), the footer says so.
- `/` returns to the query line, keeping the query and the hits.
- `g/` starts over with an empty query.
- `?`, `q`, `<C-c>`, `<C-x>d` or `<Esc>` closes the palette. After typed keys or a count,
  `<Esc>` only cancels them.
- Every other key does nothing.

## The keys sheet

`?` opens the keys sheet over everything between the header and the footer. It lists every
key action in groups, the ones you need most first. Keys that belong together share a row,
such as `j k` for down and up. The sheet writes `<C-d>` as `^d`, `<Space>` as `space` and
`<CR>` as `↵`.

Press a key on the sheet to close it and do what the key does, count included. A few keys
work on the sheet itself:

- The Move keys `j`, `k`, `gg`, `G`, `<C-d>`, `<C-u>`, `<C-e>` and `<C-y>` move the cursor
  over the rows and scroll. So do `<Down>` and `<Up>`, or `<C-n>` and `<C-p>`, unless you
  bind them to an action.
- `/` starts typing in the filter line.
- `<CR>` runs the first key of the row under the cursor. It takes no count: it always
  drops any digits or keys typed before it.
- `?`, `q`, `<C-c>`, `<C-x>d` or `<Esc>` closes the sheet. After typed keys or a count,
  `<Esc>` only cancels them.

A click on a key runs that key, and a click elsewhere on a row runs its first. The wheel
scrolls the sheet.

In the filter line:

- Type to find an action by its keys, what it does or its name in the config file. Each
  action then has a row of its own with all its keys. `q` and `?` are text here too. The
  filter ignores case unless you type a capital letter.
- `<Down>` and `<Up>`, or `<C-n>` and `<C-p>`, move the cursor a row. A Move action's
  single key works too when it types no character, such as `<C-d>`.
- `<CR>` runs the action under the cursor. Each change to the filter puts the cursor back
  on the first match.
- `<BS>` deletes a character. On an empty filter, it returns to the list.
- `<Esc>` or `<C-c>` clears the filter and returns to the list. Press `<Esc>` again to
  close the sheet.

Running `quit` from its row always quits, even where `q` only leaves the feed. An action
you unbound shows `unbound` in place of its keys, and still runs.

A row that is grey throughout can't run now, so `<CR>` and a click do nothing on it:

- `<C-r>` and `<C-f>` work only while you type a `/` or `g/` query.
- The feed's `<Space>`, which opens a call's page, and `O`, which hides outside edits, run
  only when you open the sheet while the feed holds the keys.

## Jump picker

The jump picker is a palette over everything between the header and the footer: a filter
line, then one row per place to jump to. A row shows the place's name, then the folder it
is in, which loses its start when the pane is narrow. Three keys open it:

- `zi` lists recent folders, with `~` for your home folder.
- `go` lists the files the agent's edits wrote
  [outside the project](config.md#edits-outside-the-project), newest first, in their
  absolute folders with symlinks resolved.
- `gr` lists the lines the agent named in its replies as `file:line`, such as
  `src/main.rs:12`. The newest reply comes first, and each reply keeps its own order.
  [Lines named in replies](#lines-named-in-replies) says which ones it leaves out.

A key with nothing to list opens no picker, and the footer says `no recent folders`,
`no edits outside` or `no lines mentioned yet`. `zi` first ranks the folders, and what you
type meanwhile goes into the filter line.

The filter line always has the keys:

- Type to keep only the rows whose path contains what you typed, which is underlined.
  Every letter is text, `j`, `k` and `q` included. The filter ignores case unless you type
  a capital letter, and each change puts the cursor back on the first match.
- `<Down>` and `<Up>`, or `<C-n>` and `<C-p>`, move the cursor a row. A Move action's
  single key works too when it types no character, such as `<C-d>`.
- `<CR>` closes the picker and goes to the row under the cursor:
  - Under `zi`, it roots the tree at the folder.
  - Under `go`, it roots the tree at the file's folder, with the tree's cursor on the
    file. When the tree hides the file by its name, the cursor goes to the first row and
    the footer says why.
  - Under `gr`, it puts the tree's cursor on the file and opens its page at the line. For
    a file outside the tree's root, it first roots the tree at the file's folder, and the
    tree [stops following the agent](config.md#following-the-agents-directory). When the
    file has since been deleted, `<CR>` under the root leaves the cursor where it is,
    though the folders above the file may open. Outside the root, it still roots the tree
    at the folder. When the tree hides the file by its name, the footer says so and no
    page opens. Under the root, the cursor stays where it is. Outside the root, the tree
    still roots at the folder, with the cursor on the first row.
- `<BS>` deletes a character, and on an empty filter closes the picker.
- `<Esc>` or `<C-c>` clears the filter. On an empty filter it closes the picker without
  jumping.

Every other key does nothing.

### Lines named in replies

`gr` lists the newest 200 lines the shown session's replies named, each once. A row shows
the file's name and line, then its folder from the tree's root, or its absolute folder
when it is outside the root.

- A relative path starts from the session's directory. In Claude Code it starts from the
  agent's current directory, then the project's.
- Of `src/main.rs:12:5` and `src/main.rs:12-20`, it lists line 12.
- It leaves out a file that didn't exist when the companion or the Claude Code plugin read
  the reply, a folder, a path with a space in it, and a subagent's replies.
- It looks for at most 100 paths per reply, so a very long reply can lose its last ones.
- With OpenCode, it covers the whole of each turn, and the session's earlier replies when
  the companion opens later. In a session with more than 2,000 tool calls, the oldest
  replies can be missing.
- With Claude Code, it covers only the final message of each turn, not what the agent
  wrote between tool calls. A turn you interrupt adds nothing.

## The feed

The feed is the list of the agent's recent activity below the tree. It starts closed: `A`
or a click on the icon in [the footer's corner](#the-corner) opens and closes it, and
[`feed.shown`](config.md#config-keys) starts it open. It takes a third of the rows it
shares with the tree, 12 at most, until you resize it with `<C-w>+` and `<C-w>-`. It holds
the newest 500 calls, the newest at the bottom.

Each line is one call. From left to right it shows:

- **What happened**, as a glyph: an edit, a new file, a deletion, a read, a search, a
  command, a commit, a push, a failure or a denial.
- **What it happened to**: the file's name, the command, or a commit's subject. A long
  name or command loses its middle, a subject its end. `+2` after a name means the call
  named two more files.
- **What went wrong**, in red, such as `exit 101`, `guarded` or `denied`. When nothing
  did, the file's folder, cut from the left to fit, or on a subagent's first line on
  screen, the subagent's type.
- **When it started**, such as `16m` ago, or `<1m` for under a minute. While it runs, how
  long it has run so far, in the working colour.

While a subagent's line is on screen, a rail to the left of the lines joins the calls of
each subagent. A pane under 42 columns has room for one rail, and one under 62 for two, so
subagents working at the same time share the last one.

The rule above the lines is bare until it has something to say: which subagents are at
work, how many edits `O` hides, and, once you scroll to the oldest line,
`older activity not loaded` when the session made more calls than the feed holds or the
companion didn't load them all. With one subagent at work the rule gives its type, such as
`general-purpose`, and that subagent's lines all show their folders. With more, it counts
them, as in `3 subagents`.

While the feed holds the keys, after `<C-w>j`:

- The Move keys move its cursor.
- `<Space>` or `<CR>` opens [the call's page](#a-calls-page). Outside the feed, `<Space>`
  opens [the look](#the-look).
- `O` hides the lines of edits that name only files outside the project, or shows them
  again.
- `l` reveals the line's first file or folder in the tree. When the tree
  [hides it by its name](config.md#config-keys), the footer says so instead.
- `h`, `<Esc>`, `<Tab>`, `<C-w>w`, `<C-w>j`, `q`, `<C-c>` or `<C-x>d` hands the keys back
  to the tree or the page above, rather than quitting.

Every other key works as usual.

An outside edit is an edit to a file
[outside the project](config.md#edits-outside-the-project). Its line shows a glyph before
the name, whether the edit succeeded, failed, was denied or still runs. The glyph depends
on [`theme.glyphs`](config.md#config-keys): a Nerd Font's external-link icon with `nerd`,
`↗` with `plain`, or `!` with `text`. `auto` picks `nerd` or `text`. A shell command's
line never shows it.

While `O` hides lines, the rule above the feed counts them, such as
`2 outside edits hidden`. An edit that also names a file in the project stays on screen.
The hiding applies to every session until you press `O` again or quit the companion.

[`activity.kinds`](config.md#activity-kinds) picks which kinds of call the feed lists. The
rule's count of outside edits leaves out calls of an unlisted kind.

### A call's page

`<Space>` or `<CR>` on a line opens the page of its call, laid out as
[a file's](#the-page). Its first row names the call as its line in the feed does, after
what it is doing while it runs, as in `editing session.rs`. The rows below give:

- How it ended, with the whole reason when it was denied or failed.
- Its commands, its first four paths and its commit.
- When it started, in your system's time zone, and how long it took. That is missing when
  the companion didn't see the call start or end.
- The agent that made it, and its tool.

A value too long for its row goes on in the next one. It breaks at a space, or beside its
punctuation when no space fits, so a path breaks after a `/`.

Under `changes since the last commit` comes the current git diff of the call's first file
or folder. It is what `git diff HEAD` shows for that path now, untracked files included,
not what the call changed, so an edit since committed shows
`unchanged since the last commit`. A diff that takes over 200 ms says `loading…` until it
is there. When the call was denied, or named no file, or only the tree's root or a folder
above it, there is no diff. `outside the tree` means the path isn't under the tree's root,
or is behind a symlinked folder.

The cursor shows only on the diff. `j` scrolls the call's rows until the diff is in view,
then puts the cursor on it, `]c` and `[c` go between the changes, and `42G` goes to line
42 of the diff's file. The feed stays below the page, and a click on another of its lines
shows that call instead. `h`, `<Esc>`, `q`, `<Space>` or `<C-w>j` goes back to the feed,
and `l` to the file in the tree. Hiding or leaving the feed closes the page, and so does
switching sessions. `P` and `d` close it too, then do what they always do.

## The mouse

A click acts when you let the button go over what you pressed, which stays lit until then.
To call a click off, let go somewhere else.

- A click on a file moves the cursor there and opens or folds its peek. A second click
  within 500 ms opens its page.
- A click on a peek opens the file's page, and the peek's last row turns bold under the
  pointer to say so.
- On a page, a click on the header goes back, one on a line moves the cursor there, and a
  second click within 500 ms edits the file at that line. A click on a page beside the
  tree gives it the keys, and one on the tree takes them back.
- A click on a folder's name moves the cursor there and opens or closes the folder. A
  double-click counts as one click.
- A click on a folder's icon, or left of it, opens or closes the folder and leaves the
  cursor where it is.
- A click on the `⋮` at the right end of the row under the pointer opens
  [the row's menu](#the-menu-for-a-row), and so does a right-click anywhere on the row.
- A drag marks the rows from the one you pressed to the one under the pointer.
- A Ctrl-click marks or unmarks the row.
- A Shift-click extends the marked range to the row, though your terminal may keep
  Shift-click for its own selection.
- A click on the empty space below the rows clears the marks.
- A click on [an activity line](#the-feed) moves the feed's cursor there and gives the
  feed the keys. A second click on it within 500 ms opens the call's page.
- A drag of the rule above the activity resizes it, as `<C-w>+` and `<C-w>-` do. The rule
  brightens under the pointer.
- The wheel scrolls the tree, a page or the activity, whichever is under the pointer,
  three rows a turn. Over a peek it scrolls the tree. In the tree the cursor stays on its
  row, even off screen, and the next key that moves it scrolls back to it. Activity
  scrolled back stays there as new calls arrive, until you scroll to its newest line again
  or close it.
- In the keys sheet, the `g/` palette and the jump picker, a click on a row does what
  `<CR>` does there, and the wheel scrolls the list.
- A click on the footer's `?` opens the keys sheet, and one on [its corner](#the-corner)
  opens and closes the activity, or opens it at the call the corner names.

What the pointer rests on lies on a faint ground, and on the cursor's brighter band while
you press it. The name on a row or an activity line brightens, and a control is bold. It
stays lit until the pointer moves, you press a key or the pane loses the focus.

The first and the last column of the pane stay free of text. A row's ground runs half a
column into each, so it never ends right at a letter, and all the way in with
[`theme.glyphs`](config.md#config-keys) set to `text`, or when the terminal doesn't report
its colours. A click there counts as one on the row beside it.

In a terminal that shows pictures through the Kitty graphics protocol, as Rex does, the
corners of these grounds are slightly round. Marked rows that touch are one shape, and so
are a row and the menu or the peek it opened. The menu's marked item is round too. The
corners are square in tmux, and wherever the grounds end at a whole column.

The row under the pointer stays there while files come and go above it. When something
else moves the rows, or a new call moves the feed's lines, the highlight goes until you
move the pointer, and a press within 200 ms still goes to the row or line that was there.

### The header

The header is the companion's top row. It shows the project's name, the branch, and at the
right how the branch stands: `⇡1 ⇣2` for the commits ahead of and behind its upstream, and
`5 changed` for the files git reports changed. The project's name is the root folder's, or
in a git worktree the main checkout's. A narrow pane shortens `5 changed` to `±5`, then
leaves out what is left at the right, then cuts the branch.

Rest the pointer on the header to see five toggles in the branch's place. A click on a
toggle, or on the blank cell on either side of it, runs its key's action. From left to
right:

| Toggle | Keys | Its icon shows |
| --- | --- | --- |
| Sort | `on`, `og`, `om` | the sort order; a click moves from name to git status to modified, then back to name |
| Folds | `zM`, `zR` | what a click does: collapse all while a folder shown directly under the root is open, otherwise expand all |
| Auto-collapse | `zA` | on, or off in a faint grey |
| Peek | `P` | on, or off in a faint grey |
| Details | `I` | on, or off in a faint grey; always off, and `I` shows nothing, when [`tree.columns`](config.md#config-keys) lists none of `size`, `lines` and `modified` |

The row under the header then says what a click on the toggle under the pointer does, and
its key, such as `sort: name → git og`. Elsewhere on the header it shows what the toggles
cover: the branch's whole name, how it stands, and the agent's last git command, such as
`committed 16m ago`.

The toggles leave when the pointer moves off the header, on any key, when the pane loses
focus, and after 3 seconds without a mouse event, because a pointer that leaves the pane
says nothing. They also work while the `/` prompt is open, and a click leaves it open.
While a palette, the keys sheet or a row's menu is open, the header stays as it is.

In a pane of 24 rows or more, the row under the header is blank until the row of the
cursor's folder scrolls off the top. Then it shows that folder's path from the root, cut
from the left to fit, and a click on it does nothing.

To select text in the pane, hold Shift while you drag in most terminals, or Option in
iTerm2.

## The footer

The footer is the companion's last row. From left to right:

- `?`, which opens [the keys sheet](#the-keys-sheet) on a click, or in its place a
  [search you kept](#search-prompt).
- Over a page, the line its cursor is on, then what the page is short of, such as
  `first 1 MiB of 1.0M`.
- How many files are `marked`, `in context`, written `outside` the project and `guarded`,
  each only when there are any. A narrow pane drops whole counts from the right.
- The corner, which says the same over a page as over the tree. When its words leave the
  page's line no room, the line goes.

A message about the key you pressed takes the row up to the corner's icon until your next
key press, click or wheel turn. It is red when the key could not do what you asked, as in
`Rex couldn't open it` when `e` can't open its pane. The `/` prompt takes the whole row
while you type in it.

### The corner

The icon in the bottom right corner opens and closes the feed, as `A` does. Under the
pointer it says so. While the feed is closed, the icon and the words before it say what
the agent is doing:

| When | The corner says |
| --- | --- |
| the pane has no Claude Code session to follow yet | `waiting for Claude Code` |
| the agent's session ended; the tree and the feed stay as they were | `Claude Code has exited` |
| OpenCode's service is not running | `OpenCode isn't running` |
| the connection to OpenCode's service broke | `reconnecting to OpenCode` |
| a guard denied an edit in the agent's current turn | `Cargo.lock · guarded` |
| a call failed in the last 5 seconds, or the agent's last call did | `cargo test · exit 101` |
| the cursor is yours and a call runs on a file off screen; a click on the words, or `f`, [goes there](#following-the-agents-files) | `↑ ✎ session.rs  f`, or `✎ session.rs  f` over another file's page |
| a command has run for 2 seconds or longer; `2 subagents` counts those at work | `cargo nextest run · 14s · 2 subagents` |
| the agent made a call in the last 10 seconds | the icon alone, in cyan |
| the agent's turn has ended and it changed files, until your next key or click or its next call; a click on the words, or `w`, goes to the next of them | `4 files changed  w` |
| the companion follows the agent, which has made no call yet | `Claude Code ready` or `OpenCode ready` |
| the same, for an OpenCode version the companion was not tested with | `OpenCode 1.2.3 untested` |

- A click on the words for a denial, a failure or a command opens the feed, gives it the
  keys and puts its cursor on that call. The icon only opens and closes the feed.
- The first row that applies wins, and a narrow pane shortens the words, then leaves them
  out.
- A failure gives way early to a command that reaches its 2 seconds after it. The words
  for a command or a failure stay for at least 1.5 seconds.
- While the keys sheet is open, the words say how to run a key instead.
- Opening the feed settles a denial or a failure: the corner doesn't repeat it once you
  close the feed.

## Opening the companion from OpenCode

In OpenCode, the reporter plugin, agent-filetree's plugin for the OpenCode TUI, adds one
command that opens the companion, focused, beside the pane at 35% of its width, or focuses
it when it is already open:

- Type `/filetree`.
- Press `ctrl+x`, then `d`, which OpenCode writes as `<leader>d`.
- Pick "Toggle file tree" in the command palette.

In the tree, `q` or `ctrl+x` then `d` closes the companion and returns focus to OpenCode.

To rebind it, use the command id `agent-filetree.toggle` in OpenCode's keybind config. If
you rebind it or OpenCode's leader, remap the companion's `quit` to match.

### The count in OpenCode's sidebar

The reporter adds a line such as `3 files touched` to OpenCode's own sidebar, inside or
outside Rex. It counts each file that changed while the agent worked, in the session and
its subagents' sessions, and updates after each of the agent's steps. The line is absent
until a file changes.

- Changes made by shell commands count, and so does a file you change yourself while the
  agent is working.
- Files git ignores don't count. Nothing counts outside a git repository, or with
  OpenCode's snapshots, its record of what each step changed, turned off.
- When the reporter can't read a session's earlier steps, a toast says the count may be
  low. It shows once, and the reporter tries again after the agent's next step.

OpenCode hides its sidebar when its pane is 120 columns wide or narrower, which is common
with the companion beside it. Press `ctrl+x`, then `b`, in OpenCode to show it. If the
reporter can't add the line, a toast says why when OpenCode starts, and `/filetree` still
works.
