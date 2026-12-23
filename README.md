# agent-filetree

agent-filetree is a live file tree that sits in a Rex split beside your coding agent and
follows what it reads, edits and runs. It is for people who run OpenCode or Claude Code
inside Rex, the terminal multiplexer whose split it opens in. It follows OpenCode and
Claude Code sessions; Claude Code needs its plugin.

## What it does

- Follows the focused OpenCode or Claude Code session, and re-roots the tree when you
  switch sessions and when the agent moves to
  [another directory](docs/config.md#following-the-agents-directory).
- Runs a shimmer of light across the icon and name of each file or folder the agent is
  working on, until its call ends, and badges every file it touched. The badge takes the
  place of the file's icon: blue for read, yellow for edited, green for created and red
  for deleted. The name takes the colour too for a change made this turn. Everything the
  agent left alone stays grey, so colour in the tree means the agent's work.
- Keeps the tree's cursor on the file the agent is working on until you press a key, click
  or scroll. `f` gives it back to the agent, and so does moving to another pane.
- Shows what the agent is doing in the bottom right corner: a running command and its
  time, a denied edit, or a failed call. When its turn ends, how many files it changed,
  until your next key or click.
- Shows an activity feed of the agent's recent work when you press `A` or click that
  corner. Each line shows what a call did, to which file, and how long ago. A call that
  failed or was denied says so in red, and a running one counts its seconds. Each
  subagent's calls sit on a rail, in one to three lanes by the pane's width.
- Opens any call in the feed as a page: after `<C-w>j` moves the keys there, `<Space>`
  shows the call's commands, paths, commit, full failure reason, start time and duration.
  Below them is the current git diff of the call's first file or folder.
- Shows a glyph in the feed on the agent's edits outside the project, where `O` hides
  them, counts the files they wrote, and lists those files with `go`.
- Shows each changed file's line counts, and the project, its branch and the number of
  changed entries in the top row.
- Searches file names as you type, and file contents. In the tree, the part of a name that
  matches is underlined on a lighter patch.
- Works with the mouse: rows light under the pointer, one click opens a folder, a drag
  marks files, and a right-click, or a click on the `⋮` a row shows under the pointer,
  opens the row's menu. The tree's toggles appear when the pointer is on the top row.
- Shows a file across the whole Rex window with `<Space>`, or with `l` or a click from its
  peek or page, beside a tree that stays where it was, with a line that says what the
  agent is doing meanwhile. `ga` goes to the agent's pane.
- Takes every colour from your terminal's theme, light or dark. It works out its greys
  from the terminal's background and text colours, which it reads when it starts, when its
  pane gains the focus, and every 5 seconds while you are in another pane. On a terminal
  that doesn't report its colours, or with `NO_COLOR` set, the cursor's row shows in
  reverse video.
- Keeps a jump list of recent folders.
- Under `gr`, lists each `file:line` the agent names in its replies, and opens the file at
  the one you pick.
- Reveals a file you name with `@` in a prompt, and
  [puts the tree's cursor on it](docs/keys.md#naming-a-file-in-a-prompt).
- Counts the files changed while the agent worked, in
  [OpenCode's own sidebar](docs/keys.md#the-count-in-opencodes-sidebar).
- Opens a file the way a folder opens. `l` unfolds a peek under its row, with the calls
  the agent made on it and the lines around its first change. `l` again gives the file the
  whole pane, and `h` goes back a step. An image shows in place.
- Steps through everything the agent changed: `]c` goes from change to change, and `w`
  from file to file.
- Draws a git diff that fits a narrow pane. On a page wide enough for it, your own diff
  pager draws it, such as delta.
- Marks files, copies their paths, adds them to the prompt you're typing, sends them to
  the agent as context, and guards them from agent edits.
- Opens a file in your editor, floating over the Rex window, or a shell in a split.

## Install

You need:

- Rex: the toggle opens the companion in a Rex split.
- OpenCode 2.4.5, Claude Code, or both. Other OpenCode versions run, but the companion
  calls them `untested` until the agent's first call.
- macOS or Linux, on arm64 or x86_64. Linux needs glibc 2.39 or later, as in Ubuntu 24.04.
- A [Nerd Font](https://www.nerdfonts.com) in your terminal, for the icons. Without one,
  set `glyphs = "plain"` under `[theme]` in the [config file](#configuration).
- git, which `agent-filetree setup` uses to look for your version's release.

Then:

1. Install the companion with [mise](https://mise.jdx.dev):

   ```bash
   mise use -g github:macintacos/agent-filetree
   ```

   Or [install it without mise](#without-mise).

2. Register the plugins with OpenCode and Claude Code. `setup` asks before it changes
   anything, and ends by listing what to restart. If it stops because of a mise shim, see
   [Your `PATH`](#your-path).

   ```bash
   agent-filetree setup
   ```

3. Check the install:

   ```bash
   agent-filetree --version
   ```

   It prints its version, such as `agent-filetree 0.1.0`.

### Without mise

Download the binary with `curl` into a folder on your `PATH`:

```bash
curl -L https://github.com/macintacos/agent-filetree/releases/latest/download/agent-filetree-<target>.tar.gz | tar -xz -C <folder> agent-filetree
```

Use `curl` rather than your browser, because macOS quarantines what a browser downloads
and the binary isn't notarised. `<target>` is one of:

- `aarch64-apple-darwin`: macOS on Apple silicon
- `x86_64-apple-darwin`: macOS on Intel
- `aarch64-unknown-linux-gnu`: Linux on arm64
- `x86_64-unknown-linux-gnu`: Linux on x86_64

### Your `PATH`

`agent-filetree` must be on the `PATH` that OpenCode and Claude Code start with.
`mise activate` in your shell's startup file puts the binary's own folder there.

mise can instead put a shim on your `PATH`: a stand-in, in mise's `shims` folder, that
finds and starts the real binary. The agents must not run the shim, because it fails in
any folder whose mise config isn't trusted. If you start `agent-filetree setup` through
the shim, or your `PATH` finds the shim first, it stops and prints the folder to put first
on your `PATH`. Put it there, then run `setup` again.

### Upgrade

1. Upgrade the binary first, because a Claude Code plugin newer than its binary can block
   every tool call:

   ```bash
   mise upgrade github:macintacos/agent-filetree
   ```

   Without mise, run the `curl` line again.

2. Move the plugins to the same version:

   ```bash
   agent-filetree setup
   ```

3. Restart your OpenCode service, your OpenCode TUIs and Claude Code. Their `PATH` can
   still name the old version's folder.

## Register the plugins

agent-filetree has two OpenCode plugins and a Claude Code plugin. `agent-filetree setup`
registers them for the agents it finds on your `PATH`, at the version of the binary you
run. It asks up to four questions:

- whether to add the reporter, which opens the file tree from OpenCode
- if you have or add the reporter, whether to add the guards plugin, which denies the
  agent's edits to paths you guard with `x`
- whether to install the Claude Code plugin
- whether to open the file tree when an agent starts, asked once for the plugins it adds
  for the first time

It edits OpenCode's global `cli.json` and `opencode.json` or `opencode.jsonc`, and runs
`claude plugin` commands for Claude Code. When a plugin is already registered at another
version or from a clone, `setup` offers to move it and keeps its options.

The sections below describe each plugin and how to register it by hand. In them,
`<version>` is the number `agent-filetree --version` prints. Use that version, so the
plugins match the binary. A package specifier is the string that tells OpenCode where to
download a plugin.

### The reporter

The reporter is an OpenCode TUI plugin, which the OpenCode terminal UI (TUI) loads. It is
required with OpenCode: it gives you `/filetree`. It also adds a line to OpenCode's own
sidebar showing how many files the session has touched
([what it counts](docs/keys.md#the-count-in-opencodes-sidebar)). To register it by hand,
add its package specifier to `plugins` in your global `cli.json`,
`${XDG_CONFIG_HOME:-~/.config}/opencode/cli.json`:

```json
{
  "plugins": ["github:macintacos/agent-filetree#v<version>::path:plugins/opencode/reporter"]
}
```

`opencode plugin add "<specifier>"` takes the same string. Use it only for a first
install, because on an upgrade it adds a second entry instead of moving the first.

OpenCode ignores a project's `cli.json`, so use the global one. Start a new OpenCode TUI
to load the plugin.

To set options, write the entry as an object:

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

The reporter takes three options. An invalid value falls back to its default.

- `autoOpen` (default `false`): open the companion once when a TUI starts.
- `ratio` (default `35`): the companion's share of the pane's width, in percent, an
  integer from 1 to 99.
- `command` (default `agent-filetree`): the companion program, an absolute path or a name
  on the TUI's `PATH`.

### The guards plugin

The guards plugin is optional: it denies the agent's edits to the paths you guard with
`x`. Your OpenCode service, the long-running server your TUIs attach to, loads it. To
register it by hand, add its package specifier to `plugins` in `opencode.json` or
`opencode.jsonc`, whichever you have, in `${XDG_CONFIG_HOME:-~/.config}/opencode/`:

```json
{
  "plugins": ["github:macintacos/agent-filetree#v<version>::path:plugins/opencode/guards"]
}
```

List it once across the two files, because OpenCode runs only the first entry it finds.

Use the global file, not a project's, because OpenCode gives each directory its own plugin
instance, and a project's plugins see only sessions there. Restart your OpenCode service
to load it.

### The Claude Code plugin

The Claude Code plugin records each tool call Claude Code makes, the files your prompts
name with `@`, the lines its replies name as `file:line`, and which session each Rex pane
shows, for the companion to read. A companion started with `--pane` naming a Claude Code
pane (its `$REX_BLOCK`) follows the session that pane shows. To install it by hand, run
these inside Claude Code:

```text
/plugin marketplace add macintacos/agent-filetree#v<version>
/plugin install agent-filetree@agent-filetree
```

To move an installed plugin to another version, use `agent-filetree setup`: Claude Code
needs the old marketplace removed first, which deletes the plugin's options, and `setup`
restores them. Before it moves a plugin that has saved options or is disabled, `setup`
prints the `claude plugin` commands that finish the move by hand, in case it is
interrupted.

Its hooks run `agent-filetree hook`, so `agent-filetree` must be on the `PATH` Claude Code
starts with.

The plugin also enforces the guards you set with `x`: it denies Claude Code's Edit, Write
and NotebookEdit calls under a guarded path or in the guard directory, and asks before a
Bash command that names one. If the guard hook can't run, because `agent-filetree` is
missing, crashes, takes over 5 seconds, is too old to know `hook`, or is a mise shim that
fails, Claude Code blocks the call and shows the hook's error. The hook runs before every
tool, so that blocks every call, reads included. Update `agent-filetree` before you
install or update the plugin. Guards don't catch a Bash command that builds a path at run
time (a variable, a glob, or `cd` then a relative path), or MCP tools that write files.

The plugin gives you `/filetree`. It opens the companion to the right of the Claude Code
pane, focused, at 35% of its width, in Claude Code's folder, or focuses the companion when
it's already open. It runs no model turn, and it runs at once, even mid-turn. It needs
Rex. The companion quits with Claude Code.

While the companion runs, the plugin adds the files you send it with `a` to each turn's
system prompt, from the next turn on; `gc` removes them.

The plugin takes three options. Claude Code asks for them when you install the plugin and
lists them in `/config`. An invalid value falls back to its default.
[docs/config.md § Plugin options](docs/config.md#plugin-options) lists them too.

- `autoOpen` (default `false`): open the companion once, unfocused, when an interactive
  Claude Code starts. It doesn't open in `claude -p` runs; `/filetree` still works there.
- `ratio` (default `35`): the companion's share of the pane's width, in percent, a whole
  number from 1 to 99.
- `command` (default `agent-filetree`): the companion program, an absolute path or a name
  on the `PATH` Claude Code starts with.

### From a clone

`setup` registers only released versions. To run an unreleased one, clone the repo and
[build the companion from source](docs/DEVELOPMENT.md#building-from-source). Then follow
the steps for registering by hand, with the clone's absolute path in place of the GitHub
specifier. Keep the clone where it is, because OpenCode loads its plugins from there:

- the reporter: `/path/to/agent-filetree/plugins/opencode/reporter`
- the guards plugin: `/path/to/agent-filetree/plugins/opencode/guards`
- the Claude Code marketplace: `/plugin marketplace add /path/to/agent-filetree`

`opencode plugin add` doesn't take a folder, so edit OpenCode's files yourself.

## Try it without registering

With [mise](https://mise.jdx.dev) and [rustup](https://rustup.rs) installed, clone the
repo. In a Rex pane, from the clone, run these; mise won't run a cloned repo's tasks until
you trust it:

```bash
mise trust
mise run try tui
```

It builds the companion from the clone, then opens an OpenCode TUI on your usual OpenCode
service, with the reporter loaded through `OPENCODE_CLI_CONFIG_CONTENT` and the build
first on its `PATH`. It installs nothing and writes no config. The TUI starts in the
clone, because mise runs tasks there. It refuses when your `opencode` CLI's version
differs from your service's.

Without mise, install `agent-filetree` first, because this builds nothing. Then load the
reporter by hand, with your clone's path:

```bash
OPENCODE_CLI_CONFIG_CONTENT='{"plugins":["/path/to/agent-filetree/plugins/opencode/reporter"]}' opencode
```

Run it with the same `opencode` your service runs. Then type `/filetree`. You can't try
guards this way, because a server plugin loads only into the service.

For Claude Code, run `mise run try tui -t claude` from the clone in a Rex pane. It builds
the companion and starts Claude Code with the plugin loaded for that session only, through
`--plugin-dir`, and the build first on its `PATH`. It installs nothing and writes no
config. Then type `/filetree`.

## Usage

`/filetree`, `<leader>d` (`ctrl+x`, then `d`) or "Toggle file tree" in OpenCode's command
palette opens the companion, focused, in a split to the right of the OpenCode pane at 35%
of its width, or focuses the companion when it is already open. In the tree, `q` or
`ctrl+x` then `d` closes it and returns focus to OpenCode. To remap the toggle, set the
command id `agent-filetree.toggle` in OpenCode's keybind config. If you rebind it or
OpenCode's leader, remap the companion's `quit` to match.

The companion follows the session its pane shows, and re-roots at that session's folder,
then at each directory its agent moves to. Its header, the top row, shows the project's
name, the branch and the number of changed entries. The bottom right corner says whether
it follows an agent: `waiting for Claude Code` while no session is open or its file
doesn't exist yet, `Claude Code` until the agent's first call, and
`Claude Code has exited` once it has quit. A run without `--pane` follows OpenCode only.

`agent-filetree hook` records Claude Code's tool calls, and the files your prompts and its
replies name. It reads one Claude Code hook payload on stdin and appends what the tool
call did to `$XDG_STATE_HOME/agent-filetree/claude/<session_id>.jsonl` (`~/.local/state`
when `XDG_STATE_HOME` is unset). It always exits 0. On a `PreToolUse` call a guard covers,
it prints Claude Code's permission decision, `deny` for an edit or `ask` for a Bash
command; otherwise it prints nothing. It also records where each turn ends, on `Stop` and
`UserPromptSubmit`, so a call Claude Code refused or the user interrupted stops reading as
running at the end of its turn; it prints nothing for those events. On `UserPromptSubmit`
it also records the paths your prompt names with `@` that exist, and nothing else of the
prompt, so the tree can reveal them
([Naming a file in a prompt](docs/keys.md#naming-a-file-in-a-prompt)). On `Stop` it also
records each `file:line` that the turn's final message names in a file that exists, and
nothing else of the message, so `gr` can list it
([Lines named in replies](docs/keys.md#lines-named-in-replies)). The Claude Code plugin
registers the hook; the companion reads what it records.

## Keys

The companion takes vim-style keys. Each table gives an action's default keys, what it
does, and the action's name, which you use to remap it.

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

### Tree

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

### Folds

| Keys | Does | Action |
| --- | --- | --- |
| `zc` | close the fold | `fold_close` |
| `zo` | open the fold | `fold_open` |
| `za` | toggle the fold | `fold_toggle` |
| `zR` | expand all | `expand_all` |
| `zM` | collapse all | `collapse_all` |
| `zA` | toggle auto-collapse | `toggle_auto_collapse` |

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

### Search

| Keys | Does | Action |
| --- | --- | --- |
| `/` | search names | `search` |
| `n` | next match | `search_next` |
| `N` | previous match | `search_prev` |
| `g/` | search contents | `grep` |
| `<C-r>` | in / and g/: toggle regex | `search_regex` |
| `<C-f>` | in / and g/: only this folder | `search_folder` |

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
| `x` | guard or unguard from edits | `toggle_guard` |

### Feed

| Keys | Does | Action |
| --- | --- | --- |
| `A` | show or hide the activity | `toggle_feed` |
| `<C-w>+` | grow the feed | `feed_taller` |
| `<C-w>-` | shrink the feed | `feed_shorter` |
| `<C-w>j` | enter or leave the feed | `enter_feed` |
| `<Space>` | in the feed: the call's page | `inspect` |
| `O` | in the feed: hide outside edits | `hide_outside` |

### General

| Keys | Does | Action |
| --- | --- | --- |
| `?` | show the keys | `help` |
| `q`, `<C-c>`, `<C-x>d` | quit | `quit` |

In the companion, `?` opens a sheet of these keys. Pressing one there runs it, and `/`
filters them. [docs/keys.md](docs/keys.md) adds the keys outside these tables: counts, the
search prompt, the keys sheet, the `g/` palette, the jump picker, the feed and the mouse.
[Key actions](docs/config.md#key-actions) shows how to remap them.

Rest the pointer on the header to see the tree's toggles. A click on one does the same as
its key: `on`, `og` or `om` for sort, `zR` or `zM` for folds, `zA` for auto-collapse, `P`
to keep a peek open, or `I` for details. The row below says what a click does and its key.

## Configuration

The companion reads `${XDG_CONFIG_HOME:-~/.config}/agent-filetree/config.toml`. Every key
is optional. A bad key or value stops the companion before it draws, and the error names
the file, line and key. For example:

```toml
[keymap]
down = ["j", "<Down>"]

[preview]
position = "below"
```

- [`keymap.<action>`](docs/config.md#config-keys) (default: each action's default keys): a
  list of key sequences for one action.
- [`theme.glyphs`](docs/config.md#config-keys) (default `"nerd"`): draw Nerd Font icons,
  plain Unicode symbols or ASCII. Set `"plain"` if the icons show as boxes or blanks,
  which means your terminal has no Nerd Font.
- [`theme.palette.<colour>`](docs/config.md#palette-overrides) (default: your terminal's
  own colour): replace one of the terminal's 16 colours inside the companion, as in
  `cyan = "#8be9fd"` under `[theme.palette]`.
- [`tree.columns`](docs/config.md#config-keys) (default `size`, `lines`, `modified` and
  `git`): what the tree may show beside a name. `git` is a changed file's line counts. `I`
  shows and hides the size, lines and modified columns you list, which start hidden.
- [`tree.long_file_lines`](docs/config.md#config-keys) (default `500`): show a file's line
  count in bold when it has more lines than this. Set `"off"` to flag none.
- [`tree.show_dotfiles`](docs/config.md#config-keys) (default `true`): start with dotfiles
  shown. `H` shows or hides them until the companion quits.
- [`tree.ignore`](docs/config.md#config-keys) (default `[".git"]`): exact file and folder
  names to hide at any depth. Your list replaces the default.
- [`feed.shown`](docs/config.md#config-keys) (default `false`): start with the activity
  open.
- [`feed.height`](docs/config.md#config-keys) (default `12`): the most rows the activity
  takes. It never starts with more than a third of the pane.
- [`shimmer.enabled`](docs/config.md#config-keys) (default `true`): run a shimmer of light
  over the rows the agent is working on, and open a row's menu in steps rather than at
  once.
- [`auto_collapse.enabled`](docs/config.md#config-keys) (default `false`): close the
  folders the agent's activity opened, once it stops touching them.
- [`auto_collapse.delay_seconds`](docs/config.md#config-keys) (default `10`): the seconds
  after the agent's last call below a folder ends before auto-collapse closes it.
- [`activity.kinds`](docs/config.md#activity-kinds) (default all six): the kinds of call
  the feed and the tree show, such as `["write"]` for only what the agent changes.
- [`footer.key_hint`](docs/config.md#config-keys) (default `true`): show the key that
  opens the keys sheet in the footer.
- [`branch_row.upstream`](docs/config.md#config-keys) (default `false`): name the branch's
  upstream, such as `origin/main`, under the header while the pointer is on it.
- [`palette.spacing`](docs/config.md#config-keys) (default `false`): draw a blank row
  above and below the filter or query line of the keys sheet and of the `g/`, `zi`, `go`
  and `gr` palettes.
- [`preview.position`](docs/config.md#config-keys) (default `"auto"`): in a pane of 100
  columns or more, put a file's page beside the tree or below it.
- [`preview.diff_groups`](docs/config.md#config-keys) (default `"off"`): list a folder's
  diff in path order, or with tests, builds and generated files last.
- [`editor.command`](docs/config.md#config-keys) (default `"nvim"`): the editor `e` opens.

[docs/config.md](docs/config.md) is the full reference.

## Troubleshooting

- **"The file tree needs Rex for now: run OpenCode in a Rex pane."** OpenCode isn't
  running in a Rex pane. Start it in one. The companion's `e`, `t`, `@` and `ga`, and
  `<Space>` across the window, also need Rex.

- **"The file tree needs Rex for now: run Claude Code in a Rex pane."** Claude Code isn't
  running in a Rex pane. Start it in one.

- **"Couldn't open the file tree: agent-filetree isn't on PATH."** Start
  `agent-filetree setup` by the binary's full path, which with mise is
  `"$(mise which agent-filetree)" setup`. It prints the folder to put first on the `PATH`
  OpenCode or Claude Code starts with. With OpenCode you can instead set the reporter's
  `command` option to the binary's absolute path. The Claude Code plugin's hooks also run
  `agent-filetree`, so it must be on Claude Code's `PATH` whatever its `command` option
  says.

- **Claude Code blocks every tool call.** The plugin's hook couldn't run `agent-filetree`,
  usually for one of these reasons:

  - The binary is missing from the `PATH` Claude Code starts with.
  - The binary is older than the plugin.
  - `PATH` finds mise's shim, in a folder whose mise config isn't trusted.

  To fix it:

  1. In the shell you start Claude Code from, start `setup` by the binary's full path,
     which with mise is `"$(mise which agent-filetree)" setup`.
  2. If it names a missing binary, a shim or another version on your `PATH`, put the
     folder it prints first on your `PATH`, then run it again.
  3. Accept its offer to move the plugin to the binary's version, if it makes one.
  4. Restart Claude Code.

  If the calls are still blocked, the hook crashed or took over 5 seconds. The error
  Claude Code shows says which.

- **The corner says `OpenCode isn't running`.** The companion finds OpenCode through
  `${XDG_STATE_HOME:-~/.local/state}/opencode/service.json`, and that file is missing or
  unreadable. Start OpenCode. The companion keeps retrying.

- **The corner says `reconnecting to OpenCode`.** The service file names a server that no
  longer answers. Restart your OpenCode service. The companion rereads the file on every
  attempt.

- **The companion closed when OpenCode was killed.** The companion quits with the TUI that
  opened it. Start OpenCode again and run `/filetree`. The killed TUI leaves a stale
  socket, `${XDG_STATE_HOME:-~/.local/state}/agent-filetree/block_<uuid>.sock`, behind,
  and the next start replaces it. `nc -U` on a socket prints what its pane publishes; a
  refused connection marks it stale.

The companion's logs are in `${XDG_STATE_HOME:-~/.local/state}/agent-filetree/logs/`.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

MIT. See [LICENSE](LICENSE).
