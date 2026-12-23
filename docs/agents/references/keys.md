# Editing `docs/keys.md`

*Audience: coding agents and contributors.*

`docs/keys.md` is the keymap reference for people using the companion: every key action in
groups, then the keys of counts, the search prompt, the `?` and `g/` palettes, the jump
picker, the feed, the mouse and OpenCode's toggle, what naming a file in a prompt does,
and the count in OpenCode's sidebar.

When to edit it:

- A feature registers a key action, or changes an action's default keys, group or
  description.
- A feature adds or changes the keys of a prompt, a palette, a list or mode, or the mouse.

How to edit it:

- Give every key action a `| Keys | Does | Action |` row under its group's heading, and a
  row on the keys sheet, in `SHEET` in `app/help.rs`. The doc's row holds its default keys
  in backticks, its `description` from the code verbatim, and its name in backticks as the
  last cell. `main.rs`'s `every_action_is_in_the_keys_docs` fails when an action has no
  row, more than one row, or a row whose keys or description differ from the code, or when
  the doc has more or fewer action rows than there are actions; it doesn't check the order
  or the headings.
- Start no other table row with a backticked cell: the test counts those rows as key
  actions.
- Change `docs/config.md` § Key actions and `README.md` § Keys in the same change.
- Change the same keys in `docs/config.md`'s prose in the same change: § Key actions'
  closing paragraphs (counts), § Marks, copying and the mouse, § Jumping to a recent
  folder, § Name search and § Content search.
- Link the key notation in `docs/config.md`; don't repeat it.

After the edit, run `mise run lint`.
