# Editing `docs/README.md`

*Audience: coding agents and contributors.*

`docs/README.md` is the index of `docs/`: a table that sends each reader to the doc for
what they came to do.

When to edit it:

- A doc under `docs/` that serves a new reader task is added, or a doc a row links is
  removed or renamed.
- A doc's purpose changes, so its row no longer describes it.

How to edit it:

- Give each reader task one row: the task a reader came with, and a relative link to the
  doc that serves it.

After the edit, run `mise run lint`.
