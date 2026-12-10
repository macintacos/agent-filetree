# Editing `design/`

*Audience: coding agents and contributors.*

[`design/`](../../../design/README.md) holds agent-filetree's design direction. Its entry
file, `design/README.md`, routes to `brief.md`, `tokens.md`, `patterns.md`,
`exceptions.md` and `decisions.md`, and its § Updating design/ says what goes in each.

When to edit it:

- A design pick is made, through `/taste mockup`, a review, or a change that settles how
  something looks. Record it in `decisions.md`, and update the file the pick changes.
- A token that `tokens.md` names, or a module that `patterns.md` names, is renamed or
  moved. Update the file that names it.
- A change departs from the `/taste` defaults on purpose. Add it to `exceptions.md`.

Keep `tokens.md` a set of pointers into `crates/agent-filetree/src/theme.rs`, because a
value copied there drifts from its source.

After the edit, run `mise run lint`.
