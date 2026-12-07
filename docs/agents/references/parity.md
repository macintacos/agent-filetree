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
  file's preamble defines them. For a setting, update the bold word that starts its
  Decision cell to match.
- Keep the Owner cell's post-MVP issue linked while any part of the row is still deferred.
- When the row ships in full, replace `post-MVP ([EXC-NNNN](…))` with the shipping issue's
  linked id, and drop the note after the Final word if the companion cell now says it.
- Name the row in your PR body, by row id such as `F14`.

Run `mise run lint` after the edit.
