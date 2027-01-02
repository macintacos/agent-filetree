# agent-filetree design tokens

*Audience: coding agents changing how agent-filetree looks, moves, or reads, and the
people who maintain its design direction.*

Tokens live in
[`crates/agent-filetree/src/theme.rs`](../crates/agent-filetree/src/theme.rs). This file
points at each one instead of copying its value, so it can't drift from the code. A value
picked but not yet in code is listed under [Pending](#pending) until it lands.

## Colour

Every hue is an ANSI slot, such as `Color::Cyan`, so the terminal's theme draws it. The
greys and the grounds are worked out from the colours the terminal reports
([`exceptions.md`](exceptions.md)). `theme.rs` defines no hex value. `Color::Reset` is the
terminal's default text colour.

The user's `[theme.palette]` can replace a slot's colour. `SlotOverrides` holds the
replacements. `App::shades_for` applies them to the grounds and greys, and `ui::draw`
applies them to everything else after every view has drawn, so tokens still name slots.
With `NO_COLOR` set, the same step drops every colour instead.

- **Greys:** `Ink`, from `Shades::ink`. `Quiet` is for facts, `Dim` for what recedes and
  `Faint` for shapes. Each keeps its contrast on every ground: 8:1, 4.5:1 and 3:1. Any
  other name takes `Color::Reset`, or its badge's colour when the agent changed the file
  this turn. Never use slot 8, `Color::DarkGray`, for a grey: on some themes it is a hue,
  or too faint to read. When the terminal reports no colours, every ink falls back to it.

- **Type icons:** `Glyphs::file_icon` gives a file's icon with its colour, both from the
  glyph set's `file_types` table. `FOLDER`, `SYMLINK` and `INSTRUCTION` colour the other
  icons. None is red.

- **Code:** `SLOTS` in `preview/highlight.rs` gives each part of code the slot that
  terminal themes tune for it, slot 8 for comments included.

- **Grounds:** `Ground` names what a row lies on. `STEPS_ON_DARK` and `STEPS_ON_LIGHT` say
  how far each lies from the background, because a step that reads as raised in dark is a
  heavy grey block in light. `Shades::on` steps a text colour until it reads on its
  ground.

  | Ground | Under |
  | --- | --- |
  | `Band` | the cursor of the region with the keys, and a pressed row |
  | `Hover` | the pointer, a mark, the cursor of a region without the keys, a review's selected lines, and a comment at rest |
  | `Open` | a row whose menu is open, and the box a comment is typed in |
  | `Menu` | the menu's items, and the keys of that box |
  | `Picked` | the item picked in the menu, and a row of the tree that a finger has just tapped |
  | `Added`, `Removed` | a diff's changed lines, 1.35:1 off what they lie on in every theme |

  `Band` and `Hover` step on top of a tint, never in its place.

- **Round corners:** a ground's corner has a radius of a quarter of the cell's height, and
  never more than half its width. `Picture::coverage` in `corners.rs` holds the rule.

- **Room around a ground:** `room` in `corners.rs` sets it above and below, and
  `Sides::Out` with `Glyphs::ground_start` and `Glyphs::ground_end` at each side.

- **Matches:** `Shades::matched` for a name in the tree, and `LIST_MATCH` in a list.

- **Styles:** `ACCENT`, the one accent `Color`, and the `Style` consts below it. Each
  names its role, such as `HELP_KEY` for a key named on screen, `OPTION_ON` for an option
  that is on, `DIFF_FILE`, `ERROR` and `WARNING`.

- **Badges:** `badge_color` gives each badge its colour. Committed and pushed share the
  default text colour, so their glyphs tell them apart.

- **Working:** `WORKING`, cyan, marks where the agent is working now.

- **Calls:** `call_color` gives a call its badge's colour, or `WORKING` when it leaves
  none. On a row, `TreeView::light_colour` puts the tool's own colour before `WORKING`.
  These leave no badge: a search, a shell command that only runs the files it names, an
  unknown tool, or a call that failed. Colour doesn't decide which calls open a closed
  folder; [`patterns.md`](patterns.md#touch-motion) says which do.

- **Tools:** `Signs` in `theme/signs.rs` gives a program, a tool or an MCP server its
  `Sign`: an icon, and a colour when the tool has its own. The user's `[theme.tools]`
  comes before the glyph set's `tools` table.

- **Older signs:** `Shades::receded` draws a sign closer to the background for each call
  that came after it, and never under a shape's 3:1. A row's right end holds `SIGNS` signs
  at most, the newest included, from `ui/tree_view.rs`.

- **Indexed colours:** `palette` maps an ANSI palette index to a colour.

What each slot means to a user is the table in
[`docs/config.md`](../docs/config.md).

## Motion

- **The shimmer:** the constants at the top of `theme/shimmer.rs` set how wide its light
  is, how fast it moves, and how long it takes to fade and settle. `Shimmer` says how far
  it has taken each cell at a moment, and `Shades::light` turns that into colours. Nothing
  shimmers past `RUN_CAP`, from `agent_filetree_core`.
- **One light after another:** `light_starts` says when a call's light starts on a row
  that already has one. `NEXT_LIGHT` is how far apart two start, and `LIGHT_WAITS` the
  longest one waits.
- **The glow after a call:** `AFTERGLOW` sets how long it lasts, `WARM` how strong it is
  next to the light, and `COOLING_FRAME` how often a row that only glows draws.
- **What git ignores:** `QUIET` is how strong its light and glow are next to any other.
- **The corner:** `come_up` says how far up what is new in it has come. It takes `GLIDES`,
  on a jump's curve. `Shades::turned` mixes a colour on its way to another. `SLIDE` in
  `app/corner_motion.rs` is the most cells a sign moves.
- **A changed file:** `Motion` says what a light does on a row: `Cross` it, `Write` its
  name, `Strike` it, `Land` on it whole after a flight, or `Press` on it. `WRITE`,
  `STRIKE`, `PRESS` and `COUNT` set how long each takes, and `HOLD`, `STRUCK_HOLD` and
  `COOL` how long its glow stays and fades. `weight` turns the lines an edit changed into
  how strongly it presses, and `counted` how far a line count has run. `PLACEHOLDER` is
  how far into its ground a name waits for its flight.
- **A flight:** `flight::length` says how long a file takes over a number of rows, and
  `Flight` how far it has gone and how warm its trail is behind it.
- **Rows that change together:** `stroke_step` says how long each waits after the row
  above it, from `STROKE_STEP` and `STROKE_SPREAD`.
- **A folder that opens:** its rows come out over `UNFOLDS`, on the menu's curve.
  `unfolded` says how far down them the edge is, `row_unfolded` how far one row has gone,
  and `UNFOLDING` how many are on their way at once. `folder_opening` says how strongly a
  folder that the agent's call opened is lit.
- **A row's menu:** it opens over `MENU_OPENS`, on the curve in `ease_out`, a whole row at
  a time.
- **A tree on a new root:** it comes up over `TREE_ARRIVES`. `row_arrived` says how far up
  each row is. A row starts at `ROW_ARRIVES_FROM` and takes `ROW_ARRIVES`, on the menu's
  curve. `ROWS_SPREAD` is how much later the last row starts than the first.
  `Shades::risen` mixes the text that far out of its ground.
- **A jump:** the view and the cursor glide for `GLIDES`. `glided` says how far they have
  gone at a given age, on the menu's curve.
- **A scroll to the agent's work:** the view glides for `AGENT_SCROLLS`, on a jump's
  curve.
- **A scroll:** each turn of the wheel adds its row to what is left to show, which shrinks
  to about a third every `COASTS`. `coasted` says how much is left after a given time.
  Only whole rows are drawn, so a turn on its own shows at once.
- **A commit's cascade:** `cascade_step` says how long each row of one commit waits after
  the row above it, from `CASCADE_STEP` and `CASCADE_SPREAD`.

## Glyphs

The `Glyphs` struct holds every glyph a view draws, with a comment on each that says what
it stands for. Its `Corner` struct holds the footer corner's icons, and its `Toggles`
struct the header's, with a `Switch` pairing the on and off glyphs of each toggle that has
them. Three sets fill it: `NERD` for Nerd Font icons, `PLAIN` for Unicode symbols, and
`TEXT` for ASCII. The config's `[theme] glyphs` picks one, Nerd by default. Only its
`auto` value runs `GlyphSet::detect`, which picks from the terminal's environment.

## Pending

Nothing is pending.
