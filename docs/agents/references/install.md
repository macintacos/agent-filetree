# Editing `docs/install.md`

*Audience: coding agents and contributors.*

`docs/install.md` is everything about installing that the README's three steps leave out:
installing without mise, `PATH`, upgrading, what `agent-filetree setup` does, each plugin
and registering it by hand, what the Claude Code hook records, and troubleshooting.

When to edit it:

- What `agent-filetree setup` checks, asks or writes changes.
- How a plugin is registered, or what it does, changes.
- `agent-filetree hook` records something new, or stops recording something.
- An error message that § Troubleshooting quotes changes.
- The names of the release's files change in `.github/workflows/release.yml`.

How to edit it:

- Leave the requirements and the three steps to `README.md`, and plugin options to
  `docs/config.md`.
- Keep § From a clone where it is, or change the link `check_release` prints in
  `crates/agent-filetree/src/setup.rs` with it.
- Head a troubleshooting entry with the words the user sees.

After the edit, run `mise run lint`.
