# Editing `docs/ARCHITECTURE.md`

*Audience: coding agents and contributors.*

`docs/ARCHITECTURE.md` is the system map. It has one section per component, and each
section names the component's module or the phase it lands in.

When to edit it:

- A change adds a crate, a plugin or another component.
- A change moves a component, changes what it talks to, or lands a component the map lists
  as planned.

How to edit it:

- Keep edits small and append-only. Add or extend your own component's section, and leave
  the other sections as they are. The epic lands as stacked PRs, so a rewrite here
  conflicts with every PR above yours.
- Name each new crate (`crates/<name>`) and plugin (`plugins/opencode/<name>`, or
  `plugins/<name>` for a Claude Code plugin) literally: `mise run preflight` fails until
  the map names every one.

After the edit, run `mise run preflight`.
