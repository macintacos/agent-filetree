# Editing `docs/reference.md`

*Audience: coding agents and contributors.*

`docs/reference.md` is what a user looks up: how to open and close the tree, every key
action in groups, counts, the mouse and the header's toggles, what each sign and colour
means, the corner's messages, the command line, and the files the companion uses.

When to edit it:

- A feature registers a key action, or changes an action's default keys, group or
  description.
- What a count, a click, a drag or the wheel does changes.
- A sign, a badge, a colour or a message in the corner changes, or is added.
- A flag, a subcommand or a file's path changes.

How to edit it:

- State facts in tables and lists. Put rules, exceptions and reasons in
  `docs/behaviour.md`, and link there.
- Give every key action a `| Keys | Does | Action |` row under its group's heading, and a
  row on the keys sheet, in `SHEET` or `REVIEW_SHEET` in `app/help.rs`. The doc's row
  holds its default keys in backticks, its `description` from the code verbatim, and its
  name in backticks as the last cell. `main.rs`'s `every_action_is_in_the_reference` fails
  when an action has no row, more than one row, or a row whose keys or description differ
  from the code, or when the doc has more or fewer action rows than there are actions; it
  doesn't check the order or the headings.
- Start no other table row with a backticked cell: the test counts those rows as key
  actions.
- Add the action's default to `docs/config.md` § Defaults in the same change.
- Search `docs/behaviour.md` and `docs/guide.md` for a key you change: both name keys in
  their text, and no test reads `docs/behaviour.md`.

After the edit, run `mise run lint`.
