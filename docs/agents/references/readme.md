# Editing `README.md`

*Audience: coding agents and contributors.*

`README.md` is the repo's front page and user guide: what agent-filetree is, how to
install it and register its plugins, how to try it, every key, every config key, and
troubleshooting.

When to edit it:

- What the project is or who it is for changes.
- An install, plugin registration or try-it step changes.
- A feature registers a key action, or changes an action's default keys, group or
  description.
- A feature adds, renames or removes a config key.
- An error message that `## Troubleshooting` quotes changes.
- The OpenCode version the companion is tested against changes.
- A doc it links to moves or is renamed.

How to edit it:

- Keep contributor setup in `CONTRIBUTING.md` and `docs/DEVELOPMENT.md`, and design in
  `docs/ARCHITECTURE.md`.
- Keep `## Keys` the same rows as `docs/keys.md`, in the `?` overlay's groups and order.
  `main.rs`'s `the_readme_lists_the_keys_doc_rows_in_order` fails when the README's action
  rows differ from `docs/keys.md`'s, order included.
- Start no other table row with a backticked cell: the test counts those rows as key
  actions.
- Link every config key to `docs/config.md`.

After the edit, run `mise run lint`.
