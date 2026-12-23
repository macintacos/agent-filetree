# Plugins install from the release tag

`agent-filetree setup` registers each plugin from the Git tag of the binary that runs it,
so `setup` always leaves them at the binary's version. The Claude Code plugin runs
`agent-filetree hook` before every tool call and blocks the call when that fails, so a
plugin newer than its binary can block every call. Upgrading therefore takes two steps:
upgrade the binary, then run `setup` again to move the plugins to its tag. Between them
the plugins are older than the binary, never newer.

## Considered Options

- **npm packages:** rejected because they would add a second registry to publish to and
  keep at the binary's version. OpenCode and Claude Code both install from a Git tag.
- **Following `main`:** rejected because the plugins would then change without the binary,
  which is how a plugin gets ahead of it.
