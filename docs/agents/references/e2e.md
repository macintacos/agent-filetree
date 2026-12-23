# Editing `docs/e2e.md`

*Audience: coding agents and contributors.*

`docs/e2e.md` is the end-to-end hand check: a script a person runs against a real OpenCode
session on a scratch repo, covering what only a person can confirm across the whole
companion.

When to edit it:

- A feature changes a key, message or behaviour a step names.
- A feature adds a user-visible behaviour only a person can confirm: add a step, or extend
  one.

How to edit it:

- Give each step a `##` heading, then what to do and what to look for.
- Take keys from `docs/reference.md` and messages from the code, verbatim.
- Never run it yourself: it runs against the user's shared OpenCode service, because the
  reporter starts the companion without `--service-file`, and `AGENTS.md` forbids agents
  from touching that service.

After the edit, run `mise run lint`.
