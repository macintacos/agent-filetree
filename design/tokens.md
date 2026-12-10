# agent-filetree design tokens

*Audience: coding agents changing how agent-filetree looks, moves, or reads, and the
people who maintain its design direction.*

Tokens live in
[`crates/agent-filetree/src/theme.rs`](../crates/agent-filetree/src/theme.rs). This file
points at each one instead of copying its value, so it can't drift from the code. A value
picked but not yet in code is listed under [Pending](#pending) until it lands.

## Colour

Every colour is an ANSI slot, such as `Color::Cyan`, so the terminal's theme draws it.
`theme.rs` defines no hex value. `Color::Reset` is the terminal's default text colour.

- **Styles:** `ACCENT`, the one accent `Color`, and the `Style` consts that follow it
  through `BRANCH_DIRTY`. Each style names its role, such as `FOLDER`, `GHOST`, `MUTED`,
  `SEARCH_MATCH`, `DIFF_HUNK` and `GUARDED`.
- **Activity kinds:** `activity_color` gives each kind its colour, used by a row's shimmer
  and a feed line's kind glyph.
- **Badges:** `badge_color` gives each badge its colour, which a badged row's icon and
  name also rest in. Committed and pushed share the default text colour, so their glyphs
  tell them apart.
- **Git status:** `git_status_glyph` gives each status its porcelain letter and style.
- **Symlinks:** `symlink_style` colours a link by whether its target is in the root,
  outside it, or broken.
- **Indexed colours:** `palette` maps an ANSI palette index to a colour.

`decisions.md` lists where one slot means two things today, for the redesigns to resolve.

## Motion

- **The shimmer:** `shimmer_style` gives a touched row's style by the touch's age.
  `SHIMMER_FADE` is how long a touch stays lit.
- **The sheen:** `sheen_style`, `SHEEN_FOR`, `SHEEN_SWEEP` and `SHEEN_WIDTH` draw the band
  that crosses a lit row. The direction refuses it, but keep it until the tree-and-badges
  redesign (EXC-2603) moves the shimmer onto the filename's letters.

## Glyphs

The `Glyphs` struct holds every glyph a view draws, such as file-type icons, folders,
links, the lock, guides, the branch row's arrows, each badge and each activity kind. Three
sets fill it: `NERD` for Nerd Font icons, `PLAIN` for Unicode symbols, and `TEXT` for
ASCII. `GlyphSet::detect` picks one from the terminal's environment.

## Pending

- **The filename shimmer.** A touched file's name shimmers on its own letters, in its
  kind's colour, with no sheen band. It has no token yet. The tree-and-badges redesign
  builds it, and may retune `SHIMMER_FADE` when it does.
