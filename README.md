# agent-filetree

A live file tree that follows your AI coding agent's reads, edits and commits, in a split
pane beside OpenCode (Claude Code next)

## Usage

With the reporter plugin loaded (see `docs/DEVELOPMENT.md` § Loading the plugins),
`/filetree`, the `<leader>d` keybind (`ctrl+x`, then `d`) or the palette entry "Toggle
file tree" opens the companion in a split to the right of the OpenCode pane, and closes it
on the next use. The split opens without taking focus: move between the panes with Rex's
own pane-focus keys. It needs Rex for now; elsewhere the command shows a toast saying so.
To change the keybind, set the command id `agent-filetree.toggle` in OpenCode's keybind
config.

The reporter takes three plugin options. An invalid value falls back to its default.

- `autoOpen` (default `false`): open the companion once when a TUI starts.
- `ratio` (default `30`): the companion's share of the pane's width, in percent, an
  integer from 1 to 99.
- `command` (default `agent-filetree`): the companion program, an absolute path or a name
  found on the TUI's `PATH`. When it is not found, the toggle shows a toast instead of
  opening a split.

## Development

Needs [mise](https://mise.jdx.dev) and [rustup](https://rustup.rs): `rust-toolchain.toml`
pins Rust, `mise.toml` pins everything else.

```bash
mise run setup # tools, git hooks, Cargo and Bun dependencies
mise run check # everything CI runs
```
