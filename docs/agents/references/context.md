# Editing `CONTEXT.md`

*Audience: coding agents and contributors.*

`CONTEXT.md` is the domain glossary: the terms agent-filetree's code and docs use, each
with a short definition and the words to avoid.

When to edit it:

- A change coins a term that is specific to this project.
- A term's meaning shifts, or a second word starts to compete with it.

How to edit it:

- Write each entry as `**Term**:` followed by one or two sentences on what it is, then an
  `_Avoid_:` line naming the competing words.
- Add only terms specific to this project, not general programming concepts.
- Put the entry under the `###` group it fits.
- Rename the term in code and docs in the same change when you replace it.

rumdl joins each entry into one paragraph when you run `mise run format`. That's expected.
After the edit, run `mise run lint`.
