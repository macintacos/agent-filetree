# Editing `AGENTS.md`

*Audience: coding agents and the maintainers of their rules.*

`AGENTS.md` is the entry file every coding agent loads before it changes the repo. Claude
Code loads it natively, so the repo has no `CLAUDE.md`. It holds the rules every change
needs, the verify commands, a `## Routing` fence that loads each rule file, and the rule
for keeping docs current.

When to edit it:

- A new rule applies to every change, whatever area it touches.
- A rule file is added, removed or renamed: update its exit and `Load` step in
  `## Routing`.
- A mise task named under `## Verifying changes` is added, removed or renamed.

How to edit it:

- Put a rule that applies to one area in that area's rule file, not here. A new area's
  rules stay here until they need a file of their own.
- Keep the `router` fence a checklist: one exit per rule file and one for the docs router,
  each leading to a `Load docs/agents/<file>.md` step, all ending at `edit!`.

After the edit, run `mise run preflight` and `mise run lint`.
