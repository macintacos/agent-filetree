# Editing `docs/parity.md`

*Audience: coding agents and contributors.*

`docs/parity.md` is the parity checklist: what the companion keeps of
claude-code-filetree's behaviour, one row per feature and setting, with each row's owning
issue.

When to edit it: never, from a feature issue, except EXC-2469's Settings Decision column.
Issues don't edit this file as they land.

What to do instead:

- Name the rows your PR satisfies in its PR body, by row id such as `F14`.
- EXC-2497 consolidates parity once: it ticks the Done column and sets every row's final
  status in one pass.

Only EXC-2497, EXC-2469 (the Settings table's Decision column), or an issue that changes
the checklist's scope itself, edits the file. Run `mise run lint` after such an edit.
