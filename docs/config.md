# Config file

Every setting, its default and what it takes. The program that draws the tree, called the
companion here, reads them from
`${XDG_CONFIG_HOME:-~/.config}/agent-filetree/config.toml`. Every key is optional: a
missing file, table or key takes its default. A TOML syntax error, an unknown table, key
or key action, or a value of the wrong kind or out of range stops the companion before it
draws, and the error names the file, the line and the key.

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
toggle_touched = ["T"]
toggle_dotfiles = ["H"]
toggle_gitignored = ["zg"]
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
review = ["r"]
comment = ["c"]
suggest = ["s"]
comment_on_file = ["C"]
delete_comment = ["d"]
next_comment = ["]r"]
prev_comment = ["[r"]
viewed = ["x"]
submit_review = ["S"]
restore_comments = ["u"]
copy_comments = ["Y"]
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
rebuild = ["R"]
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
gitignored = false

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

[pane]
title_icon = ""

[preview]
position = "auto"
diff_groups = "off"

[review]
header = ""
footer = ""

[editor]
# command = "nvim" # when unset: $EDITOR, or else nvim
```

## Config keys

| Key | Default | Values | Read by |
| --- | --- | --- | --- |
| `keymap.<action>` | each action's default keys | a list of key sequences | `src/keymap.rs` |
| `theme.glyphs` | `"nerd"` | `nerd` (Nerd Font icons), `plain` (Unicode symbols, for a terminal without a Nerd Font), `text` (ASCII), `auto` (`text` when `TERM` is `dumb` or `linux` or the locale isn't UTF-8, otherwise `nerd`) | `src/theme.rs` |
| `theme.palette.<colour>` | your terminal's own colour | `#` and six hex digits; `<colour>` is one of the 16 names in [Palette overrides](#palette-overrides) | `src/theme.rs` |
| `theme.tools.<name>` | the glyph set's own signs | `{ icon = "…", colour = "…" }`; see [Tool signs](#tool-signs) | `src/theme/signs.rs` |
| `tree.columns` | all four | a list of the columns the tree may show: any of `size`, `lines`, `modified`, `git`; `git` covers the counts of added and deleted lines, the letter of a changed file without them, and the words `conflict`, `ignored` and `untracked`; the others start hidden until `I` shows them; without `modified` the row you point at doesn't show its age either; the order you list them in changes nothing; `[]` leaves only your marks and what the agent did | `src/app/columns.rs` |
| `tree.long_file_lines` | `500` | a whole number above 0, or `"off"`; a file with more lines than the number shows its line count in bold, in the same grey as the others, but a folder never does; it needs the `lines` column, which shows while `I` shows the details and the pane is at least 44 columns wide | `src/app/columns.rs` |
| `tree.show_dotfiles` | `true` | `true`, `false` (the companion starts with every file and folder whose name starts with a dot hidden); `H` shows or hides them until the companion quits; hiding removes rows only, so a folder's size, counts and signs still cover what is hidden inside it | `src/app/columns.rs` |
| `tree.ignore` | `[".git"]` | a list of file and folder names to hide, such as `[".git", "node_modules"]`; your list replaces the default, so `[]` shows `.git`; a name matches exactly, at any depth, with no wildcards, and can't be empty or hold a `/`; `H` doesn't show them; as with dotfiles, only the rows go | `src/app/columns.rs` |
| `activity.kinds` | all six | a list of the kinds of call the feed and the tree show: any of `read`, `write`, `search`, `shell`, `git`, `other`, in any order; `[]` shows none; see [Activity kinds](#activity-kinds) | `src/app/activity.rs` |
| `activity.gitignored` | `false` | `true` (the agent's activity on files that git ignores opens folders and lights rows, as on any other file), `false` (it opens no folder, and nor does naming such a file with `@` in a prompt; it [lights only an ignored row that already shows](behaviour.md#shimmer), more quietly; the feed lists the calls either way); `zg` switches it until the companion quits | `src/app/activity.rs` |
| `feed.shown` | `false` | `true` (the feed is open when the companion starts), `false` (it is closed) | `src/app/feed.rs` |
| `feed.height` | `12` | the most rows an open feed takes, the rule above it included, at least 1; it takes a third of the rows it shares with the tree when that is fewer, until you resize it | `src/app/feed.rs` |
| `shimmer.enabled` | `true` | `true` (a [light](behaviour.md#shimmer) crosses the rows the agent is working on and leaves a glow, [the corner's](behaviour.md#the-corner) signs and words come up in steps, a new, deleted, moved or edited file's row [moves](behaviour.md#how-a-changed-files-row-moves), the rows of a folder that opens [come out of it](behaviour.md#how-a-folder-opens), a row's menu opens in steps, the tree [glides](behaviour.md#moving-and-folding) to where a jump goes and [to the agent's files](behaviour.md#scrolling-to-the-agents-files), a fast scroll [slows to a stop](behaviour.md#moving-and-folding), and the tree's rows [fade in](behaviour.md#following-the-agents-directory) in another folder), `false` (none of them: the tree still goes to the same places, in one step) | `src/app/shimmer.rs` |
| `auto_collapse.enabled` | `false` | `true` (folders the agent's activity opened [close again](behaviour.md#auto-collapse)), `false`; `zA` switches it until the companion quits | `src/app/shimmer.rs` |
| `auto_collapse.delay_seconds` | `10` | how long after the agent's last call below a folder ends it closes, in whole seconds, at least 1 | `src/app/shimmer.rs` |
| `footer.key_hint` | `true` | `true` ([the most useful keys](behaviour.md#the-keys-on-screen) show above the footer and in a peek, and `?` in the footer), `false` (they don't; [the keys on screen](behaviour.md#the-keys-on-screen) says what stays) | `src/app/help.rs` |
| `branch_row.upstream` | `false` | `true` (the row under the header names the branch's upstream, such as `origin/main`, while the pointer rests on the header; a branch without one shows none, a row too narrow for the whole name leaves it out, and the agent's last git call shows only if it fits in the room left), `false` (it doesn't) | `src/app/git.rs` |
| `palette.spacing` | `false` | `true` (the `?`, `g/`, `zi`, `go` and `gr` palettes draw a blank row above and below their filter or query line, unless the palette is under five rows tall; the `/` prompt in the footer never takes any), `false` (only below, and only when the palette is at least 17 rows tall) | `src/app/palette.rs` |
| `pane.title_icon` | `""` | text such as `"🌲"`, or any icon your terminal's font has, to put before the name of the tree's root in the pane's title, which Rex shows, with a space between them; empty or blank shows the name alone; spaces around the text and control characters in it are dropped; `theme.glyphs` doesn't change it | `src/app/pane.rs` |
| `preview.position` | `"auto"` | where [a page](behaviour.md#the-page) goes in a pane of 100 columns or more: `auto` and `beside` (beside the tree), `below` (under it); a narrower pane gives the page all its room, so the key does nothing there | `src/preview.rs` |
| `preview.diff_groups` | `"off"` | `off` (a folder's diff lists its files in path order), `kind` ([tests, builds and generated files](behaviour.md#the-diff-and-the-file) come after the rest) | `src/git_diff.rs` |
| `review.header` | `""` | text that goes above the comments a [review](behaviour.md#handing-the-comments-over) hands to the agent, with a blank line between, such as `"Fix these, then run the tests."`; a blank one adds nothing | `src/review.rs` |
| `review.footer` | `""` | the same, below the comments | `src/review.rs` |
| `editor.command` | `$EDITOR`, or else `"nvim"` | a program's name or path, never blank, passed as one argument and never split, so put its arguments in a wrapper script; `$EDITOR`, as it was when the companion started, can hold arguments, such as `emacs -nw`; either runs as `<command> [+<line>] <file>` in a pane that floats over the Rex window, started in the tree's root; the program must run in a terminal and take a line as `+12`; Rex starts it with your login shell's environment, so it must be on that `PATH` | `src/launch.rs` |

`theme.glyphs = "nerd"`, the default, checks nothing about your terminal. If icons show as
boxes or blanks, it has no Nerd Font: set `"plain"`. On a terminal without UTF-8, or where
`TERM` is `dumb` or `linux`, set `"text"`, or `"auto"` to have the companion pick `text`
there. `auto` can't detect a missing Nerd Font either.

## Palette overrides

The companion draws in your terminal's 16 ANSI colours, the slots numbered 0 to 15, so it
follows your terminal's theme. `[theme.palette]` replaces any of them inside the companion
and leaves the terminal itself alone:

```toml
[theme.palette]
cyan = "#8be9fd"
```

A value is `#` and six hex digits, in either case. An override applies everywhere the
companion draws that colour. The [shimmer](behaviour.md#shimmer) and the backgrounds it
lights are mixed from the colours of the calls they stand for.

| Key | ANSI slot | What the companion draws in it |
| --- | --- | --- |
| `black` | 0 | nothing of its own |
| `red` | 1 | deleted files and lines, denied calls, errors, conflicts, broken links, and the footer's messages about what a key could not do |
| `green` | 2 | files the agent created, the icons of shell scripts, added lines, and in a diff that lists files, the letter of an added or untracked one; the names of functions in code |
| `yellow` | 3 | files the agent edited, the icons of JavaScript, JSON and licence files, warnings, and in a diff that lists files, the letter of a modified or renamed one; strings in code |
| `blue` | 4 | folders, read files, and the icons of Markdown, TypeScript, Python and Docker files; numbers, constants and headings in code |
| `magenta` | 5 | the icons of Rust files, `Cargo.toml` and `Cargo.lock`, images, and the instruction files an agent loads, such as `AGENTS.md`; keywords in code |
| `cyan` | 6 | the icons of other TOML files, of YAML, Go and TSX files, and of symlinks, and the accent: running calls, the corner's icon while the agent works, [the keys on screen](behaviour.md#the-keys-on-screen) and on the keys sheet, the line beside a peek, the file the corner points at, and the active region's border; types in code |
| `white` | 7 | nothing of its own |
| `bright_black` | 8 | comments in code, and muted text when your terminal doesn't report its colours |
| `bright_red` | 9 | nothing of its own |
| `bright_green` | 10 | nothing of its own |
| `bright_yellow` | 11 | nothing of its own |
| `bright_blue` | 12 | nothing of its own |
| `bright_magenta` | 13 | nothing of its own |
| `bright_cyan` | 14 | nothing of its own |
| `bright_white` | 15 | nothing of its own |

Your [tool signs](#tool-signs) can use any of the 16.

- Syntax highlighting uses these colours too, so it follows your overrides.
- You can't override the default text and background colours. The companion's greys are
  steps between the two: counts, ages, ignored files, files deleted in an earlier turn,
  the old rows of moved files, and the header's and footer's quiet text. The text colour
  itself is for any other name, unless the agent changed the file in its latest turn. It
  is also for the committed and pushed badges, and for the icon of a file type the table
  doesn't name.
- The companion adjusts a colour's contrast only in the tree, in the code of a peek and a
  page, on the cursor row and on the control under the pointer, and only when your
  terminal reports its colours. Elsewhere, pick a colour that reads on your terminal's
  background.
- `NO_COLOR` turns overrides off, along with every other colour.

## Tool signs

`[theme.tools]` gives a tool [its sign](reference.md#the-tools), or replaces the one it
has:

```toml
[theme.tools]
make = { icon = "⚒", colour = "yellow" }
linear = { icon = "◆" }
```

- The key is the name of a program, of one of the agent's tools, or of an MCP server,
  whose tools all take the sign.
- `icon` is one character that is one cell wide. The companion doesn't start with a wider
  one.
- `colour` is optional, and one of the 16 names in
  [Palette overrides](#palette-overrides). In the feed and the corner, a call takes it
  while it runs, and once it ends unless it left a badge. Without it, a running call is
  cyan. On a file's row, the colour of the badge the call leaves comes first.
- Your signs show with every value of `theme.glyphs`.

## Remapping keys

Each entry under `[keymap]` lists the keys of one action. [Reference](reference.md#keys)
says what every action does.

```toml
[keymap]
down = ["j", "<Down>"]
```

An entry replaces that action's default keys rather than adding to them, so `quit = ["x"]`
makes `x` the only quit key, and `quit = []` unbinds it.

The companion doesn't start when two actions would share a key, or when one's keys start
another's, such as `g` and `gg`. The error names both actions and the change that fixes
it: give your action another key, or unbind the other one with `[]`.

Bind `search_regex` and `search_folder` to a single key each. They work while you type a
query, where a longer sequence never fires, and a printable key could no longer be typed.

### Key notation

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
  leaving the feed. Elsewhere the other action's keys work as usual. The same goes for the
  actions that work only in a [review](reference.md#review), from `suggest` to
  `copy_comments` in the defaults above. While a review is open, they take their sequences
  and the other action's keys don't fire. So `d` deletes a comment there, and switches a
  page's view elsewhere.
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

## Activity kinds

`[activity] kinds` lists the kinds of call the feed and the tree show. Every kind shows by
default. To follow only what the agent changes, list `write` alone:

```toml
[activity]
kinds = ["write"]
```

| Kind | Calls | Badges |
| --- | --- | --- |
| `read` | reading a file, with the agent's read tool or a shell command | read |
| `write` | edits, writes and patches, and shell commands that change or commit a file | edited, created, deleted, committed, pushed |
| `search` | searches of names or contents with the agent's own search tools | none |
| `shell` | shell commands that don't run `git` or `gh` | none |
| `git` | shell commands that run `git` or `gh` | committed, pushed |
| `other` | every other tool, such as a subagent, a to-do list or an MCP tool | none |

- Every shell command shows under `shell` or `git`, from its start. Some show under a
  second kind as well:
  - One that reads a file, such as `cat`, shows under `read` from its start.
  - One that edits a file in place, such as `sed -i`, or deletes one, such as `rm`, shows
    under `write` from its start.
  - Any other that changes or commits a file shows under `write` once it ends.
- A shell search, such as `rg`, shows only under `shell` or `git`. A shell command that
  fails shows under `read` or `write` only while it runs, and then only under `shell` or
  `git`.
- An unlisted call has no feed line, badge, ghost row, light or sign, and opens no folder.
  A ghost row is the row a deleted or moved file keeps in the tree.
- A file shows only the signs of the listed kinds, so with `["read"]` a file read and then
  edited shows the eye alone.
- The header, the footer's `N outside`, `go` and following the agent's directory ignore
  this setting.

When the feed has calls but none of a listed kind, it reads `Only other kinds, hidden`.

## Plugin options

OpenCode's reporter plugin and the Claude Code plugin take options, in each agent's own
config rather than in `config.toml`. Both take the same three, and an invalid value falls
back to its default.

| Option | Default | Values | What it does |
| --- | --- | --- | --- |
| `autoOpen` | `false` | `true`, `false` | opens the companion once, unfocused, when an OpenCode TUI or an interactive Claude Code starts (not in `claude -p` runs, where `/filetree` still works) |
| `ratio` | `35` | a whole number from 1 to 99 | sets the companion's share of the agent's pane, in percent of its width |
| `command` | `agent-filetree` | an absolute path, or a name on the `PATH` the agent starts with | names the companion program to run; the Claude Code plugin's [hooks](install.md#the-claude-code-plugin) run it too, so the tree misses Claude Code's calls when the program can't run |

`agent-filetree setup` asks whether to turn on `autoOpen` when it first adds either
plugin. When it moves one to another version, it keeps the options you already set.

- **Claude Code** asks for them when you install its plugin, and lists them in `/config`.

- **OpenCode** reads the reporter's from its entry in `cli.json`, which you write as an
  object:

  ```json
  {
    "plugins": [
      {
        "package": "github:macintacos/agent-filetree#v<version>::path:plugins/opencode/reporter",
        "options": { "autoOpen": true }
      }
    ]
  }
  ```

  [The plugins](install.md#the-plugins-and-registering-them-by-hand) says where that file
  is, and which `<version>` to write.
