# agent-filetree design tokens

*Audience: coding agents changing how agent-filetree looks, moves, or reads, and the
people who maintain its design direction.*

Tokens live in
[`crates/agent-filetree/src/theme.rs`](../crates/agent-filetree/src/theme.rs). This file
points at each one instead of copying its value, so it can't drift from the code. A value
picked but not yet in code is listed under [Pending](#pending) until it lands.

## Colour

Every colour is an ANSI slot, such as `Color::Cyan`, so the terminal's theme draws it. A
cursor row's colours are an exception, worked out from the ones the terminal reports
([`exceptions.md`](exceptions.md)). `theme.rs` defines no hex value. `Color::Reset` is the
terminal's default text colour.

The user's `[theme.palette]` can replace a slot's colour. `SlotOverrides` holds the
replacements. `App::shades_for` applies them to the grounds and greys, and `ui::draw`
applies them to everything else after every view has drawn, so tokens still name slots.

- **Styles:** `ACCENT`, the one accent `Color`, and the `Style` consts that follow it
  through `BRANCH_DIRTY`. Each style names its role, such as `FOLDER`, `GHOST`, `MUTED`,
  `SEARCH_MATCH`, `DIFF_HUNK` and `GUARDED`.
- **Search match:** `SEARCH_MATCH` is patched over the name's own style, so a match keeps
  its name's colours.
- **Grounds and greys:** `Shades` holds what the companion works out from
  `TerminalColours`, the colours the terminal last reported. A `Ground` is what a row lies
  on: `Band` under the cursor of a focused pane, and the fainter `Hover` under the pointer
  and under the cursor of an unfocused one. An `Ink` is a grey that keeps one contrast on
  every ground: `Rest` for names, `Quiet` for facts and `Faint` for shapes. Text in any
  other colour steps toward the terminal's text colour until it reads on its ground.
  `CURSOR_ROW`, reverse video, stands in for the band when the terminal's colours are
  unknown, and an underline for the hover ground.
- **Feed glyphs:** a feed line's kind glyph takes `WORKING` while its call runs, `ERROR`
  when the call failed or was denied, and otherwise the `badge_color` of the badge the
  call left. A call that left no badge, such as a search, takes the default text colour.
- **Ripples:** `ripple_color` gives a call's ripple colour: its badge's colour, and
  `WORKING` for a search, shell or other call, or one that failed or was denied. Its light
  uses each colour's bright variant (`bright`), and white where the head crosses the icon.
- **Working:** `WORKING`, cyan, marks where the agent is working now.
- **Badges:** `badge_color` gives each badge its colour, which a badged row's icon and
  name also rest in. Committed and pushed share the default text colour, so their glyphs
  tell them apart.
- **Git status:** `git_status_glyph` gives each status its porcelain letter and style.
- **Symlinks:** `symlink_style` colours a link by whether its target is in the root,
  outside it, or broken.
- **Indexed colours:** `palette` maps an ANSI palette index to a colour.

`decisions.md` lists where one slot means two things today, for the redesigns to resolve.

## Motion

- **The ripple:** `RIPPLE_PASS` is how long the light takes to cross a row once; `Ripple`
  gives each cell's style at a moment; nothing ripples past `RIPPLE_CAP`, from
  `agent_filetree_core`.

## Glyphs

The `Glyphs` struct holds every glyph a view draws, such as file-type icons, folders,
links, the lock, the feed's outside glyph (`outside`), guides, the feed's rails, the
branch row's arrows, each badge, each activity kind and each state of the title row's
toggles. Its `Toggles` struct holds the toggles' glyphs, with a `Switch` pairing the on
and off glyphs of each toggle that has them; an off glyph takes `MUTED`. Three sets fill
it: `NERD` for Nerd Font icons, `PLAIN` for Unicode symbols, and `TEXT` for ASCII. The
config's `[theme] glyphs` picks one, Nerd by default. Only its `auto` value runs
`GlyphSet::detect`, which picks from the terminal's environment.

## Pending

Nothing is pending.
