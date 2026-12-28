# Editing `docs/DEVELOPMENT.md`

*Audience: coding agents and contributors.*

`docs/DEVELOPMENT.md` is the contributor guide: setup, the mise tasks, running against a
private OpenCode server, loading the plugins, fixtures, and cutting a release.

When to edit it:

- A mise task is added, removed, renamed or changes what it runs.
- A flag, environment variable or harness a contributor uses changes.
- `.github/workflows/release.yml`, `.github/workflows/ci.yml`, `xtask release-notes`,
  `xtask release`, `scripts/bump_version.py`, or `check_release` in
  `crates/agent-filetree/src/setup.rs` changes what § Cutting a release says about it.
- A piece the guide names as forthcoming lands: describe it as it now works.

How to edit it:

- Give commands a contributor copies in code blocks, with placeholder paths, never a real
  home directory.
- Keep `AGENTS.md`'s `## Verifying changes` list in step with the tasks named here, and
  `CONTRIBUTING.md` with the ones it names.

After the edit, run `mise run lint`.
