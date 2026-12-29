# TUI rules

*Audience: coding agents changing the companion's terminal UI.*

These rules govern the companion's rendering, keymap, theme and view tests in
`crates/agent-filetree`.

## Rendering

- **Render only the visible rows.** A repo can hold many thousands of files, so each frame
  draws the rows on screen and nothing more.
- **Animate only while something is lit, moving, opening, gliding or fading in.** A row is
  lit while it shows live activity, and the shimmer redraws only then. A changed file's
  row redraws only until its name, its flight and its line counts are at rest. A name that
  only glows after its call redraws every `COOLING_FRAME`. The corner redraws only until
  its signs and words are at rest, and never for a count of seconds. A menu redraws only
  until it is open. After a jump or a fast scroll, the tree or the page redraws only until
  it rests. On a new root, the tree redraws only until its rows are at full strength. When
  none of these holds, the companion stops redrawing. Off screen it never redraws, so gate
  each new tick or timed wake on `App::is_shown`. Never glide what a finger's swipe moves,
  because the user's finger is already moving it. Never glide a single step, because it is
  pressed over and over, or a row held in place as others come or go.
- **Strip or escape control characters before rendering.** Any text that comes from the
  repo or the agent can carry C0 and C1 control characters, OSC sequences or CSI
  sequences, which would let it move the cursor or rewrite the terminal. That covers file
  names, commands, reasons, snippets and file contents. It covers a diff pager's output
  too, of which only SGR (Select Graphic Rendition) colours and styles survive, with
  erase-to-line-end kept as a row background (`preview/ansi.rs`). Neovim's screen needs no
  stripping, because Neovim sends each such character as text, such as `^[`.

## Keys

- **Route every key through the keymap.** Each binding is a keymap entry, and every entry
  shows on the keys sheet. The model follows neo-tree and nvim-tree (`j`/`k`, `h`/`l`,
  `gg`/`G`, folds with `z`), and every binding is remappable. A feature declares its key
  actions as `keymap::Action` constants in its own module, lists its `ACTIONS` in
  `app::actions()`, adds its dispatch to `App::perform`, and gives each action a row in
  `SHEET` in `app/help.rs`, whose order is curated; `every_action_is_on_the_sheet_once`
  fails for a missing or misspelt one. No default may start or equal another action's
  sequence. `Keymap::load` rejects the conflict, so every test that loads the keymap
  fails. The one exception is an action in `app::FEED_ONLY`: its keys work only while the
  feed holds the keys, and there they win over the same keys elsewhere. Two feed-only
  actions still conflict. A feature adds its config section in its own module too, as a
  `config::Section` that `main.rs` takes. Text-editing keys inside a prompt are fixed, as
  vim's cmdline's are; a prompt's toggles are keymap actions matched with
  `Keymap::binds_key` and must be single keys. In any palette, `<CR>` and `<Esc>` are
  fixed too. So are `<Down>`, `<Up>`, `<C-n>` and `<C-p>`, except that a binding of those
  four wins: any binding while the results have the keys, and a Move action's while a
  filter line has them. The `g/` query line moves no cursor.
- **Take a palette's shared keys from `List` in `app/palette.rs`.** Then every palette
  moves the same way. `List::press` moves the cursor while the results have the keys, and
  returns `Pressed::Filter` or `Pressed::Close` when the palette must focus its filter
  line or close. `List::step` moves the cursor while a filter line has them. Each palette
  acts on those two results, and handles `<CR>`, and `<Esc>` in its filter line, in its
  own module.

## Theme and design

- **Take colours and glyphs from the theme tokens.** They live in
  `crates/agent-filetree/src/theme.rs`. Never pick a colour or glyph ad hoc in a view.
  There are two exceptions (`design/exceptions.md`). A diff drawn by the user's diff pager
  keeps its own colours except on the cursor row and where its 16-colour output follows
  `[theme.palette]`. The user's Neovim keeps its whole screen, which `ui/nvim.rs` copies.
- **Name an ANSI slot, never a hex value, and draw before `ui::draw`'s last pass.** That
  pass, `override_slots`, applies the user's `[theme.palette]` by slot, so it misses a hex
  value and anything drawn after it.
- **Draw a cursor row or a hover with `ground::lay` in `ui/ground.rs`.** Then every view's
  cursor looks the same, and all fall back to reverse video, or an underline for a hover,
  when the terminal's colours are unknown. Take the cursor's ground from
  `App::cursor_ground`, which dims it while the pane is out of focus. Call `lay` after the
  row's own styles, because it recolours what is already drawn.
- **In the tree, a coloured name or badge means the agent did it.** Draw what git, the
  disk or the user did in the text colour or an `Ink`, except a conflict and a broken
  link, which are red. The one other hue is an icon's, which says what the row is and is
  never red: `Glyphs::file_icon`, `theme::FOLDER`, `theme::SYMLINK` or
  `theme::INSTRUCTION`. On a file the agent touched, the badge takes the icon's place. A
  folder keeps its icon, in the badge's colour. Give every colour a glyph, a word or a
  weight that says the same, because `NO_COLOR` takes every colour out of the frame.
- **Take greys from `Shades::ink`, never `DarkGray`.** Each `Ink` keeps its contrast in
  every theme and on every ground, while slot 8 is a violet or a blue in some themes. In a
  view, give slot 8 only to a comment in code, because terminal themes name it for that.
- **Show a key with `keys::line` in `ui/keys.rs`, from a `Hint`.** Add the action to the
  list for its place in `src/app/key_hints.rs`, with words for a wide and a narrow pane,
  and only while the key does something there. The view then gets the user's own key, the
  click and the button on a touchscreen. For a key without words, use `keys::key`.
- **Take a key to show from `App::key_for`, never from the keymap.** While Neovim has the
  keys, most of the companion's do something else there, and `key_for` gives only one that
  works. With none, draw the rest without it. It knows who has the keys only once the page
  is laid out, so draw a view that names a key after the page.

## Snapshots

- **Give every view an insta snapshot.** Render the view to a test backend and snapshot it
  with insta, so a change to how it looks shows up in review.
