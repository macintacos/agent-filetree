# Editing `docs/config.md`

*Audience: coding agents and contributors.*

`docs/config.md` is the config file reference: every section, key and default, the
palette, remapping keys and the key notation, the kinds of call, and both plugins'
options.

When to edit it:

- A feature adds, renames or removes a config section, key or default.
- A plugin option is added, renamed or changes its default.
- A feature registers a key action or changes an action's default keys.
- A feature named in a Read by cell lands: change that cell to the feature's module.

How to edit it:

- Keep the `## Defaults` block equal to the code's defaults: `main.rs`'s
  `the_documented_config_is_the_default` loads it and compares.
- Give every key a `## Config keys` row, and every key action a `[keymap]` entry in
  `## Defaults`. `main.rs`'s `every_action_has_a_documented_default` fails when an action
  has no entry; nothing checks the `## Config keys` table.
- Change `docs/reference.md` § Keys in the same change as a key action.

After the edit, run `mise run lint`.
