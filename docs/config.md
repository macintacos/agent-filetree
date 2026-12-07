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
quit = ["q", "<C-c>"]

[theme]
glyphs = "auto"

[tree]
columns = ["size", "lines", "modified", "git"]

[feed]
height = 5

[shimmer]
enabled = true

[auto_collapse]
enabled = false
delay_seconds = 10

[preview]
position = "auto"

[editor]
command = "nvim"
```

## Config keys

Keys whose feature has not landed yet are accepted and checked, but change nothing until
the issue in the Read by column lands.

| Key | Default | Values | Read by |
| --- | --- | --- | --- |
| `keymap.<action>` | each action's default keys | a list of key sequences | `src/keymap.rs` |
| `theme.glyphs` | `"auto"` | `auto`, `nerd`, `plain`, `text` | EXC-2473 |
| `tree.columns` | all four | any of `size`, `lines`, `modified`, `git` | EXC-2473 |
| `feed.height` | `5` | a whole number of rows, at least 1 | `src/ui.rs` |
| `shimmer.enabled` | `true` | `true`, `false` | EXC-2479 |
| `auto_collapse.enabled` | `false` | `true`, `false` | EXC-2479 |
| `auto_collapse.delay_seconds` | `10` | whole seconds, at least 1 | EXC-2479 |
| `preview.position` | `"auto"` | `auto` (picks by pane width), `below`, `beside` | EXC-2487 |
| `editor.command` | `"nvim"` | a program run as `<command> +<line> <file>` | EXC-2493 |

## Key actions

A key action is something the companion does when its keys are pressed. Each one has
default keys:

| Action | Default keys | Does |
| --- | --- | --- |
| `quit` | `q`, `<C-c>` | leaves the companion |

An entry under `[keymap]` replaces that action's default keys rather than adding to them,
so `quit = ["x"]` makes `x` the only quit key, and `quit = []` unbinds it.

## Key notation

Keys are written in vim's notation, one string per key sequence:

- A plain character is that key, and its case matters: `G` is Shift+g. Several keys in one
  string are a sequence pressed in order, such as `gg` or `g<Tab>`. A sequence of more
  than one key is accepted but doesn't fire until EXC-2474's sequence matching lands, so
  bind single keys until then.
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
