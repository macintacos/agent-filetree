# Editing `docs/keys.md`

*Audience: coding agents and contributors.*

`docs/keys.md` is the keymap reference for people using the companion: every key action
under the `?` overlay's groups, then the keys of counts, prompts, the jump picker, the
content-search hits list, the feed, the mouse and OpenCode's toggle.

When to edit it:

- A feature registers a key action, or changes an action's default keys, group or
  description.
- A feature adds or changes the keys of a prompt, picker, list or mode, or the mouse.

How to edit it:

- Give every key action a `| Keys | Does | Action |` row under its group's heading, in the
  overlay's order: its default keys in backticks, its `description` from the code
  verbatim, and its name in backticks as the last cell. `main.rs`'s
  `every_action_is_in_the_keys_docs` fails when an action has no row, or its row lacks the
  description or a default key; it doesn't check the order or the headings.
- Never end a row outside the action tables with an action's name in backticks: the test
  takes the first row whose last cell is that name as the action's row.
- Change `docs/config.md` § Key actions and `README.md` § Keys in the same change.
- Link the key notation in `docs/config.md`; don't repeat it.

After the edit, run `mise run lint`.
