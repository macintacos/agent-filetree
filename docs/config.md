# Config file

The companion reads its settings from
`${XDG_CONFIG_HOME:-~/.config}/agent-filetree/config.toml`. Every key is optional: a
missing file, table or key takes its default. A TOML syntax error, an unknown table, key
or [key action](#key-actions), or a value of the wrong kind or out of range stops the
companion before it draws, and the error names the file, the line and the key.

## Defaults

The block below sets every key to its default, so a config file that holds it changes
nothing. Copy the keys you want to change.

```toml
[keymap]
down = ["j"]
up = ["k"]
top = ["gg"]
bottom = ["G"]
half_page_down = ["<C-d>"]
half_page_up = ["<C-u>"]
scroll_down = ["<C-e>"]
scroll_up = ["<C-y>"]
next_sibling = ["}"]
prev_sibling = ["{"]
close_node = ["h"]
open = ["l"]
open_page = ["<CR>"]
navigate_up = ["-"]
go_to_agent_file = ["f"]
next_changed = ["w"]
prev_changed = ["b"]
next_change = ["]c"]
prev_change = ["[c"]
menu = ["m"]
follow_agent = ["_"]
jump = ["zi"]
jump_outside = ["go"]
references = ["gr"]
edit = ["e"]
shell = ["t"]
default_app = ["gx"]
quick_look = ["gq"]
toggle_details = ["I"]
toggle_dotfiles = ["H"]
go_to_agent = ["ga"]
fold_close = ["zc"]
fold_open = ["zo"]
fold_toggle = ["za"]
expand_all = ["zR"]
collapse_all = ["zM"]
toggle_auto_collapse = ["zA"]
sort_by_name = ["on"]
sort_by_git_status = ["og"]
sort_by_modified = ["om"]
look = ["<Space>"]
toggle_preview = ["P"]
toggle_diff = ["d"]
switch_region = ["<Tab>", "<C-w>w"]
search = ["/"]
search_next = ["n"]
search_prev = ["N"]
search_regex = ["<C-r>"]
search_folder = ["<C-f>"]
grep = ["g/"]
mark = ["v"]
mark_range = ["V"]
extend_down = ["J"]
extend_up = ["K"]
clear_marks = ["<Esc>"]
yank_relative = ["y"]
yank_absolute = ["Y"]
toggle_feed = ["A"]
feed_taller = ["<C-w>+"]
feed_shorter = ["<C-w>-"]
enter_feed = ["<C-w>j"]
inspect = ["<Space>"]
hide_outside = ["O"]
send_context = ["a"]
clear_context = ["gc"]
insert_path = ["@"]
toggle_guard = ["x"]
help = ["?"]
quit = ["q", "<C-c>", "<C-x>d"]

[theme]
glyphs = "nerd"

[theme.palette]

[tree]
columns = ["size", "lines", "modified", "git"]
long_file_lines = 500
show_dotfiles = true
ignore = [".git"]

[activity]
kinds = ["read", "write", "search", "shell", "git", "other"]

[feed]
shown = false
height = 12

[shimmer]
enabled = true

[auto_collapse]
enabled = false
delay_seconds = 10

[footer]
key_hint = true

[branch_row]
upstream = false

[palette]
spacing = false

[preview]
position = "auto"
diff_groups = "off"

[editor]
command = "nvim"
```

## Config keys

| Key | Default | Values | Read by |
| --- | --- | --- | --- |
| `keymap.<action>` | each action's default keys | a list of key sequences | `src/keymap.rs` |
| `theme.glyphs` | `"nerd"` | `nerd` (Nerd Font icons), `plain` (Unicode symbols, for a terminal without a Nerd Font), `text` (ASCII), `auto` (`text` when `TERM` is `dumb` or `linux` or the locale isn't UTF-8, otherwise `nerd`) | `src/theme.rs` |
| `theme.palette.<colour>` | your terminal's own colour | `#` and six hex digits; `<colour>` is one of the 16 names in [Palette overrides](#palette-overrides) | `src/theme.rs` |
| `tree.columns` | all four | a list of the columns the tree may show: any of `size`, `lines`, `modified`, `git`; `git` covers the counts of added and deleted lines, the letter of a changed file without them, and the words `conflict`, `ignored` and `untracked`; the others start hidden until `I` shows them; without `modified` the row you point at doesn't show its age either; the order you list them in changes nothing; `[]` leaves only what the agent did, guards and marks | `src/app/columns.rs` |
| `tree.long_file_lines` | `500` | a whole number above 0, or `"off"`; a file with more lines than the number shows its line count in bold, in the same grey as the others, but a folder never does; it needs the `lines` column, which shows while `I` shows the details and the pane is at least 44 columns wide | `src/app/columns.rs` |
| `tree.show_dotfiles` | `true` | `true`, `false` (the companion starts with every file and folder whose name starts with a dot hidden); `H` shows or hides them until the companion quits; hiding removes rows only, so a folder's size, counts and badge still cover what is hidden inside it | `src/app/columns.rs` |
| `tree.ignore` | `[".git"]` | a list of file and folder names to hide, such as `[".git", "node_modules"]`; your list replaces the default, so `[]` shows `.git`; a name matches exactly, at any depth, with no wildcards, and can't be empty or hold a `/`; `H` doesn't show them; as with dotfiles, only the rows go | `src/app/columns.rs` |
| `activity.kinds` | all six | a list of the kinds of call the feed and the tree show: any of `read`, `write`, `search`, `shell`, `git`, `other`, in any order; `[]` shows none; see [Activity kinds](#activity-kinds) | `src/app/activity.rs` |
| `feed.shown` | `false` | `true` (the feed is open when the companion starts), `false` (it is closed) | `src/app/feed.rs` |
| `feed.height` | `12` | the most rows an open feed takes, the rule above it included, at least 1; it takes a third of the rows it shares with the tree when that is fewer, until you resize it | `src/app/feed.rs` |
| `shimmer.enabled` | `true` | `true`, `false` | `src/app/shimmer.rs` |
| `auto_collapse.enabled` | `false` | `true`, `false` | `src/app/shimmer.rs` |
| `auto_collapse.delay_seconds` | `10` | whole seconds, at least 1 | `src/app/shimmer.rs` |
| `footer.key_hint` | `true` | `true` (the footer shows the first key bound to `help`, `?` by default), `false` (it doesn't; the key still works) | `src/app/help.rs` |
| `branch_row.upstream` | `false` | `true` (the row under the header names the branch's upstream, such as `origin/main`, while the pointer rests on the header; a branch without one shows none, a row too narrow for the whole name leaves it out, and the agent's last git call shows only if it fits in the room left), `false` (it doesn't) | `src/app/git.rs` |
| `palette.spacing` | `false` | `true` (the `?`, `g/`, `zi`, `go` and `gr` palettes draw a blank row above and below their filter or query line, unless the palette is under five rows tall; the `/` prompt in the footer never takes any), `false` (only below, and only when the palette is at least 17 rows tall) | `src/app/palette.rs` |
| `preview.position` | `"auto"` | where [a page](keys.md#the-page) goes in a pane of 100 columns or more: `auto` and `beside` (beside the tree), `below` (under it); a narrower pane gives the page all its room, so the key does nothing there | `src/preview.rs` |
| `preview.diff_groups` | `"off"` | `off` (a folder's diff lists its files in path order), `kind` ([tests, builds and generated files](keys.md#the-diff-and-the-file) come after the rest) | `src/git_diff.rs` |
| `editor.command` | `"nvim"` | a program's name or path, never blank, passed as one argument and never split, as `<command> [+<line>] <file>` in a pane that floats over the Rex window, started in the tree's root; Rex starts it with your login shell's environment, so it must be on that `PATH`; put arguments in a wrapper script | `src/launch.rs` |

`theme.glyphs = "nerd"`, the default, checks nothing about your terminal. If icons show as
boxes or blanks, it has no Nerd Font: set `"plain"`. On a terminal without UTF-8, or where
`TERM` is `dumb` or `linux`, set `"text"`, or `"auto"` to have the companion pick `text`
there. `auto` can't detect a missing Nerd Font either.

No config key picks the diff's pager. A page of 60 columns or more uses the pager your git
config names for `git diff`, such as delta, as [keys.md](keys.md#the-diff-and-the-file)
describes. A peek and a narrower page never run a pager. `preview.diff_groups` applies at
every width.

## Palette overrides

The companion draws in your terminal's 16 ANSI colours, the slots numbered 0 to 15, so it
follows your terminal's theme. `[theme.palette]` replaces any of them inside the companion
and leaves the terminal itself alone:

```toml
[theme.palette]
cyan = "#8be9fd"
```

A value is `#` and six hex digits, in either case. An override applies everywhere the
companion draws that colour. The [shimmer](#shimmer-and-auto-collapse) and the grounds it
lights are mixed from the colours of the calls they stand for.

| Key | ANSI slot | What the companion draws in it |
| --- | --- | --- |
| `black` | 0 | nothing of its own; syntax highlighting and pagers may use it |
| `red` | 1 | deleted files and lines, denied edits, errors, conflicts, broken links, and the footer's messages about what a key could not do |
| `green` | 2 | created, added and untracked files, and added lines |
| `yellow` | 3 | edited, modified and renamed files, and warnings |
| `blue` | 4 | read files |
| `magenta` | 5 | syntax highlighting in a peek or a page |
| `cyan` | 6 | the accent: running calls, the corner's icon while the agent works, keys on the keys sheet, the file the corner points at, the active region's border, and a diff's hunk headers |
| `white` | 7 | nothing of its own; syntax highlighting and pagers may use it |
| `bright_black` | 8 | muted text, when your terminal doesn't report its colours |
| `bright_red` | 9 | nothing of its own; syntax highlighting and pagers may use it |
| `bright_green` | 10 | nothing of its own; syntax highlighting and pagers may use it |
| `bright_yellow` | 11 | nothing of its own; syntax highlighting and pagers may use it |
| `bright_blue` | 12 | nothing of its own; syntax highlighting and pagers may use it |
| `bright_magenta` | 13 | nothing of its own; syntax highlighting and pagers may use it |
| `bright_cyan` | 14 | nothing of its own; syntax highlighting and pagers may use it |
| `bright_white` | 15 | nothing of its own; syntax highlighting and pagers may use it |

- Syntax highlighting uses these colours too, so it follows your overrides. So does a diff
  pager's output in the 16 colours. A pager's 24-bit colours don't change, and neither do
  its 256-colour ones (indexes 16–255).
- You can't override the default text and background colours. The companion's greys are
  steps between the two: names, counts and icons the agent left alone, the committed and
  pushed badges, and the header's and footer's quiet text.
- The companion adjusts a colour's contrast only in the tree, on the cursor row and on the
  control under the pointer, and only when your terminal reports its colours. Elsewhere,
  pick a colour that reads on your terminal's background.
- `NO_COLOR` turns overrides off, along with every other colour.

## Key actions

A key action is something the companion does when its keys are pressed. Each action has
default keys; [keys.md](keys.md) lists them in groups:

| Action | Default keys | Does |
| --- | --- | --- |
| `down` | `j` | moves the cursor down |
| `up` | `k` | moves the cursor up |
| `top` | `gg` | moves the cursor to the first row, or to row _count_ |
| `bottom` | `G` | moves the cursor to the last row, or to row _count_ |
| `half_page_down` | `<C-d>` | scrolls the view and the cursor down half the view |
| `half_page_up` | `<C-u>` | scrolls the view and the cursor up half the view |
| `scroll_down` | `<C-e>` | scrolls the view down a row; the cursor moves only to stay on screen |
| `scroll_up` | `<C-y>` | scrolls the view up a row; the cursor moves only to stay on screen |
| `next_sibling` | `}` | goes to the next row that is no deeper than this one, past what is in this folder; takes a count |
| `prev_sibling` | `{` | goes to the previous row that is no deeper than this one, which is the folder's own row from the first row in it; takes a count |
| `close_node` | `h` | collapses the folder under the cursor, or moves to its parent folder; folds a file's peek, and on a page goes back to what was open before it |
| `open` | `l` | expands the folder under the cursor; on a file or a symlink, unfolds [a peek](keys.md#the-peek) under its row, or opens its page when the peek is open |
| `open_page` | `<CR>` | opens [the page](keys.md#the-page) of the file under the cursor; on a folder, expands or collapses it; in the feed, opens the page of the line's call |
| `navigate_up` | `-` | roots the tree one folder up; does nothing at `/` |
| `go_to_agent_file` | `f` | puts the cursor on the file the agent is working on, or the last one it touched that still has a row, and lets it follow the agent from there; see [Following the agent's files](keys.md#following-the-agents-files) |
| `next_changed` | `w` | goes to the next file the agent changed, opening the folders above it, and from the last to the first; steps through the files it read when it changed none; takes a count |
| `prev_changed` | `b` | goes to the previous one |
| `next_change` | `]c` | goes to the next change in the open peek or page, then to the first change of the next file the agent changed; with neither open, starts at the cursor's file when it has changes, as a peek; ignores a count |
| `prev_change` | `[c` | goes to the previous change, then to the last one of the file before |
| `menu` | `m` | opens [the menu for the row](keys.md#the-menu-for-a-row) |
| `follow_agent` | `_` | roots the tree at the agent's directory and follows it from there, or stops following it; the footer says which; does nothing while no session shows; see [Following the agent's directory](#following-the-agents-directory) |
| `jump` | `zi` | opens the jump picker, a palette that lists up to 10 recent folders and filters them as you type; `<CR>` roots the tree at the one under the cursor; see [Jumping to a recent folder](#jumping-to-a-recent-folder) |
| `jump_outside` | `go` | opens the jump picker on the files the session's edits wrote outside its project, newest first, and filters them as you type; `<CR>` roots the tree at the folder of the one under the cursor, with the cursor on the file; see [Edits outside the project](#edits-outside-the-project) |
| `references` | `gr` | opens the jump picker on the lines the agent's replies named as `file:line`, newest reply first, and filters them as you type; `<CR>` opens the page at the one under the cursor; see [keys.md § Lines named in replies](keys.md#lines-named-in-replies) |
| `edit` | `e` | opens the node under the cursor in `editor.command`, in a pane that floats over the Rex window, at the line under the page's cursor while its page is open, or at the change its peek shows; outside Rex it does nothing and logs why |
| `shell` | `t` | opens a shell in a Rex split below the companion, in the folder under the cursor; on a file or a link, in the folder holding it; outside Rex it does nothing and logs why |
| `default_app` | `gx` | opens the node under the cursor with the system's default app: `open` on macOS, `xdg-open` on Linux |
| `quick_look` | `gq` | shows the node under the cursor in Quick Look; macOS only |
| `toggle_details` | `I` | shows or hides whichever of the tree's Size, Lines and Modified columns `tree.columns` allows, until the companion quits; they start hidden, and Lines needs a pane 44 columns wide and Size one 52 wide |
| `toggle_dotfiles` | `H` | shows or hides files and folders whose names start with a dot, until the companion quits; the footer says which; `tree.show_dotfiles` sets how they start |
| `go_to_agent` | `ga` | goes to the pane the companion was opened from; with none, or outside Rex, the footer says so |
| `fold_close` | `zc` | collapses the folder under the cursor, or its parent folder and moves there |
| `fold_open` | `zo` | expands the folder under the cursor |
| `fold_toggle` | `za` | expands or collapses the folder under the cursor; on a file, as `zc` |
| `expand_all` | `zR` | expands every folder the tree shows except `.git`, within the depth and folder limits |
| `collapse_all` | `zM` | collapses every folder |
| `toggle_auto_collapse` | `zA` | turns auto-collapse on or off until the companion quits; the footer says which; see [Shimmer and auto-collapse](#shimmer-and-auto-collapse) |
| `sort_by_name` | `on` | sorts by name |
| `sort_by_git_status` | `og` | sorts by git status |
| `sort_by_modified` | `om` | sorts by modified time |
| `look` | `<Space>` | shows the node under the cursor across the whole Rex window, beside the tree, or goes back; without room for that, opens its page in the pane; see [keys.md § The look](keys.md#the-look) |
| `toggle_preview` | `P` | keeps [a peek](keys.md#the-peek) open under the cursor as it moves, or stops, which folds it |
| `toggle_diff` | `d` | switches the open peek or page between the node's git diff against HEAD (staged and unstaged changes together; on a folder, the diffs of every changed file under it) and its file; with neither open, opens the page of the diff |
| `switch_region` | `<Tab>`, `<C-w>w` | goes back from a page; during a look, moves the keys between the tree and the file; otherwise moves them between the tree and a shown feed |
| `search` | `/` | opens the name search prompt in the footer; the cursor goes to the first match as you type; see [Name search](#name-search) |
| `search_next` | `n` | reveals the next match below the tree cursor, wrapping around |
| `search_prev` | `N` | reveals the previous match above the tree cursor, wrapping around |
| `search_regex` | `<C-r>` | while you type a `/` or `g/` query, switches between literal text and a regex |
| `search_folder` | `<C-f>` | while you type a `/` or `g/` query, limits the search to the folder the tree cursor was in when you pressed the key, or lifts the limit |
| `grep` | `g/` | opens the content search palette; see [Content search](#content-search) |
| `mark` | `v` | marks or unmarks the cursor row, and makes it the range's anchor |
| `mark_range` | `V` | starts a marked range at the cursor row, keeping the marks already made |
| `extend_down` | `J` | moves down and marks every row from the range's anchor to the cursor |
| `extend_up` | `K` | moves up and marks every row from the range's anchor to the cursor |
| `clear_marks` | `<Esc>` | clears every mark, or ends a kept name search when nothing is marked; after typed keys or a count it only cancels them |
| `yank_relative` | `y` | copies the marked paths, one per line, or else the cursor row's, relative to the root, through OSC 52 |
| `yank_absolute` | `Y` | copies the marked paths, one per line, or else the cursor row's, as absolute paths, through OSC 52 |
| `toggle_feed` | `A` | shows or hides the activity feed, as a click on the footer's corner does |
| `feed_taller` | `<C-w>+` | grows a shown feed by the count (default 1), always leaving the tree one row |
| `feed_shorter` | `<C-w>-` | shrinks a shown feed by the count (default 1), never below one row |
| `enter_feed` | `<C-w>j` | moves the keys to the feed, or back to the tree, showing a hidden feed first; while the feed holds the keys, `open` reveals the line's first file or folder in the tree, `open_page` opens [the call's page](keys.md#a-calls-page), and `close_node`, `clear_marks`, `switch_region` and `quit` hand the keys back, or close that page while it is open |
| `inspect` | `<Space>` | works only while the feed holds the keys: opens or closes [the page of the cursor line's call](keys.md#a-calls-page): its details, then the current git diff of its first file or folder |
| `hide_outside` | `O` | works only while the feed holds the keys: hides the lines of edits that name only files outside the session's project, or shows them again; while they are hidden, the rule above the feed counts them; see [Edits outside the project](#edits-outside-the-project) |
| `send_context` | `a` | sends the marked paths, or else the cursor row's, to the focused session as context, relative to its directory: to OpenCode after a second's pause, to Claude Code from its next turn |
| `clear_context` | `gc` | removes the context sent to the focused session |
| `insert_path` | `@` | adds the marked paths, or else the cursor row's, to the prompt in the agent's pane without submitting it, each as `@<path>`: relative to the session's directory, or absolute when outside it or with no session open; needs `--pane` and Rex, and otherwise the footer says why |
| `toggle_guard` | `x` | guards the marked paths, or else the cursor row's, from agent edits by writing the worktree's guard file; unguards them when every one is already guarded |
| `help` | `?` | opens the keys sheet, which lists every key action by group: pressing a key on it runs it, `search` filters it, `<CR>` runs the action under the cursor, and `help`, `quit` or `<Esc>` closes it; see [keys.md](keys.md#the-keys-sheet) |
| `quit` | `q`, `<C-c>`, `<C-x>d` | leaves the companion and focuses the pane it opened from; during a look, only goes back from it |

While a page is open, the Move actions move its cursor and scroll it.

Digits typed before an action's keys are a count, such as `5j` or `10G`. A count starts
with `1` to `9`, so `0` alone is a key. Counts apply to the Move actions, to `n` and `N`,
to `J` and `K`, and to `<C-w>+` and `<C-w>-`; the others ignore them. A count moves `j`,
`k`, `J` and `K` that many rows, and `<C-e>` and `<C-y>` scroll that many rows. A count on
`<C-d>` or `<C-u>` scrolls that many rows for that press only, and later presses scroll
half the view again, unlike vim's `'scroll'` option.

An entry under `[keymap]` replaces that action's default keys rather than adding to them,
so `quit = ["x"]` makes `x` the only quit key, and `quit = []` unbinds it.

The companion doesn't start when two actions would share a key, or when one's keys start
another's, such as `g` and `gg`. The error names both actions and the change that fixes
it: give your action another key, or unbind the other one with `[]`.

## Marks, copying and the mouse

A mark is a path, not a row, so it stays through folds, sorts and `-`, even while its row
is hidden. At most 100 paths can be marked at once; a mark past that is refused, and the
footer says "at most 100 marks".

`v` marks or unmarks the cursor row and makes it the range's anchor, as does a Ctrl-click.
`V` starts a new range at the cursor row, keeping the marks already made. `J` and `K` move
the cursor down or up, a count's worth of rows, and mark every row from the anchor to the
cursor; moving back toward the anchor shrinks the range again. `<Esc>` clears every mark,
but after typed keys or a count it only cancels them, and with nothing marked it ends a
kept name search.

`y` copies the marked paths relative to the root, one per line, and `Y` copies them as
absolute paths; with nothing marked, both copy the cursor row's path. The copy goes
through OSC 52, so it needs a terminal that allows OSC 52 clipboard writes.

With the mouse, a drag marks the rows it crosses, a Ctrl-click marks or unmarks the row, a
Shift-click extends the range to it, though the terminal may keep Shift-click for its own
selection, and a click on the empty space below the rows clears the marks.
[The mouse](keys.md#the-mouse) lists what the other clicks, the feed's rule and the wheel
do. The pointer on [the header](keys.md#the-header), the companion's top row, shows the
tree's toggles there: a click on one runs its key's action, and resting the pointer on one
shows what a click does and its key. The toggles also work while the `/` prompt is open,
and a click leaves it open. To select text in the pane, hold Shift while dragging in most
terminals, or Option in iTerm2.

`a` sends the marked paths, or else the cursor row's, to the focused session, OpenCode or
Claude Code, as context the agent sees on its next turn, and `gc` removes it. For Claude
Code the companion writes the context to the session's context file, which the plugin adds
to every turn's system prompt while this companion runs; when the pane moves to a new
session on `/clear` or `/resume`, the context moves with it. While the focused session
holds context sent from this companion, the footer shows "N in context". When a send or
clear fails, the footer says why: "no session for context" on the home screen, otherwise
"OpenCode isn't running", "can't reach OpenCode", "OpenCode answered" and the status code,
or "can't save the context".

`@` adds the marked paths, or else the cursor row's, to the prompt in the agent's pane,
the one `--pane` names, each as `@<path>` with a space on either side. It submits nothing,
and the keys stay in the tree. A path is relative to the focused session's directory, or
absolute when it is outside that directory or no session is open, and one that contains
whitespace is quoted, as `@"a b.txt"`. It needs Rex and an attached pane. When adding
fails, the footer says why: "no agent pane attached", "@ needs Rex", "name isn't safe to
send" or "Rex couldn't send it". A name is unsafe when it holds a control character or a
double quote, or isn't UTF-8, and one such path keeps every marked path from being added.
OpenCode shows a path longer than about 150 characters as `[Pasted ~1 lines]`.

`x` guards the marked paths, or else the cursor row's, so the agent's edits there are
denied, by the guards plugin in OpenCode and by the Claude Code plugin in Claude Code;
pressing it again when every one is guarded unguards them. A guarded row ends with a lock,
a row under a guarded folder shows one while you point at it, and the footer shows "N
guarded". The footer then says "guarded N paths" or "unguarded N paths". When `x` fails,
it says why instead: "guard file is invalid", "can't read guards here", "guards not saved"
or "nothing here to guard". A guard file that can't be opened shows no count and no locks
until `x` says why. When the agent's edit is denied, its row flashes red once, for 0.7
seconds, or the nearest folder shown when the edit would have created a file, the footer's
corner names the file, and the feed shows the reason. The file then ends with "denied",
and its lock turns red, until the agent's next turn or until an edit of it lands. This
holds for a denial from before the companion started too. When the tree hides the file by
its name, the nearest folder shown flashes instead, and nothing flashes for a hidden file
directly under the root. Guards live in the guards plugin's guard file, one per worktree
outside the worktree, so they survive a companion restart.

## Edits outside the project

The project is the git worktree that holds the session's directory, or that directory
itself when it isn't in a git repository. When the agent moves to another worktree of the
same repository, that worktree joins the project, and earlier edits there stop counting as
outside. The project stays the same when you root the tree elsewhere, and when the agent
moves to another repository.

The footer shows "N outside" once the agent's edit tools, such as edit and write, have
written files outside the project: N is how many files, a subagent's included. An edit
that failed, was denied or still runs doesn't count, and neither does a file a shell
command wrote. The agent's own files outside the project, such as Claude Code's plans and
memory, do count.

The first write that counts also shows "wrote outside the tree" in the footer until your
next key press, click or wheel turn. Each session shows it once while the companion runs,
even when the write happened before the companion opened.

`go` lists the files, and `O` in the feed hides the edits: see
[keys.md § Jump picker](keys.md#jump-picker) and [keys.md § The feed](keys.md#the-feed).

## Following the agent's directory

The tree starts at the session's folder, then roots itself at each directory the agent
moves to. Only the session's own agent moves it, never a subagent.

- With Claude Code, the tree follows the working directory: a `cd`, or entering or leaving
  a worktree, moves it.
- With OpenCode, the tree follows the working directory of each shell call.

A move waits while [the cursor is yours](keys.md#following-the-agents-files), and for five
seconds after the tree revealed a file your prompt named. It also waits while a peek or a
page is open, the feed holds the keys, a palette is open, or a name search is open or
kept. When the agent moves several times meanwhile, the tree goes only to the last
directory. A move keeps the folders you had open, and the cursor on its file or the
nearest folder above it that the tree still shows.

When you pick a root yourself, with `-`, `zi`, `go`, or `gr` on a file outside the root,
the tree stops following the agent and stays at your root. Press `_` to take the tree to
the agent's directory at once, give it the cursor and follow the agent again. While the
tree follows the agent, `_` stops it and leaves the tree where it is. The footer says
`not following the agent` when you stop it, and `following the agent` when `_` resumes it.
Switching to another session, other than one of its subagents', also makes the tree follow
again, without a footer message.

While no session shows, on OpenCode's home screen or after a session ends, the tree stays
where it is and `_` does nothing. When a session shows again, even the same one, the tree
goes to its folder and follows the agent, also if you had picked a root.

Moving the tree doesn't change which edits count as
[outside the project](#edits-outside-the-project), except that another worktree of the
same repository joins the project once the agent works there.

Three limits:

- OpenCode has no working directory that a `cd` changes. The tree follows the `workdir`
  the agent gives a shell call, and returns to the session's folder on a shell call
  without one.
- While the tree shows another worktree, `x` guards that worktree's files, but Claude Code
  enforces only the guards of the worktree its session started in.
- While the tree shows a worktree other than the one the companion started in, of the same
  repository or of another, a commit made outside the agent can take up to five seconds to
  show, because the companion watches the git folder of only its starting worktree. A
  commit the agent makes shows at once.

## Jumping to a recent folder

`zi` opens the jump picker, a palette of up to 10 recent folders, leaving out the root
shown now. Typing keeps only the folders whose path, with `~` for your home folder,
contains the text; the filter ignores case unless you type a capital letter. `<CR>` roots
the tree at the folder under the cursor. `<Esc>` or `<C-c>` clears the filter, and on an
empty filter closes the picker without jumping. Every letter is text here, so move with
`<Down>` and `<Up>`, `<C-n>` and `<C-p>`, or any Move action's single key that types no
character, such as `<C-d>`. A jump clears a name search, whose matches belong to the old
root. [keys.md § Jump picker](keys.md#jump-picker) lists every key.

When zoxide is installed, it ranks the folders. Otherwise, or when zoxide lists none, the
companion ranks its root history, most recent first, kept in
`$XDG_STATE_HOME/agent-filetree/roots` (or `~/.local/state/agent-filetree/roots`). The
root history holds the startup root and each folder picked in the picker; `-` does not add
to it.

A jump moves only the tree, never the agent. Switching sessions resets the root to that
session's folder.

## Shimmer and auto-collapse

While the focused session family's agent reads, writes, searches, runs a command or
commits, each row it touches shimmers: a soft light crosses the icon and name, lifting the
ground under them, and starts again until the call ends. It moves at one speed, so it
crosses a three-letter name in just under a second and a ten-letter one in 1.3 seconds.
The first crossing always finishes, however quick the call, and on a new file it starts
when the file's row appears. After that, the light fades where it is within 0.3 seconds of
the call's end, and the name settles into its resting colour. While the call runs, the
name is bold and in the colour of the light.

The light takes the colour of the badge the call leaves: blue read, yellow edited, green
created, red deleted, your text colour committed or pushed. A search, a shell command or
another call, or a call that failed, shimmers cyan. The line beside the row, down from the
folder it is in, takes the colour too.

A search lights the folder it searches while it runs, and its feed line names that folder;
a search of the root, or of a folder above it, lights nothing until its found files light,
and until then its feed line names the tool. A search opens no folder: what it found
inside a closed one lights that folder, and so does any call on something inside it. The
files of one commit light from the top of the tree down, each 120 ms after the one above,
or sooner when that would take the last past 1.2 s. A row two calls touch at once shimmers
until the last ends, the newer call's light on top. A call whose end never arrives stops
after two minutes. A subagent's touches shimmer too.

When your terminal doesn't report its colours, or `NO_COLOR` is set, nothing can glow. The
name turns bold instead, and an underline three letters wide moves along it. A denied
edit's name is then reversed for its 0.7 seconds.

The companion draws about 30 frames a second while a row is lit or
[a row's menu](keys.md#the-menu-for-a-row) opens, and none otherwise.
`[shimmer] enabled = false` stops the shimmer and shows a menu whole at once, and a denied
edit's flash then holds still for its 0.7 seconds. A row's running seconds still count.

While [the cursor is the agent's](keys.md#following-the-agents-files), it goes to each
file the agent reads or changes. A file inside a closed folder is revealed while its call
runs and for three seconds after, with the shimmer on or off, unless the tree hides its
name or [`activity.kinds`](#activity-kinds) leaves out the call.

With `[auto_collapse] enabled = true`, or once `zA` turns it on, a folder that activity
opened closes `delay_seconds` after the last call below it ends, so it stays open while a
call inside it runs; a call whose end never arrives counts as ending when its Claude Code
turn ends, or two minutes after it started, whichever comes first. A folder you opened,
closed or toggled with a fold key or a click is never closed for you, and neither is one
holding your cursor when its time comes. One holding the agent's cursor closes once the
agent goes elsewhere. `zA` turns auto-collapse on or off until the companion quits, and
forgets the folders that activity opened so far.

## Activity kinds

`[activity] kinds` lists the kinds of call the feed and the tree show. Every kind shows by
default. To follow only what the agent changes, list `write` alone:

```toml
[activity]
kinds = ["write"]
```

| Kind | Calls | Badges |
| --- | --- | --- |
| `read` | reading a file | read |
| `write` | edits, writes and patches, and shell commands that change or commit a file | edited, created, deleted, committed, pushed |
| `search` | searches of names or contents | none |
| `shell` | shell commands that don't run `git` or `gh` | none |
| `git` | shell commands that run `git` or `gh` | committed, pushed |
| `other` | every other tool, such as a subagent or a to-do list | none |

- A shell command that changes or commits a file shows under `write` once it ends, and
  under `shell` or `git` from its start.
- An unlisted call has no feed line, badge, ghost row or shimmer, and doesn't open folders
  or scroll the tree. A ghost row is the row a deleted file keeps in the tree.
- A file keeps one badge, so with `["read"]` a file read and then edited shows none.
- The header, the footer's `N outside`, `go`, following the agent's directory and what a
  row shows of a denied edit ignore this setting.

When the feed has calls but none of a listed kind, it reads `Only other kinds, hidden`.

## Name search

`/` opens a search prompt in the footer. Typing searches every file and folder name under
the root, folders not yet opened included, highlights the matching names on screen and
moves the tree cursor to the first match at or below where it was. A query with no
uppercase letter ignores case; in a regex, a letter after a backslash, as in `\S`, doesn't
count.

In the prompt, `<C-r>` switches between literal text and a regex, and `<C-f>` limits the
search to the folder the cursor was in when the prompt opened. A click on `.*` or the
folder at the line's right end does the same. Bind each of these two to a single key: a
longer sequence never fires, and a printable key can no longer be typed in the prompt.
`<BS>` deletes a character, and on an empty query closes the prompt. `<CR>` keeps the
search with the cursor on its match, until `<Esc>` in the tree ends it; in the prompt,
`<Esc>` or `<C-c>` clears it and puts the cursor back where it was.

`n` and `N` reveal the next and previous match below or above the tree cursor, opening the
folders on the way and wrapping around at the ends. `n`, `N` and `<CR>` move the tree
cursor even while a page is open, and the page follows it. A match the tree cannot show,
such as a file created after its folder was opened, is skipped and drops out of the count.
Names the tree hides, as dotfiles or through `tree.ignore`, never match, and neither does
anything inside a hidden folder. The search looks in no folder `.gitignore` names, and
never in `.git`, `node_modules` or `target`, until you open it: every matching name with a
row in the tree counts, an ignored file's too.

## Content search

`g/` opens a query line over the tree, which stays on screen until the first hits arrive.
The query line takes the editing keys and the `<C-r>` and `<C-f>` toggles of the `/`
prompt, and ignores case as `/` does. Typing only checks the query, so an invalid regex
shows at once. `<CR>` runs the search, and its hits fill in under the query while it runs,
grouped under each file's name, each with its line number and the line's text.

The search runs the first tool installed, in this order:

- `rg`, which honours `.gitignore` and searches hidden files. A regex uses Rust's syntax.
- `git grep`, inside a git repository, which searches tracked and untracked files but not
  ignored ones. A regex is an extended regex.
- `grep`, which searches every file. A regex is an extended regex.

The palette checks a regex as Rust syntax; under `git grep` and `grep`, escapes such as
`\d` are not supported.

Each skips binary files and never enters `.git`, `node_modules` or `target`. The query is
always passed as a pattern, never run by a shell or read as a flag. The palette keeps the
first 200 hits and says so when there were more. `rg` and `git grep` search by path, so
the same search keeps the same hits. The files the agent changed this session are listed
first, then the rest in the tree's order.

Once the search has started, the Move keys move between hits. `<CR>` closes the palette,
reveals the hit's file in the tree and opens its page at the line, so `e` then opens the
file at that line. Hits in files the tree hides are listed, but `<CR>` can't open one: the
palette stays open and the footer says `hidden by its name`. `/` returns to the query,
`g/` starts over, and `?`, `q` or `<Esc>` closes the palette. Every other key does
nothing. [keys.md § Content search](keys.md#content-search) lists the keys of the query
line and the hits.

## Key notation

Keys are written in vim's notation, one string per key sequence:

- A plain character is that key, and its case matters: `G` is Shift+g. Several keys in one
  string are a sequence pressed in order, such as `gg` or `g<Tab>`. A sequence fires on
  its last key, and a key that continues no sequence starts over, tried on its own;
  `<Esc>` instead only cancels the typed keys or count. A sequence that equals or starts
  another bound sequence is an error, since the longer one could never fire, and so is one
  that starts with `1` to `9`, which types a count, or has `<Esc>` after its first key,
  which cancels it. `inspect` and `hide_outside` are the exceptions: their sequences may
  equal another action's, as `inspect`'s equals `look`'s, start it, or be started by it.
  Neither may equal or start the other. While the feed holds the keys, these two take
  their sequences and the other action's keys don't fire, so `inspect = ["qq"]` stops `q`
  leaving the feed. Elsewhere the other action's keys work as usual.
- A named key goes in angle brackets, case ignored: `<Esc>`, `<CR>` (or `<Enter>`,
  `<Return>`), `<Tab>`, `<BS>` (or `<Backspace>`), `<Space>`, `<Del>` (or `<Delete>`),
  `<Insert>`, `<Up>`, `<Down>`, `<Left>`, `<Right>`, `<Home>`, `<End>`, `<PageUp>`,
  `<PageDown>` and `<F1>` to `<F12>`.
- A modifier goes before the key inside the brackets: `C-` for control, `A-` or `M-` for
  alt and `S-` for shift, as in `<C-d>`, `<A-x>` or `<C-A-x>`. `<S-a>` is the same key as
  `A`.
- `<lt>` is the `<` key, since a bare `<` opens a named key.
- A control character typed into the string, such as a raw tab or escape, is an error:
  write it as a named key, such as `<Tab>` or `<Esc>`.

## Plugin options

The plugins take their options in each agent's own config, not in `config.toml`. For
OpenCode, see [the reporter's options](../README.md#the-reporter). `agent-filetree setup`
asks whether to turn on `autoOpen` when it first adds the reporter or the Claude Code
plugin. When it moves either one to another version, it keeps the options you already set.

The Claude Code plugin takes three. Claude Code asks for them when you install the plugin
and lists them in `/config`. An invalid value falls back to its default.

| Option | Default | Values | What it does |
| --- | --- | --- | --- |
| `autoOpen` | `false` | `true`, `false` | opens the companion once, unfocused, when an interactive Claude Code starts (not in `claude -p` runs) |
| `ratio` | `35` | a whole number from 1 to 99 | sets the companion's share of the pane's width, in percent |
| `command` | `agent-filetree` | an absolute path or a name on the `PATH` Claude Code starts with | names the companion program `/filetree` runs |
