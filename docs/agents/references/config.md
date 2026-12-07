# Editing `docs/config.md`

*Audience: coding agents and contributors.*

`docs/config.md` is the config file reference: every section, key and default, the key
actions and the key notation.

When to edit it:

- A feature adds, renames or removes a config section, key or default.
- A feature registers a key action or changes an action's default keys.
- A feature a Read by cell names lands, so the cell names its module instead.

How to edit it:

- Keep the `## Defaults` block equal to the code's defaults: `main.rs`'s
  `the_documented_config_is_the_default` loads it and compares.
- Give every key a `## Keys` row and every key action a `## Key actions` row with its
  default keys. No test checks the tables.

After the edit, run `mise run lint`.
