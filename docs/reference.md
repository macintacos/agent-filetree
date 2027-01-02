# Reference

Facts to look up: how to open the tree, every key and click, what each sign means, and the
command line. The [user guide](guide.md) shows how to use them, and
[How it behaves](behaviour.md) gives the exact rules.

The companion is the program that draws the tree. The feed is its list of the agent's
recent activity, below the tree. A part of the companion "has the keys" when it gets what
you type.

## Open and close

| To | In OpenCode | In Claude Code |
| --- | --- | --- |
| open the tree and move the keyboard to it, or go to it when it is open | `/filetree`, `ctrl+x` then `d`, or "Toggle file tree" in the command palette | `/filetree` |
| open it by itself when the agent starts, leaving the keyboard with the agent | the [`autoOpen`](config.md#plugin-options) plugin option | the same |
| close it and go back to the agent | `q`, or `ctrl+x` then `d`, in the tree | the same |

- It opens to the right of the agent's pane, at 35% of that pane's width. The
  [`ratio`](config.md#plugin-options) plugin option changes the share.
- It needs Rex, and it closes when the program of the agent it opened from ends.
- `/filetree` runs no model turn in Claude Code, and works in the middle of one.
- OpenCode writes `ctrl+x` then `d` as `<leader>d`. To rebind it, use the command id
  `agent-filetree.toggle` in OpenCode's keybind config. If you rebind it or OpenCode's
  leader, [remap](config.md#remapping-keys) the tree's `quit` to match.

## Keys

Each table gives an action's default keys, what it does, and its name, which is its key
under `[keymap]` in the [config file](config.md#remapping-keys).
[Key notation](config.md#key-notation) says how keys are written.

### Move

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

A page, the feed, the keys sheet and the `g/` hits take these keys too. More:
[Moving and folding](behaviour.md#moving-and-folding).

### Tree

| Keys | Does | Action |
| --- | --- | --- |
| `h` | go back, collapse, or go to parent | `close_node` |
| `l` | expand, or peek, then page, then window | `open` |
| `<CR>` | the file's page, or open and close a folder | `open_page` |
| `-` | root one folder up | `navigate_up` |
| `f` | go to the agent's file | `go_to_agent_file` |
| `w` | next file the agent changed | `next_changed` |
| `b` | previous file the agent changed | `prev_changed` |
| `]c` | next change, then the next changed file | `next_change` |
| `[c` | previous change, then the file before | `prev_change` |
| `m` | menu for this row | `menu` |
| `_` | follow the agent's directory, or stop | `follow_agent` |
| `zi` | jump to a recent folder | `jump` |
| `go` | jump to a file edited outside | `jump_outside` |
| `gr` | go to a line the agent named | `references` |
| `e` | edit the file you are on in your editor, over the window | `edit` |
| `t` | shell in a split below | `shell` |
| `gx` | open with the default app | `default_app` |
| `gq` | Quick Look | `quick_look` |
| `I` | show or hide details: size, lines, age | `toggle_details` |
| `T` | all files, or only those the agent touched | `toggle_touched` |
| `H` | show or hide dotfiles | `toggle_dotfiles` |
| `zg` | light gitignored files fully or quietly | `toggle_gitignored` |
| `ga` | go to the agent's pane | `go_to_agent` |

More: [Moving and folding](behaviour.md#moving-and-folding),
[Following the agent](behaviour.md#following-the-agent),
[Opening a file elsewhere](behaviour.md#opening-a-file-elsewhere) and
[The jump picker](behaviour.md#the-jump-picker).

### Folds

| Keys | Does | Action |
| --- | --- | --- |
| `zc` | close the fold | `fold_close` |
| `zo` | open the fold | `fold_open` |
| `za` | toggle the fold | `fold_toggle` |
| `zR` | expand all | `expand_all` |
| `zM` | collapse all | `collapse_all` |
| `zA` | toggle auto-collapse | `toggle_auto_collapse` |

More: [Moving and folding](behaviour.md#moving-and-folding) and
[Auto-collapse](behaviour.md#auto-collapse).

### Sort

| Keys | Does | Action |
| --- | --- | --- |
| `on` | sort by name | `sort_by_name` |
| `og` | sort by git status | `sort_by_git_status` |
| `om` | sort by modified | `sort_by_modified` |

### Peek and page

| Keys | Does | Action |
| --- | --- | --- |
| `<Space>` | show the file across the window, or go back | `look` |
| `P` | keep a peek open under the cursor | `toggle_preview` |
| `d` | switch between the diff and the file | `toggle_diff` |
| `<Tab>`, `<C-w>w` | switch tree and page, or activity | `switch_region` |

More: [A file's peek and page](behaviour.md#a-files-peek-and-page) and
[The look](behaviour.md#the-look).

### Review

| Keys | Does | Action |
| --- | --- | --- |
| `r` | review the branch's changes, starting at the file or line you are on, or go back | `review` |
| `c` | comment on the line, the selection or the file, opening the review if it is closed | `comment` |
| `s` | in a review: suggest code for the line or the selection | `suggest` |
| `C` | in a review: comment on the whole file | `comment_on_file` |
| `d` | in a review: delete the comment | `delete_comment` |
| `]r` | in a review: next comment | `next_comment` |
| `[r` | in a review: previous comment | `prev_comment` |
| `x` | in a review: mark the file viewed and go to the next, or unmark it | `viewed` |
| `S` | in a review: hand the saved comments to the agent | `submit_review` |
| `u` | in a review: bring back the comments submitted or deleted last | `restore_comments` |
| `Y` | in a review: copy the saved comments | `copy_comments` |

The keys below are the tree's own, and do this in a review. Any other key of the tree does
nothing there.

| In a review, to | Press |
| --- | --- |
| move by a line, half a page or to an end, or scroll | the [Move](#move) keys |
| go to the next or previous change | `]c` and `[c`, or `}` and `{` |
| go to the next or previous file | `w` and `b` |
| select lines, starting at the cursor | `v` or `V`, then move; or `J` and `K` |
| end the selection, or else the search | `<Esc>` |
| go between the list and the diff | `<Tab>`, or `h` to the list and `l` to the diff |
| open or close a file, or a group of the list | `zo`, `zc` and `za`; `zR` and `zM` for all; `<CR>` on a file's name in the diff, or a group's in the list |
| edit a comment | `<CR>` or `c` on it |
| find text, and go through the matches | `/`, then `n` and `N` |
| edit the file at the line | `e` |
| copy the file's path and the line numbers | `y` |
| give the window back, or take it again | `<Space>` |
| go to the agent's pane | `ga` |
| list the review's keys | `?` |
| go back to the tree, or the file's page | `q` |

While you type a comment:

| To | Press |
| --- | --- |
| save it | `<C-s>` |
| pick its type: feedback, issue, question or nit | `<Tab>` for the next, except in suggested code; `<S-Tab>` for the previous |
| suggest code for the lines it is about, or go to the code it suggests | `<C-g>` |
| go between the words and the suggested code | `<Up>` and `<Down>`, or `<Left>` and `<Right>`, past the end of one |
| indent, in the suggested code | `<Tab>` |
| suggest deleting the lines | `<BS>` once the code is empty |
| take the suggestion away | `<BS>` once more |
| keep it as a draft | `<Esc>` or `<C-c>` |
| start a new line | `<CR>` |
| go to the line's start or end | `<C-a>` or `<C-e>`, or `<Home>` or `<End>` |
| go a word back or on | `<A-b>` or `<A-f>` |
| delete the word before the caret | `<C-w>` |
| delete to the line's start or end | `<C-u>` or `<C-k>` |

More: [The review](behaviour.md#the-review).

### Search

| Keys | Does | Action |
| --- | --- | --- |
| `/` | search names | `search` |
| `n` | next match | `search_next` |
| `N` | previous match | `search_prev` |
| `g/` | search contents | `grep` |
| `<C-r>` | in / and g/: toggle regex | `search_regex` |
| `<C-f>` | in / and g/: only this folder | `search_folder` |

More: [Name search](behaviour.md#name-search) and
[Content search](behaviour.md#content-search).

### Marks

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

Each acts on the marked rows, or on the cursor's row when nothing is marked. More:
[Marks and what they do](behaviour.md#marks-and-what-they-do).

### Feed

| Keys | Does | Action |
| --- | --- | --- |
| `A` | show or hide the activity | `toggle_feed` |
| `<C-w>+` | grow the feed | `feed_taller` |
| `<C-w>-` | shrink the feed | `feed_shorter` |
| `<C-w>j` | enter or leave the feed | `enter_feed` |
| `<Space>` | in the feed: the call's page | `inspect` |
| `O` | in the feed: hide outside edits | `hide_outside` |

More: [The feed](behaviour.md#the-feed).

### General

| Keys | Does | Action |
| --- | --- | --- |
| `?` | show the keys | `help` |
| `q`, `<C-c>`, `<C-x>d` | quit | `quit` |
| `R` | in agent-filetree's own repo: rebuild and restart | `rebuild` |

More: [The keys sheet](behaviour.md#the-keys-sheet) and
[Rebuilding the companion](behaviour.md#rebuilding-the-companion).

### Counts

Type digits before an action's keys to give it a count, such as `5j` or `10G`. A count
starts with `1` to `9`, so `0` alone is a key. `<Esc>` after typed keys or a count cancels
them and does nothing else.

| Keys | What a count does |
| --- | --- |
| down and up, with or without extending a range: `j`, `k`, `J`, `K` | moves that many rows |
| scroll: `<C-e>`, `<C-y>` | scrolls that many rows |
| half a page: `<C-d>`, `<C-u>` | scrolls that many rows for this press only, unlike vim's `'scroll'` option |
| first and last: `gg`, `G` | goes to that row, or on [a page](behaviour.md#the-page) to that line of the file |
| siblings, matches and changed files: `}`, `{`, `n`, `N`, `w`, `b` | goes that many on |
| feed size: `<C-w>+`, `<C-w>-` | changes it by that many rows |
| in a review, changes, files, comments and matches: `]c`, `[c`, `w`, `b`, `]r`, `[r`, `n`, `N` | goes that many on |
| in a review's diff, first and last: `gg`, `G` | goes to that line of the file the cursor is in |

Every other action ignores a count.

## The mouse

This is for a mouse or a trackpad. On an iPad, they do the same, except that
[nothing lights as you point](behaviour.md#a-mouse-on-an-ipad).

A click acts when you let the button go over what you pressed, so to call one off, let go
somewhere else. A second click counts as one of a pair within 500 ms.

| On | Do this | To |
| --- | --- | --- |
| a file | click | move the cursor there, and open or fold its [peek](behaviour.md#the-peek) |
| a file | click twice | open its [page](behaviour.md#the-page) |
| a folder's name | click | move the cursor there, and open or close the folder |
| a folder's icon, or left of it | click | open or close the folder, leaving the cursor |
| any row | right-click, or click the `⋮` at its right end | open [its menu](behaviour.md#the-menu-for-a-row) |
| any row | Ctrl-click | mark or unmark it |
| any row | Shift-click | extend the marked range to it, unless your terminal keeps Shift-click for itself |
| the rows | drag | mark from the row you pressed to the one under the pointer |
| the empty space below the rows | click | clear the marks |
| a peek | click | open the file's page |
| a key named [on screen](behaviour.md#the-keys-on-screen) | click | do what the key does |
| the switch under the header, as in `all  touched 5  T` | click the side that is off, the only side shown, or the key | switch between [all files and the touched ones](behaviour.md#only-the-touched-files) |
| a page's header, or a peek's last row when it names no keys | click the `⤢` | show the file [across the window](behaviour.md#the-look) |
| a page's header | click | go back |
| a page's line | click | move the page's cursor there |
| a page's line | click twice | edit the file at that line |
| a page's last row, when it names a file | click | go to that file, the next one the agent changed |
| a page beside the tree, or the tree beside it | click | give it the keys |
| a feed line | click | move the feed's cursor there and give the feed the keys |
| a feed line | click twice | open [the call's page](behaviour.md#a-calls-page) |
| the line above the feed | drag | resize the feed |
| a file or a comment in [a review](behaviour.md#the-review)'s list | click | go to it in the diff |
| a group's name in that list | click | open or close the group |
| a line of a review's diff | click | move the cursor there |
| a line or a comment of a review's diff | click twice | type a comment, or edit the one there |
| a file's name in a review's diff | click twice | open or close the file |
| the lines of a review's diff | drag, or Shift-click the last one | select them |
| the words or the suggested code in the box you type a comment in | click | move the caret there |
| the box you type a comment in | click a type, `save`, `suggest code` or `keep as a draft` | do what it says; in a narrow box, a click on the type goes to the next |
| the top row of a review's diff, in a narrow pane | click | go back to the list |
| a row in the keys sheet, the `g/` hits or the jump picker | click | do what `<CR>` does there |
| the version at the top of the keys sheet | click | open [its commit](behaviour.md#the-keys-sheet) on GitHub |
| the `?` at the bottom left | click | open [the keys sheet](behaviour.md#the-keys-sheet) |
| the icon at the bottom right | click | open or close the feed |
| the words beside that icon | click | go to [what they name](#the-corner) |
| the tree, a page, the feed or a list | turn the wheel | scroll it [a row a turn](behaviour.md#moving-and-folding) |

To select text in the pane, hold Shift while you drag in most terminals, or Option in
iTerm2.

### On a phone

In Rex's iOS app, on an iPhone or an iPad, your finger moves the highlight, which is the
cursor's row, and a tap acts on that row wherever in the tree you tap. So you never have
to hit a row, which is thinner than a fingertip. A row's menu works the same way, and
there you can tap anywhere. A single tap on the tree or in an open menu
[waits for a second one](behaviour.md#a-finger) before it acts.

| On | Do this | To |
| --- | --- | --- |
| the tree | swipe up or down | move the highlight that way, a row for each row you cross |
| the tree | flick | keep it moving after you let go, slower and slower |
| the tree | tap, or on an iPhone touch and hold | open or close the highlighted folder, or the highlighted file's [peek](behaviour.md#the-peek) |
| the tree | tap twice, within 250 ms | open [the highlighted row's menu](behaviour.md#the-menu-for-a-row) |
| the highlighted row's `⋮`, or up to five cells left of it | tap | open its menu |
| the highlighted file's peek | tap | open the file's [page](behaviour.md#the-page) |
| the last row of that peek | tap `page`, `edit`, `fullscreen` or `close` | do what it says; `fullscreen` shows the file [across the window](behaviour.md#the-look) |
| the row above the footer | tap a word | do what it says |
| the switch under the header | tap the side that is off, or the only one shown | switch between [all files and the touched ones](behaviour.md#only-the-touched-files) |
| a page's header | tap the `⤢` | show the file [across the window](behaviour.md#the-look) |
| a page's header | tap | go back |
| a button under the header | tap | do what [the toggles' table](#the-headers-toggles) says |
| the `?` at the bottom left | tap | list every key, or close the list |
| the icon at the bottom right | tap | open or close the feed |
| anywhere, while a row's menu is open | swipe up or down | move the menu's highlight that way |
| anywhere, while a row's menu is open | tap | do what the highlighted item says |
| anywhere, while a row's menu is open | tap twice, within 250 ms | close the menu |
| a page, the feed or a list | swipe up or down | scroll it, a row for each row you cross |
| [a review](behaviour.md#the-review)'s diff | tap a line | move the cursor there, or while you select lines, take the selection on to it |
| a review's list or its diff | swipe up or down | scroll it, a row for each row you cross |

With no menu open, a swipe moves only [what it started on](behaviour.md#a-finger),
wherever your finger goes.

The `?`, the icon at the bottom right, a page's header, a `⤢`, a named key and the switch
under the header also take a tap [close beside them](behaviour.md#a-finger). Anywhere
else, a tap does what a click does. A finger can't mark rows or resize the feed, so use
[the keys](#keys) for those. Rex passes on nothing for two fingers or a sideways swipe. A
tap with three fingers arrives as a tap with one, so it can't do anything else.

A trackpad or a mouse on an iPad does what [The mouse](#the-mouse) says. You can go back
and forth between it and your finger. Until your first click, though, scrolling with it
[moves the highlight](behaviour.md#a-mouse-on-an-ipad), as a swipe does.

### The header's toggles

Rest the pointer on the header, the top row, to see five toggles in the branch's place. A
click on one runs its key's action, and the row below says what a click does. In Rex on an
iPhone or an iPad they are
[buttons under the header](behaviour.md#the-buttons-on-a-touchscreen) instead, whatever
you point with. From left to right:

| Toggle | Keys | Its icon shows | Its button says |
| --- | --- | --- | --- |
| Sort | `on`, `og`, `om` | the sort order; a click moves from name to git status to modified, then back to name | `sort` |
| Folds | `zM`, `zR` | what a click does: collapse all while a folder shown directly under the root is open, otherwise expand all | `fold`, or `open` when a tap expands all |
| Auto-collapse | `zA` | on, or off in a faint grey | `auto` |
| Peek | `P` | on, or off in a faint grey | `peek` |
| Details | `I` | on, or off in a faint grey; always off, and `I` shows nothing, when [`tree.columns`](config.md#config-keys) lists none of `size`, `lines` and `modified` | `info` |

## Signs and colours

### What the agent did

These stand at the right end of a file's row, and mark its lines in the feed. A row shows
up to three, the newest at the edge and the older ones fainter. The icon before the name
always shows [the file's type](config.md#palette-overrides) or a folder. What the agent
does changes only [its colour](behaviour.md#what-a-tree-row-shows). The last two columns
are what [`theme.glyphs`](config.md#config-keys) draws without a Nerd Font.

| Sign | Colour | Means | `plain` | `text` |
| --- | --- | --- | --- | --- |
| eye | blue | read | `○` | `R` |
| pencil | yellow | edited | `✎` | `E` |
| plus | green | created | `+` | `N` |
| bin | red | deleted | `✕` | `D` |
| commit | your text colour | committed | `●` | `C` |
| arrow up | your text colour | pushed | `↑` | `P` |

While a call works on a file, the row shows [the sign of its tool](#the-tools) instead of
the sign from this table. It does so until the call's
[light and glow](behaviour.md#shimmer) are gone, about eight seconds after it ends. When
the tool has no sign, the row shows the one the call leaves, or else the sign for its kind
of call from the table below.

The feed marks a call that failed, was denied, committed or pushed with the sign for that.
Any other call takes the sign of its tool, and where its tool has none, the badge for the
file it wrote, or else one of these:

| Sign | Means | `plain` | `text` |
| --- | --- | --- | --- |
| magnifier | a search | `⌕` | `?` |
| terminal | a command | `❯` | `$` |
| branch | a `git` or `gh` command | `⎇` | `@` |
| cog | any other tool | `•` | `*` |
| cross in a circle, red | a call that failed | `✗` | `x` |
| no-entry sign, red | a call that was denied | `⊘` | `!` |
| arrow out of a box, before the call's own sign | an edit [outside the project](behaviour.md#edits-outside-the-project) | `↗` | `!` |

In the feed and the corner, a running call is cyan, or its tool's own colour. Once it
ends, its sign takes the colour of the badge it leaves: blue after `cat`, yellow after
`sed -i`. On a file's row, the sign has the badge's colour from the start.

### The tools

A sign is an icon and its colour. A tool's sign shows on the row of a file the tool works
on, in the feed and in [the corner](#the-corner). These need a Nerd Font, so `plain` and
`text` have none of them. [`theme.tools`](config.md#tool-signs) adds signs or replaces
these.

| Sign | Tools | Own colour |
| --- | --- | --- |
| magnifier | `rg`, `grep`, `egrep`, `fgrep`, `ag`, and Claude Code's `Grep` | none |
| magnifier on a folder | `ls`, `find`, `fd`, `tree`, `eza`, and the agents' `Glob` | none |
| dot and star, `.*` | `sed`, `awk`, `gawk`, `perl` | none |
| braces | `jq`, `yq` | none |
| graph | `codegraph` | none |
| Git's logo | `git` | your text colour |
| GitHub's logo | `gh` | your text colour |
| split window | `rex` | magenta |
| Rust's logo | `cargo`, `rustc`, `rustfmt`, `rustup` | none |
| Python's logo | `python`, `python3`, `uv`, `uvx`, `pytest`, `ruff` | none |
| Node's logo | `node`, `npm`, `npx`, `pnpm`, `yarn`, `bun`, `bunx`, `deno` | none |
| Go's logo | `go`, `gofmt` | none |
| globe | `curl`, `wget`, and the agents' web tools | none |
| robot | the agents' subagent tools | none |
| wand | the agents' skill tools | none |

A command line that runs several tools takes the sign of the first that has one. On a
file's row, it takes the sign of the command that names the file.

### At the end of a row

| The row ends with | Means |
| --- | --- |
| counts, `+9 −1` | lines added and deleted since the last commit; on a closed folder, the sum for its files |
| a letter | git's letter for a changed file whose lines aren't counted |
| a red `conflict` | a merge is stopped here |
| a check | the row is marked |
| up to three signs, the newest at the edge | [what the agent did](#what-the-agent-did) to the file, or inside a closed folder |
| seconds in cyan, `14s` | how long the call on this row has run |

The row you point at, with the cursor or the mouse, can say one more thing:

| The row says | Means |
| --- | --- |
| the word `ignored` | git ignores the file |
| the word `untracked` | git doesn't track the file yet |
| an age, `5m` | how long ago the agent touched the file, or how long ago the file changed when the agent hasn't |

### The corner

The icon in the bottom right corner opens and closes the feed. While the feed is closed,
the icon and the words before it say what the agent is doing. The first row that applies
wins:

| When | The corner says |
| --- | --- |
| the pane has no Claude Code session to follow yet | `waiting for Claude Code` |
| the agent's session ended while the tree stays open, as when you started the tree by hand; the tree and the feed stay as they were | `Claude Code has exited` |
| OpenCode's service is not running | `OpenCode isn't running` |
| the connection to OpenCode's service broke | `reconnecting to OpenCode` |
| a call failed in the last 5 seconds, or the agent's last call did; a command or an MCP tool that starts after it replaces it | `cargo test · exit 101` |
| a call runs on a file off screen; a click on the words, or `f`, [goes there](behaviour.md#following-the-agents-files) | `↑ ✎ session.rs  f`, or `✎ session.rs  f` over another file's page |
| a command or an MCP tool runs; its time shows from 2 seconds, and `2 subagents` counts those at work | `cargo nextest run · 14s · 2 subagents` |
| any other call runs, or the agent made one in the last 10 seconds | the icon, in cyan, with `2 subagents` when some are at work |
| the agent's turn has ended and it changed files, until your next key or click or its next call; a click on the words, or `w`, goes to the next of them | `4 files changed  w` |
| the companion follows the agent, which has made no call yet | `Claude Code ready` or `OpenCode ready` |
| the same, for an OpenCode version the companion was not tested with | `OpenCode 1.2.3 untested` |

While the agent's turn lasts, the signs of its last four calls stand before the words, the
newest last, unless the words are about a failure or a file off screen.

[The corner](behaviour.md#the-corner) says what a click on the words does, and how long
each one stays.

## Command line

`agent-filetree [flags]` draws the tree. The plugins start it for you, so you need these
only to run it by hand:

- `--pane <ID>`: the terminal pane whose agent to follow. Inside Rex it is the pane's
  `$REX_BLOCK`, and quitting goes back to that pane. Without it, the tree follows the most
  recently active OpenCode session under `--root`, and never Claude Code.
- `--parent-pid <PID>`: quit when this process ends. The plugins pass the agent's.
- `--root <DIR>`: the folder the tree shows, the current one by default.
- `--service-file <PATH>`: the OpenCode service file to read instead of the default.
- `--log-level <LEVEL>`: how much to log: `off`, `error`, `warn`, `info` (the default),
  `debug` or `trace`.
- `--version`: print the installed version, such as `0.1.0`, or `0.1.0-4f2a91c` for a
  build from a commit that isn't the release's own, then the commit's page on GitHub. `-V`
  prints the version alone.
- `--help`: print this list.

To follow one pane by hand, print its id in that pane, then use the id in another:

```bash
echo "$REX_BLOCK"
agent-filetree --pane <ID> --root <the agent's folder>
```

Two commands do something else:

- `agent-filetree setup` registers the plugins, asking first.
  [What `setup` does](install.md#what-setup-does) lists its questions.
- `agent-filetree hook` is what the Claude Code plugin runs on each tool call.
  [What the hook records](install.md#what-the-hook-records) says what it writes.

## Files

`<state>` is `$XDG_STATE_HOME`, or `~/.local/state` when that is unset. `<config>` is
`$XDG_CONFIG_HOME`, or `~/.config`.

| What | Where |
| --- | --- |
| [your settings](config.md) | `<config>/agent-filetree/config.toml` |
| logs, one file a day for seven days | `<state>/agent-filetree/logs/` |
| [recent folders](behaviour.md#the-jump-picker), when zoxide has none | `<state>/agent-filetree/roots` |
| what each Claude Code session did, and the files you gave it with `a` | `<state>/agent-filetree/claude/` |
| the comments of [your reviews](behaviour.md#the-review), and the files you marked viewed | `<state>/agent-filetree/reviews/`, one file for each branch in each folder it is checked out in |
| which session each Rex pane shows | `<state>/agent-filetree/block_<uuid>.json`, and in OpenCode a `.sock` beside it |
| how to reach OpenCode's service, which OpenCode writes | `<state>/opencode/service.json` |
