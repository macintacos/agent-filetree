# Editing `docs/config.md`

*Audience: coding agents and contributors.*

`docs/config.md` is the config file reference: every section, key and default, the key
actions, the key notation, and the Claude Code plugin's options.

When to edit it:

- A feature adds, renames or removes a config section, key or default.
- A plugin option is added, renamed or changes its default.
- A feature registers a key action or changes an action's default keys.
- A feature named in a Read by cell lands: change that cell to the feature's module.

How to edit it:

- Keep the `## Defaults` block equal to the code's defaults: `main.rs`'s
  `the_documented_config_is_the_default` loads it and compares.
- Give every key a `## Config keys` row and every key action a `## Key actions` row with
  its default keys. `main.rs`'s `every_action_is_documented` fails when an action has no
  `## Key actions` row or no `[keymap]` entry in `## Defaults`; nothing checks the
  `## Config keys` table.
- Change `docs/keys.md` and `README.md` § Keys in the same change as a key action.

After the edit, run `mise run lint`.
