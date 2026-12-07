# Editing `docs/adr/`

*Audience: coding agents and contributors.*

`docs/adr/` holds architecture decision records: one file per decision that is hard to
reverse, surprising without context, and the result of a real trade-off.

When to add one:

- A change settles such a decision, or reverses one an earlier ADR records.

How to add one:

- Number it after the highest existing file: `NNNN-slug.md`, such as
  `0006-some-decision.md`.
- Write a `# Short title` and one to three sentences: the context, the decision and why.
  Add `## Considered Options` only when a rejected alternative is worth remembering.
- Never change an accepted ADR's text. To change a decision, add a new ADR that supersedes
  it. The only edit the old ADR takes is `Status: superseded by ADR-NNNN` frontmatter.
- Update `docs/ARCHITECTURE.md` and the governing rule file when the decision reshapes
  them.

After the edit, run `mise run lint`.
