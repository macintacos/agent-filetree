# Parity checklist

What agent-filetree's companion keeps of claude-code-filetree's behaviour, one row per
feature and setting. The rows and companion cells were seeded from the parity checklist in
the epic's research report, and this file is now the authoritative copy. The cells keep
the report's words, except F42's, which records the supported platforms, so a few name
mechanisms from its Bun and OpenTUI design, such as `<image>`, rather than the Rust
companion's.

Status values: **same** (behaviour unchanged), **adapted** (same outcome, different
mechanism), **degraded** (works with less), **dropped (no equivalent)**,
**dropped (obsolete)** (it existed only to work around Claude Code or its Desktop app),
and **new**.

**Owner** is the issue under [EXC-2448](https://linear.app/macintacos/issue/EXC-2448)
whose Parity section names the row. A child of the post-MVP parent
[EXC-2499](https://linear.app/macintacos/issue/EXC-2499) shows as `post-MVP (<issue>)`,
and a row that exists only to work around Claude Code shows as `dropped (obsolete)`. A row
two issues share names both. [EXC-2469](https://linear.app/macintacos/issue/EXC-2469)
decides every setting. F42 belongs to EXC-2450, which records the supported platforms.

Issues don't edit this file as they land, except that
[EXC-2469](https://linear.app/macintacos/issue/EXC-2469) fills the Settings table's
Decision column, since it decides every setting. Each issue names its rows in its PR body,
and [EXC-2497](https://linear.app/macintacos/issue/EXC-2497) ticks the Done column and
sets every row's final status in one pass.

## Supported platforms

macOS and Linux. Windows is out of scope (F42).

## Features

| Done | # | Feature | Companion: how / status | Owner |
| --- | --- | --- | --- | --- |
| [ ] | F1 | Tree with columns | Same view in own pane; root from reporter's `directory` / **adapted** | EXC-2472, EXC-2473 |
| [ ] | F2 | Background folder scans | **same** | EXC-2472, EXC-2460 |
| [ ] | F3 | Collapse all / expand all | Header button + own key / **same** | EXC-2472, EXC-2474 |
| [ ] | F4 | Symlink arrows | **same** | EXC-2472, EXC-2473 |
| [ ] | F5 | Brain icon | **adapted** | EXC-2473 |
| [ ] | F6 | Glyph sets | Own renderer / **adapted** | EXC-2473 |
| [ ] | F7 | Colours and accent | Terminal palette as today / **adapted** | EXC-2473 |
| [ ] | F8 | Live outside changes | **adapted** | EXC-2477 |
| [ ] | F9 | Name search | **same** | EXC-2483 |
| [ ] | F10 | Content search | **same** | EXC-2484 |
| [ ] | F11 | `z` jump | `client.session.move` / **adapted** | EXC-2485; post-MVP (EXC-2503) |
| [ ] | F12 | Git status and branch row | **same** | EXC-2476 |
| [ ] | F13 | Git/GitHub status line | Same over SSE / **adapted** | EXC-2481, EXC-2460 |
| [ ] | F14 | Activity shimmer | SSE, filtered to session family / **adapted** | EXC-2479 |
| [ ] | F15 | Auto-collapse | **same** | EXC-2479 |
| [ ] | F16 | Clawd button | **dropped (obsolete)** | dropped (obsolete) |
| [ ] | F17 | `file:line` links under replies | **dropped (no equivalent)** | post-MVP (EXC-2507) |
| [ ] | F18 | Follow work | Same via client / **adapted** | post-MVP (EXC-2503) |
| [ ] | F19 | Selection as context | Same via client / **adapted** | EXC-2492 |
| [ ] | F20 | `@path` reveal | Same from SSE / **adapted** | post-MVP (EXC-2507) |
| [ ] | F21 | Mouse selection | **adapted** | EXC-2475 |
| [ ] | F22 | Keyboard marking | Own key handling / **same** | EXC-2475 |
| [ ] | F23 | Clearing marks | **same** | EXC-2475 |
| [ ] | F24 | Shading and cursor mark | Same | EXC-2475 |
| [ ] | F25 | Copy paths | **adapted** | EXC-2475 |
| [ ] | F26 | Code and Markdown preview | **adapted** | EXC-2487 |
| [ ] | F27 | Image, video, PDF, Word preview | `<image>` in own pane / **adapted** | EXC-2489 |
| [ ] | F28 | Treemap | **adapted** | post-MVP (EXC-2502) |
| [ ] | F29 | Diff | **adapted** | EXC-2488 |
| [ ] | F30 | Open files, `t` shell | **same** | EXC-2493 |
| [ ] | F31 | Quick Look | **same** | EXC-2493 |
| [ ] | F32 | Guards | Same server part; RPC from client / **adapted** | EXC-2465, EXC-2491 |
| [ ] | F33 | Outside-repo writes | Own footer badge; toast via reporter / **adapted** | post-MVP (EXC-2506) |
| [ ] | F34 | Vim keys and sorting | Own handler / **adapted** | EXC-2474 |
| [ ] | F35 | `?` overlay | **same** | EXC-2474 |
| [ ] | F36 | alt+l / alt+h, `/filetree keys` | Multiplexer focus, or `rex block focus` via reporter / **adapted** | EXC-2464 |
| [ ] | F37 | `/filetree` commands | Reporter slash command spawns and closes the split / **adapted** | EXC-2464 |
| [ ] | F38 | Placement and width | Own split, any ratio / **same**; check **dropped (obsolete)** | EXC-2464 |
| [ ] | F39 | Desktop-app rendering | **dropped (obsolete)** | dropped (obsolete) |
| [ ] | F40 | VS16 emoji narrowing | **dropped (obsolete)** | dropped (obsolete) |
| [ ] | F41 | Transparent-background version toast | **dropped (obsolete)** | dropped (obsolete) |
| [ ] | F42 | Platforms | Needs Rex, tmux or herdr; macOS and Linux only, Windows out of scope / **degraded** | EXC-2450 |
| [ ] | N1 | Sidebar summary | n/a | post-MVP (EXC-2507) |
| [ ] | N2 | Palette entries | n/a | EXC-2464 |
| [ ] | N3 | References list | Same from SSE / **new** | post-MVP (EXC-2507) |
| [ ] | N4 | Multi-file `patch` | **new** | EXC-2459 |
| [ ] | N5 | Follow any session | Can follow a session open in another TUI / **new** | EXC-2468 |
| [ ] | N6 | Rex targets | **new** | EXC-2493 |

## Settings

In the report's design, the reporter passes the plugin's `ctx.options` to the companion at
spawn, and header-button choices persist in a state file. The Decision column says whether
the companion keeps, adapts, drops or defers each setting, and where a kept one lives in
[config.md](config.md). The status column keeps the report's words; the Decision column
records what this project chose, and EXC-2497 reconciles the two.

| Done | # | Setting | Values (default first) | Companion: how / status | Decision | Owner |
| --- | --- | --- | --- | --- | --- | --- |
| [ ] | 1 | activity | reads and writes, writes, reads, none | **same** | **deferred**: every activity kind shows in the MVP; a per-kind filter waits for post-MVP | EXC-2469 |
| [ ] | 2 | shimmer | on, off | **same** | **kept**: `[shimmer] enabled`, read by EXC-2479 | EXC-2469 |
| [ ] | 3 | hidden | show, hide (eye button) | Button → state file / **same** | **deferred**: no MVP issue hides dotfiles; post-MVP | EXC-2469 |
| [ ] | 4 | glyphs | auto, nerd, plain, text | **adapted** | **kept**: `[theme] glyphs`, read by EXC-2473 | EXC-2469 |
| [ ] | 5 | follow | on, off | **same** | **dropped**: following is the companion's job, and EXC-2479 pauses it while the user moves the cursor | EXC-2469 |
| [ ] | 6 | jump | tree and Claude, tree | **adapted** | **deferred**: comes with F11's session move, post-MVP (EXC-2503) | EXC-2469 |
| [ ] | 7 | copy | relative, absolute | **same** | **dropped**: `y` copies the relative path and `Y` the absolute one (EXC-2475) | EXC-2469 |
| [ ] | 8 | work | on, off | **adapted** | **deferred**: Follow work is F18, post-MVP (EXC-2503) | EXC-2469 |
| [ ] | 9 | start | on, off | Reporter spawns the split on session route / **adapted** | **adapted**: the reporter's `autoOpen` plugin option (EXC-2464) | EXC-2469 |
| [ ] | 10 | focus | on, off | `rex split --focus` / tmux `-d` / **adapted** | **dropped**: EXC-2464 always opens the split unfocused, and F36's keys move focus | EXC-2469 |
| [ ] | 11 | column | date, age, size, loc, files (button) | **same** | **adapted**: `[tree] columns` picks which of size, lines, modified and git show (EXC-2473); there is no files column | EXC-2469 |
| [ ] | 12 | dates | year-month-day, day-month, month-day | **same** | **dropped**: the modified column and the feed show ages, not dates (EXC-2473, EXC-2481) | EXC-2469 |
| [ ] | 13 | clock | 24h, 12h | **same** | **dropped**: with no dates shown there is no clock to format | EXC-2469 |
| [ ] | 14 | long | 500, a count, off | **same** | **deferred**: no MVP issue flags long files; post-MVP | EXC-2469 |
| [ ] | 15 | remote | off, on | **same** | **deferred**: EXC-2476's branch row shows ahead/behind; naming the upstream waits for post-MVP | EXC-2469 |
| [ ] | 16 | hints | on, off | **same** | **deferred**: the footer always shows its key hints; turning them off waits for post-MVP | EXC-2469 |
| [ ] | 17 | collapse | off, on (button) | **same** | **kept**: `[auto_collapse] enabled` and `delay_seconds`, read by EXC-2479 | EXC-2469 |
| [ ] | 18 | headers | on, off | **same** | **dropped**: the `o` keys sort the tree (EXC-2474), so the columns carry no sortable headers | EXC-2469 |
| [ ] | 19 | spacing | on, off | **adapted** | **deferred**: no MVP issue covers search spacing; post-MVP | EXC-2469 |
| [ ] | 20 | shortcuts | auto, always, off | **same** | **dropped**: `?` always opens the key overlay (EXC-2474), so there is nothing to switch | EXC-2469 |
| [ ] | 21 | open | empty, editor, preview, command with `{path}` `{dir}` | **same** | **dropped**: Enter opens the preview (EXC-2474) and the editor key runs `[editor] command` (EXC-2493), one key each | EXC-2469 |
| [ ] | 22 | binaries | Open with, default app | **same** | **dropped**: EXC-2493's default-app key opens any file, binaries included | EXC-2469 |
| [ ] | 23 | edit | empty, command with `{path}` `{line}` | **same** | **adapted**: `[editor] command`, run by EXC-2493 as `<command> +<line> <file>` instead of a `{path}`/`{line}` template | EXC-2469 |
| [ ] | 24 | diff | empty, command | **same** | **deferred**: EXC-2488 leaves an external diff tool for post-MVP | EXC-2469 |
| [ ] | 25 | groups | folder, kind, off | **same** | **deferred**: EXC-2488 groups a folder's diff by file; other groupings wait for post-MVP | EXC-2469 |
| [ ] | 26 | target | auto, right, below, tab, workspace | **adapted** | **deferred**: EXC-2493 always opens a Rex split below; other targets wait for post-MVP | EXC-2469 |
| [ ] | 27 | ignore | names | **same** | **deferred**: the tree dims git-ignored files; hiding extra names waits for post-MVP | EXC-2469 |
| [ ] | 28 | split | bottom, top | **same** | **adapted**: `[preview] position` is `auto`, `below` or `beside` (EXC-2487) | EXC-2469 |
| [ ] | 29 | treemap | auto, image, cells, off | **adapted** | **deferred**: the treemap is F28, post-MVP (EXC-2502) | EXC-2469 |
| [ ] | 30 | transparent | off, on | Renderer without background fill / **adapted** | **dropped**: the companion never fills the background (EXC-2473), so the terminal's shows through | EXC-2469 |
| [ ] | 31 | palette | `key=#hex` pairs | Terminal palette, overrides on top / **adapted** | **deferred**: EXC-2473 uses the terminal palette plus one accent; overrides wait for post-MVP | EXC-2469 |
