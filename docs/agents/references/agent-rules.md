# Editing the rule files in `docs/agents/`

*Audience: coding agents and the maintainers of their rules.*

The rule files hold the rules for one area of the repo each: `rust-rules.md`,
`tui-rules.md`, `opencode-integration.md` and `testing-rules.md`. An agent loads a rule
file through `AGENTS.md`'s `## Routing` fence before it edits that area.

When to edit one:

- A change settles a rule for its area, such as a seam, a hook or a test convention.
- A rule turns out wrong: fix it in the same change that shows it.
- An area's rules outgrow `AGENTS.md`: move them into a new rule file.

How to edit one:

- Add only rules a decision or a merged change has settled. No guesses and no empty
  sections.
- Follow the file's shape: a title, an `*Audience:*` line, one paragraph naming the paths
  it governs, then `##` groups of bullets that open with the rule in bold and follow with
  why.
- Adding, removing or renaming a rule file also updates its exit in `AGENTS.md` and its
  bullet in `docs/agents/documentation-rules.md`. Every rule file's bullet links this
  pointer.

After the edit, run `mise run docs-map` and `mise run lint`.
