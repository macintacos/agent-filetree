# Editing `docs/guide.md`

*Audience: coding agents and contributors.*

`docs/guide.md` is the user guide, for someone who has never used the companion: a
recommended setup, how to read the tree, and a walkthrough of each common task. The reader
follows it with the companion running beside them.

When to edit it:

- A key, a message, a default or a question from `agent-filetree setup` that a step names
  changes.
- What a step makes happen changes.
- A task becomes common enough that most users meet it: add a walkthrough and its row in
  the table at the top.
- A change makes one of its pictures wrong.

How to edit it:

- Run the companion and follow each step you change. `AGENTS.md` § Verifying changes says
  how a coding agent starts one without touching the user's own setup.
- Give a step what to do, then what the reader sees. Leave out the exceptions, and link to
  the section of `docs/behaviour.md` that has them.
- Write each key as `<kbd>…</kbd>`, and only keys that way. `main.rs`'s
  `the_guide_names_each_key_by_its_default` fails when a key there is not the default key
  of the action its `GUIDE_KEYS` table names for it, and when the table and the guide name
  different keys.
- Keep it short. A fact to look up goes in `docs/reference.md`.

Its pictures are in `docs/images/`, each in a dark and a light version that `<picture>`
picks between by the reader's theme. They show a made-up project, `orbit`, in a pane 34
columns wide:

- `live-dark.gif` and `live-light.gif`, also in `README.md`: one agent turn, with no key
  pressed. The agent searches with `rg`, reads `session.rs` with `sed -n` and edits it,
  creates `refresh.rs`, reads and edits `middleware.rs` in quick succession, runs a test
  that fails, corrects `session.rs` with `sed -i`, then runs one that passes.
- `peek-dark.png` and `peek-light.png`: the tree after a turn, then `w` and `l`, so a peek
  is open on the first change of `middleware.rs`.
- `activity-dark.png` and `activity-light.png`: a `cargo test` that fails with exit code
  101, then `zM`, `A` and `<C-w>j`, so the feed's cursor is on the failed call.

The text calls edited files yellow, so take a light picture in a terminal theme whose
yellow looks yellow.

When one is wrong, take it again from a running companion, or remove it with its caption.
Replace both versions, and rewrite the `alt` text to say what the new one shows. Make a
GIF from lossless frames, such as those of a `vhs` tape whose `Output` is a folder,
because the noise of a video's compression makes it larger and its colours wrong. Keep the
six under 1.5 MB together. The repo is public, so show no home path, user name or
hostname, and strip the metadata with `magick <file> -strip <file>`.

After the edit, run `mise run lint`.
