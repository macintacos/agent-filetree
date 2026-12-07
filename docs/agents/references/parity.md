# Editing `docs/parity.md`

*Audience: coding agents and contributors.*

`docs/parity.md` is the parity checklist: what the companion keeps of
claude-code-filetree's behaviour, one row per feature and setting, with each row's final
status and owning issue.

When to edit it:

- Your PR ships a deferred row, or part of one.
- Your PR changes what a shipped row does.

How to edit it:

- Set the row's Final cell to **done**, **adapted**, **dropped** or **deferred**, as the
  file's preamble defines them.
- Keep the Owner cell's post-MVP issue linked while any part of the row is still deferred.
- Name the row in your PR body, by row id such as `F14`.

Run `mise run lint` after the edit.
