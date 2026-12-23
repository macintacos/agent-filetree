# Editing `docs/behaviour.md`

*Audience: coding agents and contributors.*

`docs/behaviour.md` says what each part of the companion does, exactly: following the
agent, the tree, marks and guards, the peek, the page, the look, the searches, the jump
picker, the feed, the keys sheet, the header and the footer. Users read it when the
companion surprises them, and agents before they change a part.

When to edit it:

- What a key, a click, a prompt, a palette or a view does changes.
- A limit or a time changes, such as how long the shimmer runs or how many hits a search
  keeps.
- A message in the footer changes. The corner's words are in `docs/reference.md`.

How to edit it:

- Change the part's own section. Add a section only for a new part.
- Give the rule first, then the exceptions as bullets.
- Leave lists of keys, clicks and signs to `docs/reference.md`, and settings to
  `docs/config.md`. Name a key here only to say what it does in detail.
- No test reads this page, so check each sentence you change against the code or the
  running companion.

After the edit, run `mise run lint`.
