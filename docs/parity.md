# Parity checklist

What agent-filetree's companion keeps of claude-code-filetree's behaviour, one row per
feature and setting. The rows and companion cells were seeded from the parity checklist in
the epic's research report, and this file is now the authoritative copy. The cells keep
the report's words, except F42's, which records the supported platforms, so a few name
mechanisms from its Bun and OpenTUI design, such as `<image>`, rather than the Rust
companion's.

Status values in the companion cells, in the report's words: **same** (behaviour
unchanged), **adapted** (same outcome, different mechanism), **degraded** (works with
less), **dropped (no equivalent)**, **dropped (obsolete)** (it existed only to work around
Claude Code or its Desktop app), and **new**.

The **Final** column is the row's status now: **done** (shipped as the row describes),
**adapted** (shipped in a different form or in part; a note after the word says how where
the companion cell doesn't), **dropped** (not built or since removed, and not planned), or
**deferred** (not built yet; the Owner cell links the issue that will build it). Every
deferred row, and every row adapted in part whose rest is deferred, links its post-MVP
issue in the Owner cell.

**Owner** is the issue under [EXC-2448](https://linear.app/macintacos/issue/EXC-2448)
whose Parity section names the row, or the post-MVP issue that shipped it. A child of the
post-MVP parent [EXC-2499](https://linear.app/macintacos/issue/EXC-2499) shows as
`post-MVP (<issue>)`, linked, and a row that exists only to work around Claude Code shows
as `dropped (obsolete)`. A row two issues share names both.
[EXC-2469](https://linear.app/macintacos/issue/EXC-2469) decides every setting. F42
belongs to EXC-2450, which records the supported platforms. A row the narrow-pane overhaul
changed, which had no issue, links its [design decisions](../design/decisions.md).

A PR that ships a deferred row, or changes what a row does, updates that row's Final and
Owner cells, and for a setting its Decision cell, and names the row in its body.

## Supported platforms

macOS and Linux, with OpenCode in a Rex pane. Windows is out of scope, and tmux and herdr
support is post-MVP ([EXC-2501](https://linear.app/macintacos/issue/EXC-2501)) (F42).

## Features

| Final | # | Feature | Companion: how / status | Owner |
| --- | --- | --- | --- | --- |
| **adapted**: line counts end each changed row, and size, lines and age start hidden | F1 | Tree with columns | Same view in own pane; root from reporter's `directory`, then follows the agent's, with the root's path in the project under the header / **adapted** | EXC-2472, EXC-2473, [EXC-2840](https://linear.app/macintacos/issue/EXC-2840), [2026-12-23 overhaul, 2026-12-25 path](../design/decisions.md) |
| **done** | F2 | Background folder scans | **same** | EXC-2472, EXC-2460 |
| **done** | F3 | Collapse all / expand all | Header button + own key / **same** | EXC-2472, EXC-2474, [EXC-2622](https://linear.app/macintacos/issue/EXC-2622) |
| **done** | F4 | Symlink arrows | **same** | EXC-2472, EXC-2473 |
| **adapted** | F5 | Brain icon | **adapted** | EXC-2473 |
| **adapted** | F6 | Glyph sets | Own renderer / **adapted** | EXC-2473 |
| **adapted** | F7 | Colours and accent | Terminal palette as today / **adapted** | EXC-2473, [EXC-2614](https://linear.app/macintacos/issue/EXC-2614); post-MVP ([EXC-2604](https://linear.app/macintacos/issue/EXC-2604)) |
| **adapted** | F8 | Live outside changes | **adapted** | EXC-2477 |
| **done** | F9 | Name search | **same** | EXC-2483 |
| **adapted**: a palette whose hits fill in while the search runs | F10 | Content search | **same** | EXC-2484, [EXC-2621](https://linear.app/macintacos/issue/EXC-2621) |
| **adapted**: the tree jumps, from a palette that filters; the agent's move is post-MVP | F11 | `z` jump | `client.session.move` / **adapted** | EXC-2485, [EXC-2621](https://linear.app/macintacos/issue/EXC-2621); post-MVP ([EXC-2503](https://linear.app/macintacos/issue/EXC-2503)) |
| **adapted**: the header shows the branch and the number of changed entries, and the pointer on it adds the last git call | F12 | Git status and branch row | **same** | EXC-2476, [EXC-2613](https://linear.app/macintacos/issue/EXC-2613), [2026-12-23 overhaul](../design/decisions.md) |
| **adapted**: the agent's last git call shows under the header while the pointer is on it, with no line of its own | F13 | Git/GitHub status line | Same over SSE / **adapted** | EXC-2481, EXC-2460, [EXC-2613](https://linear.app/macintacos/issue/EXC-2613), [2026-12-23 overhaul](../design/decisions.md) |
| **adapted**: the files a shell command or an unknown tool names, or a running command changes on disk, light too; a name glows for eight seconds after its call; a new, deleted, moved or edited file's row moves; gitignored files stay dark unless `zg` or `[activity] gitignored` lights them | F14 | Activity shimmer | SSE, filtered to session family / **adapted** | EXC-2479, [EXC-2608](https://linear.app/macintacos/issue/EXC-2608), [EXC-2609](https://linear.app/macintacos/issue/EXC-2609), [EXC-2610](https://linear.app/macintacos/issue/EXC-2610), [EXC-2875](https://linear.app/macintacos/issue/EXC-2875) |
| **done** | F15 | Auto-collapse | **same** | EXC-2479, EXC-2607 |
| **dropped** | F16 | Clawd button | **dropped (obsolete)** | dropped (obsolete) |
| **adapted** | F17 | `file:line` links under replies | The list in N3, in place of links under each reply / **adapted** | [EXC-2507](https://linear.app/macintacos/issue/EXC-2507) |
| **deferred** | F18 | Follow work | Same via client / **adapted** | post-MVP ([EXC-2503](https://linear.app/macintacos/issue/EXC-2503)) |
| **adapted** | F19 | Selection as context | OpenCode's instructions entry; Claude Code's context file and mod section / **adapted** | EXC-2492, EXC-2586 |
| **adapted** | F20 | `@path` reveal | Same from SSE, or Claude Code's prompt hook; skipped while the companion is in use / **adapted** | [EXC-2507](https://linear.app/macintacos/issue/EXC-2507) |
| **adapted**: rows, the header's toggles, the corner, feed lines, a peek, a page and every list take clicks and light under the pointer; a drag marks rows, a right-click, or a click on a row's `⋮`, opens its menu; a click on a file's `⤢` expands it to the whole window, and one on `⤡` puts the panes back; a click on a key named on screen runs it; Neovim in a look takes the mouse itself; and the wheel scrolls. In Rex on an iPhone or an iPad, the header's toggles are buttons that stay in view, a tap close to a small control presses it, a swipe moves only what it started on: the cursor of the tree or of a row's menu, or a page, the feed or a list, a tap anywhere on the tree acts on the row under that cursor, a tap anywhere while the menu is open runs its item, and a double tap opens or closes the menu; a mouse on an iPad does what it does on a computer, except that nothing lights until a click or a turn of the wheel | F21 | Mouse selection | **adapted** | EXC-2475, [EXC-2622](https://linear.app/macintacos/issue/EXC-2622), [EXC-2624](https://linear.app/macintacos/issue/EXC-2624), [2026-12-23 overhaul](../design/decisions.md) |
| **done** | F22 | Keyboard marking | Own key handling / **same** | EXC-2475 |
| **done** | F23 | Clearing marks | **same** | EXC-2475 |
| **adapted** | F24 | Shading and cursor mark | Cursor row bold on a soft band from the terminal's own colours, read again each time the pane gains focus and every 5 s while it is out of focus, or in reverse video when it doesn't report them / **adapted** | EXC-2475, [EXC-2623](https://linear.app/macintacos/issue/EXC-2623), [EXC-2625](https://linear.app/macintacos/issue/EXC-2625), [2026-12-23 overhaul](../design/decisions.md) |
| **adapted** | F25 | Copy paths | **adapted** | EXC-2475 |
| **adapted**: `l` opens a peek under the file's row, then a page over the pane, or beside the tree from 100 columns; across the window, the user's own Neovim shows the file in place of the page | F26 | Code and Markdown preview | **adapted** | EXC-2487, [2026-12-23 overhaul](../design/decisions.md) |
| **adapted**: PNG and JPEG only | F27 | Image, video, PDF, Word preview | `<image>` in own pane / **adapted** | EXC-2489, [2026-12-23 overhaul](../design/decisions.md); post-MVP ([EXC-2522](https://linear.app/macintacos/issue/EXC-2522)) |
| **deferred** | F28 | Treemap | **adapted** | post-MVP ([EXC-2502](https://linear.app/macintacos/issue/EXC-2502)) |
| **adapted**: the companion draws a diff that fits under 60 columns, and the user's git pager a wider one | F29 | Diff | **adapted** | EXC-2488, [EXC-2617](https://linear.app/macintacos/issue/EXC-2617), [2026-12-23 overhaul](../design/decisions.md); post-MVP ([EXC-2504](https://linear.app/macintacos/issue/EXC-2504)) |
| **done** | F30 | Open files, `t` shell | **same** | EXC-2493 |
| **done** | F31 | Quick Look | On `gq` / **same** | EXC-2493, [2026-12-23 overhaul](../design/decisions.md) |
| **dropped**: shipped in 0.0.1, then removed, because Claude Code had to wait for a hook before each tool call | F32 | Guards | Same server part; RPC from client / **adapted** | EXC-2465, EXC-2491; post-MVP ([EXC-2585](https://linear.app/macintacos/issue/EXC-2585)); [EXC-2890](https://linear.app/macintacos/issue/EXC-2890) |
| **adapted** | F33 | Outside-repo writes | Footer count, a glyph on the feed line, `O` to hide the edits and `go` to list the files; a footer notice in place of the toast / **adapted** | [EXC-2506](https://linear.app/macintacos/issue/EXC-2506) |
| **adapted** | F34 | Vim keys and sorting | Own handler / **adapted** | EXC-2474 |
| **adapted**: a sheet of grouped keys that filters them and runs the one pressed | F35 | `?` overlay | **same** | EXC-2474, [EXC-2620](https://linear.app/macintacos/issue/EXC-2620), [2026-12-23 overhaul](../design/decisions.md) |
| **adapted**: Rex's pane-focus keys | F36 | alt+l / alt+h, `/filetree keys` | Multiplexer focus, or `rex block focus` via reporter / **adapted** | EXC-2464 |
| **adapted** | F37 | `/filetree` commands | Reporter slash command spawns or focuses the split; the companion's `quit` closes it and focuses the OpenCode pane / **adapted** | EXC-2464, EXC-2531; post-MVP ([EXC-2587](https://linear.app/macintacos/issue/EXC-2587)) |
| **done** | F38 | Placement and width | Own split, any ratio / **same**; check **dropped (obsolete)** | EXC-2464 |
| **dropped** | F39 | Desktop-app rendering | **dropped (obsolete)** | dropped (obsolete) |
| **dropped** | F40 | VS16 emoji narrowing | **dropped (obsolete)** | dropped (obsolete) |
| **dropped** | F41 | Transparent-background version toast | **dropped (obsolete)** | dropped (obsolete) |
| **adapted**: Rex only | F42 | Platforms | Needs Rex; tmux and herdr are post-MVP; macOS and Linux only, Windows out of scope / **degraded** | EXC-2450; post-MVP ([EXC-2501](https://linear.app/macintacos/issue/EXC-2501)) |
| **done** | N1 | Sidebar summary | The reporter shows `N files touched` in OpenCode's sidebar, counted over the session family; OpenCode only / **new** | [EXC-2507](https://linear.app/macintacos/issue/EXC-2507) |
| **done** | N2 | Palette entries | n/a | EXC-2464 |
| **done** | N3 | References list | `gr` lists each `file:line` the replies named, from SSE and the Backfill, or from Claude Code's `Stop` hook, which gives each turn's final message only / **new** | [EXC-2507](https://linear.app/macintacos/issue/EXC-2507) |
| **done** | N4 | Multi-file `patch` | **new** | EXC-2459 |
| **done** | N5 | Follow any session | Can follow a session open in another TUI / **new** | EXC-2468 |
| **done** | N6 | Rex targets | **new** | EXC-2493 |
| **done** | N7 | Add a path to the prompt | `@` pastes it into the agent's pane through `rex send` / **new** | [EXC-2505](https://linear.app/macintacos/issue/EXC-2505) |
| **done** | N8 | A file across the window | `<Space>` zooms the companion's pane in Rex and shows the file beside the tree, in the user's own Neovim when that is their editor, with the agent's status and the keys under it; `ga` goes to the agent's pane / **new** | [2026-12-23 overhaul](../design/decisions.md), [2026-12-29 picks](../design/decisions.md) |
| **done** | N9 | The agent's state in the corner | The footer's corner names a running command or a failure, says how many files a turn changed, and opens the activity / **new** | [2026-12-23 overhaul](../design/decisions.md) |
| **done** | N10 | Keys named on screen | A row above the footer, a peek's last row and the line under a look name the keys that help there, and a click runs one / **new** | [2026-12-29 picks](../design/decisions.md) |
| **done** | N11 | Only the touched files | `T`, or the switch under the header, cuts the tree to the files the agent touched / **new** | [2026-12-29 picks](../design/decisions.md) |

## Settings

In the report's design, the reporter passes the plugin's `ctx.options` to the companion at
spawn, and header-button choices persist in a state file. The Decision column says whether
the companion keeps, adapts, drops or defers each setting, and where a kept one lives in
[config.md](config.md). The status column keeps the report's words, and the Decision
column records what this project chose and why. The Final column uses the Features table's
values, so a **kept** decision is **done**.

| Final | # | Setting | Values (default first) | Companion: how / status | Decision | Owner |
| --- | --- | --- | --- | --- | --- | --- |
| **adapted** | 1 | activity | reads and writes, writes, reads, none | **same** | **adapted**: `[activity] kinds` lists which of six kinds of call the feed and the tree show, every one by default. The original's four values are `["read", "write"]`, `["write"]`, `["read"]` and `[]` | EXC-2469, [EXC-2518](https://linear.app/macintacos/issue/EXC-2518) |
| **done** | 2 | shimmer | on, off | **same** | **kept**: `[shimmer] enabled`, read by EXC-2479 | EXC-2469 |
| **adapted** | 3 | hidden | show, hide (eye button) | Button → state file / **same** | **adapted**: `[tree] show_dotfiles` sets whether dotfiles start shown, and `H` shows or hides them until the companion quits. There is no header button and no state file | EXC-2469, [EXC-2518](https://linear.app/macintacos/issue/EXC-2518) |
| **adapted** | 4 | glyphs | auto, nerd, plain, text | **adapted** | **adapted**: `[theme] glyphs` picks the set. The default is `nerd`, not `auto`, and `auto` detects the set from `TERM` and the locale | EXC-2469, [EXC-2517](https://linear.app/macintacos/issue/EXC-2517) |
| **dropped** | 5 | follow | on, off | **same** | **dropped**: the tree always opens to the agent's files and never moves the cursor. `f` goes to the agent's file | EXC-2469, [2026-12-28, the selection](../design/decisions.md) |
| **deferred** | 6 | jump | tree and Claude, tree | **adapted** | **deferred**: comes with F11's session move, post-MVP ([EXC-2503](https://linear.app/macintacos/issue/EXC-2503)) | EXC-2469; post-MVP ([EXC-2503](https://linear.app/macintacos/issue/EXC-2503)) |
| **dropped** | 7 | copy | relative, absolute | **same** | **dropped**: `y` copies the relative path and `Y` the absolute one (EXC-2475) | EXC-2469 |
| **deferred** | 8 | work | on, off | **adapted** | **deferred**: Follow work is F18, post-MVP ([EXC-2503](https://linear.app/macintacos/issue/EXC-2503)) | EXC-2469; post-MVP ([EXC-2503](https://linear.app/macintacos/issue/EXC-2503)) |
| **adapted** | 9 | start | on, off | Reporter spawns the split on session route / **adapted** | **adapted**: the `autoOpen` option of the reporter (EXC-2464) and of the Claude Code plugin (EXC-2587) | EXC-2469; post-MVP ([EXC-2587](https://linear.app/macintacos/issue/EXC-2587)) |
| **dropped** | 10 | focus | on, off | `rex split --focus` / tmux `-d` / **adapted** | **dropped**: no setting; the toggle opens the split focused and `autoOpen` opens it unfocused (EXC-2531), and F36's keys move focus | EXC-2469, EXC-2531 |
| **adapted**: `[tree] columns` picks the columns, and `I` shows or hides size, lines and modified among them | 11 | column | date, age, size, loc, files (button) | **same** | **adapted**: `[tree] columns` picks among size, lines, modified and git, and `I` shows or hides the size, lines and modified columns it allows, which start hidden. There is no files column | EXC-2469, [EXC-2622](https://linear.app/macintacos/issue/EXC-2622), [EXC-2517](https://linear.app/macintacos/issue/EXC-2517) |
| **dropped** | 12 | dates | year-month-day, day-month, month-day | **same** | **dropped**: the modified column and the feed show ages, not dates (EXC-2473, EXC-2481); a call's page adds its start time, with no date ([EXC-2616](https://linear.app/macintacos/issue/EXC-2616)) | EXC-2469, [EXC-2616](https://linear.app/macintacos/issue/EXC-2616) |
| **dropped** | 13 | clock | 24h, 12h | **same** | **dropped**: no setting; the one clock shown, the start time on a call's page, is always 24-hour ([EXC-2616](https://linear.app/macintacos/issue/EXC-2616)) | EXC-2469, [EXC-2616](https://linear.app/macintacos/issue/EXC-2616) |
| **done** | 14 | long | 500, a count, off | **same** | **kept**: `[tree] long_file_lines`, a count (`500` by default) or `"off"`, shows the line count of a file over it in bold in the Lines column | EXC-2469, [EXC-2519](https://linear.app/macintacos/issue/EXC-2519) |
| **done** | 15 | remote | off, on | **same** | **kept**: `[branch_row] upstream` names the upstream under the header while the pointer is on it; off by default | EXC-2469, [EXC-2519](https://linear.app/macintacos/issue/EXC-2519) |
| **adapted** | 16 | hints | on, off | **same** | **adapted**: `[footer] key_hint` turns off the keys named on screen: `?` in the footer, the row above it, a peek's last row and the key of the switch under the header | EXC-2469, [EXC-2613](https://linear.app/macintacos/issue/EXC-2613), [EXC-2620](https://linear.app/macintacos/issue/EXC-2620), [EXC-2519](https://linear.app/macintacos/issue/EXC-2519) |
| **done** | 17 | collapse | off, on (button) | **same** | **kept**: `[auto_collapse] enabled` and `delay_seconds`, read by EXC-2479 | EXC-2469 |
| **dropped** | 18 | headers | on, off | **same** | **dropped**: the `o` keys sort the tree (EXC-2474), so the columns carry no sortable headers | EXC-2469 |
| **adapted** | 19 | spacing | on, off | **adapted** | **adapted**: `[palette] spacing` draws a blank row above and below a palette's filter line; off by default. The `/` prompt is in the footer and takes none | EXC-2469, [EXC-2519](https://linear.app/macintacos/issue/EXC-2519) |
| **dropped** | 20 | shortcuts | auto, always, off | **same** | **dropped**: `?` always opens the keys sheet, and `[footer] key_hint`, setting 16, covers the keys named on screen | EXC-2469, [EXC-2620](https://linear.app/macintacos/issue/EXC-2620) |
| **dropped** | 21 | open | empty, editor, preview, command with `{path}` `{dir}` | **same** | **dropped**: Enter opens the file's page (EXC-2474) and the editor key runs `[editor] command` (EXC-2493), one key each | EXC-2469 |
| **dropped** | 22 | binaries | Open with, default app | **same** | **dropped**: EXC-2493's default-app key opens any file, binaries included | EXC-2469 |
| **adapted** | 23 | edit | empty, command with `{path}` `{line}` | **same** | **adapted**: `[editor] command`, run by EXC-2493 as `<command> +<line> <file>` instead of a `{path}`/`{line}` template; while it is `nvim`, a look shows files in it too | EXC-2469, [2026-12-29 picks](../design/decisions.md) |
| **adapted** | 24 | diff | empty, command | **same** | **adapted**: from 60 columns the diff runs through the pager the user's git config names for `git diff`, such as delta, with no setting of its own | EXC-2469, [2026-12-23 overhaul](../design/decisions.md); post-MVP ([EXC-2504](https://linear.app/macintacos/issue/EXC-2504)) |
| **adapted** | 25 | groups | folder, kind, off | **same** | **adapted**: `[preview] diff_groups` is `off`, path order and the default, or `kind`, tests, builds and generated files after the rest; there is no `folder` value, since path order already keeps a folder's files together, and no group headings | EXC-2469, [EXC-2520](https://linear.app/macintacos/issue/EXC-2520) |
| **deferred** | 26 | target | auto, right, below, tab, workspace | **adapted** | **deferred**: `e` always opens the editor in a pane floating over the window, and `t` a shell in a split below; other targets wait for post-MVP | EXC-2469; post-MVP ([EXC-2521](https://linear.app/macintacos/issue/EXC-2521)) |
| **done** | 27 | ignore | names | **same** | **kept**: `[tree] ignore` lists exact names to hide at any depth, `.git` by default. The names git ignores are grey and slanted | EXC-2469, [EXC-2518](https://linear.app/macintacos/issue/EXC-2518), [EXC-2604](https://linear.app/macintacos/issue/EXC-2604) |
| **adapted** | 28 | split | bottom, top | **same** | **adapted**: `[preview] position` is `auto`, `below` or `beside`, and applies from 100 columns (EXC-2487) | EXC-2469, [2026-12-23 overhaul](../design/decisions.md) |
| **deferred** | 29 | treemap | auto, image, cells, off | **adapted** | **deferred**: the treemap is F28, post-MVP ([EXC-2502](https://linear.app/macintacos/issue/EXC-2502)) | EXC-2469; post-MVP ([EXC-2502](https://linear.app/macintacos/issue/EXC-2502)) |
| **dropped** | 30 | transparent | off, on | Renderer without background fill / **adapted** | **dropped**: the companion never fills the background (EXC-2473), so the terminal's shows through | EXC-2469 |
| **adapted** | 31 | palette | `key=#hex` pairs | Terminal palette, overrides on top / **adapted** | **adapted**: `[theme.palette]` overrides the terminal's palette by its 16 colour names | EXC-2469, [EXC-2517](https://linear.app/macintacos/issue/EXC-2517) |
