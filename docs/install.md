# Installing in detail

The [README](../README.md#install) has the requirements and the three steps most people
need. This page has the rest: other ways to install, upgrading, what each plugin does, and
what to do when something doesn't work. The program itself, which draws the tree, is
called the companion here.

## Without mise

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

Then run `agent-filetree setup`, as in the README.

## Your `PATH`

`agent-filetree` must be on the `PATH` that OpenCode and Claude Code start with, unless
the agent's plugin sets its [`command` option](config.md#plugin-options) to the binary's
absolute path. `mise activate` in your shell's startup file puts the binary's own folder
there.

mise can instead put a shim on your `PATH`: a stand-in, in mise's `shims` folder, that
finds and starts the real binary. The agents must not run the shim, because it fails in
any folder whose mise config isn't trusted. If you start `agent-filetree setup` through
the shim, or your `PATH` finds the shim first, it stops and prints the folder to put first
on your `PATH`. Put it there, then run `setup` again.

## Upgrade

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

## What `setup` does

agent-filetree has two OpenCode plugins and a Claude Code plugin. `agent-filetree setup`
registers them for the agents it finds on your `PATH`, at the version of the binary you
run. It first uses git to check that the version is released. Then it asks up to four
questions:

- whether to add the reporter, which opens the file tree from OpenCode
- if you have or add the reporter, whether to add the guards plugin, which denies the
  agent's edits to paths you guard with `x`
- whether to install the Claude Code plugin
- whether to open the file tree when an agent starts, asked once for the plugins it adds
  for the first time

It edits OpenCode's global `cli.json` and `opencode.json` or `opencode.jsonc`, and runs
`claude plugin` commands for Claude Code. When a plugin is already registered at another
version or from a clone, `setup` offers to move it and keeps its options.

## The plugins, and registering them by hand

In these sections, `<version>` is the number `agent-filetree --version` prints. Use that
version, so the plugins match the binary. A package specifier is the string that tells
OpenCode where to download a plugin.

### The reporter

The reporter is a plugin that the OpenCode terminal UI (TUI) loads. OpenCode needs it: it
gives you `/filetree`, tells the tree which session the pane shows, and adds
[a count of the files touched](behaviour.md#the-count-in-opencodes-sidebar) to OpenCode's
sidebar.

To register it by hand, add its package specifier to `plugins` in your global `cli.json`,
`${XDG_CONFIG_HOME:-~/.config}/opencode/cli.json`:

```json
{
  "plugins": ["github:macintacos/agent-filetree#v<version>::path:plugins/opencode/reporter"]
}
```

`opencode plugin add "<specifier>"` takes the same string. Use it only for a first
install, because on an upgrade it adds a second entry instead of moving the first.

OpenCode ignores a project's `cli.json`, so use the global one. Start a new OpenCode TUI
to load the plugin. [Plugin options](config.md#plugin-options) shows how to set its
options.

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

The Claude Code plugin does four things:

- It gives you `/filetree`.
- It records each tool call for the tree to read.
  [What the hook records](#what-the-hook-records) lists the rest.
- It enforces the [guards](behaviour.md#guards) you set with `x`.
- It adds the files you send with `a` to each turn, while the tree is open.

To install it by hand, run these inside Claude Code:

```text
/plugin marketplace add macintacos/agent-filetree#v<version>
/plugin install agent-filetree@agent-filetree
```

To move an installed plugin to another version, use `agent-filetree setup`: Claude Code
needs the old marketplace removed first, which deletes the plugin's options, and `setup`
restores them. Before it moves a plugin that has saved options or is disabled, `setup`
prints the `claude plugin` commands that finish the move by hand, in case it is
interrupted.

Its hooks run `agent-filetree hook` before every tool call, or the program its
[`command` option](config.md#plugin-options) names in place of `agent-filetree`. If the
hook can't run, because that program is missing, crashes, takes over 5 seconds, is too old
to know `hook`, or is a mise shim that fails, Claude Code blocks the call and shows the
hook's error. That blocks every call, reads included. Update `agent-filetree` before you
install or update the plugin.

### From a clone

`setup` registers only released versions. To run an unreleased one, clone the repo and
[build the companion from source](DEVELOPMENT.md#building-from-source). Then follow the
steps for registering by hand, with the clone's absolute path in place of the GitHub
specifier. Keep the clone where it is, because OpenCode loads its plugins from there:

- the reporter: `/path/to/agent-filetree/plugins/opencode/reporter`
- the guards plugin: `/path/to/agent-filetree/plugins/opencode/guards`
- the Claude Code marketplace: `/plugin marketplace add /path/to/agent-filetree`

`opencode plugin add` doesn't take a folder, so edit OpenCode's files yourself.

To try a clone without registering anything, see
[Try it](DEVELOPMENT.md#try-it).

## What the hook records

The Claude Code plugin records what the agent does in a file per session,
`$XDG_STATE_HOME/agent-filetree/claude/<session_id>.jsonl`, or under `~/.local/state` when
`XDG_STATE_HOME` is unset. The companion reads that file. To write it, the plugin runs
`agent-filetree hook`, which takes one Claude Code hook payload on stdin. An error it can
report, such as a file it can't write, still exits 0, so it blocks no call.

- **Before a tool call** (`PreToolUse`), it records what the call is about to do. For a
  call a guard covers, it prints Claude Code's permission decision: `deny` for an edit,
  `ask` for a Bash command. Otherwise it prints nothing.
- **After a tool call**, it records how the call ended.
- **When you send a prompt** (`UserPromptSubmit`), it records the paths the prompt names
  with `@` that exist, and nothing else of the prompt, so the tree can
  [reveal them](behaviour.md#naming-a-file-in-a-prompt).
- **When a turn ends** (`Stop`), it records each `file:line` in the turn's final message
  that names a file that exists, and nothing else of the message, so `gr` can
  [list it](behaviour.md#lines-named-in-replies).

A new prompt and the end of a turn also close every call still open, so a call that Claude
Code refused or you interrupted stops reading as running.

## Troubleshooting

- **"The file tree needs Rex for now: run OpenCode in a Rex pane."** OpenCode isn't
  running in a Rex pane. Start it in one. The companion's `e`, `t`, `@` and `ga`, and
  `<Space>` across the window, also need Rex.

- **"The file tree needs Rex for now: run Claude Code in a Rex pane."** Claude Code isn't
  running in a Rex pane. Start it in one.

- **"Couldn't open the file tree: agent-filetree isn't on PATH."** Start
  `agent-filetree setup` by the binary's full path, which with mise is
  `"$(mise which agent-filetree)" setup`. It prints the folder to put first on the `PATH`
  OpenCode or Claude Code starts with. You can instead set the plugin's
  [`command` option](config.md#plugin-options) to the binary's absolute path. In Claude
  Code, the plugin's hooks run that path too.

- **Claude Code blocks every tool call.** The plugin's hook couldn't run `agent-filetree`,
  usually for one of these reasons:

  - The binary is missing from the `PATH` Claude Code starts with.
  - The binary is older than the plugin.
  - `PATH` finds mise's shim, in a folder whose mise config isn't trusted.
  - The plugin's `command` option names a program that is missing or isn't the companion.

  If the option is set, correct it or clear it in `/config` first. To fix the rest:

  1. In the shell you start Claude Code from, start `setup` by the binary's full path,
     which with mise is `"$(mise which agent-filetree)" setup`.
  2. If it names a missing binary, a shim or another version on your `PATH`, put the
     folder it prints first on your `PATH`, then run it again.
  3. Accept its offer to move the plugin to the binary's version, if it makes one.
  4. Restart Claude Code.

  To keep the hooks off `PATH` instead, set the plugin's
  [`command` option](config.md#plugin-options) to the binary's absolute path in `/config`,
  then restart Claude Code. If the path names one version's folder, change it when you
  upgrade.

  If the calls are still blocked, the hook crashed or took over 5 seconds. The error
  Claude Code shows says which.

- **The corner says `waiting for Claude Code`.** The pane has no Claude Code session yet,
  or its plugin isn't loaded. Send a prompt. If the corner doesn't change, run
  `agent-filetree setup`, then restart Claude Code.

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

- **The icons show as boxes or blanks.** Your terminal has no Nerd Font. Install one, or
  set [`theme.glyphs`](config.md#config-keys) to `"plain"`.

For anything else, look in the logs, in
`${XDG_STATE_HOME:-~/.local/state}/agent-filetree/logs/`.
