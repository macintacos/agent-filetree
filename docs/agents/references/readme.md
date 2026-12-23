# Editing `README.md`

*Audience: coding agents and contributors.*

`README.md` is the repo's front page: what agent-filetree is, a link to the user guide
that nobody can miss, the requirements, the three install steps, and links to everything
else.

When to edit it:

- What the project is or who it is for changes.
- A requirement or one of the three install steps changes.
- The OpenCode version the companion is tested against changes.
- A doc it links to moves or is renamed.

How to edit it:

- Keep it to about a screen of text. Anything a reader needs only after installing goes in
  a page under `docs/`: see
  [One home for each fact](../documentation-rules.md#one-home-for-each-fact).
- Keep the link to `docs/guide.md` above the picture.
- Keep contributor setup in `CONTRIBUTING.md` and `docs/DEVELOPMENT.md`, and design in
  `docs/ARCHITECTURE.md`.
- Its picture is the guide's first one: see [guide](guide.md).

After the edit, run `mise run lint`.
