# Rust rules

*Audience: coding agents changing the Rust crates.*

These rules govern every change under `crates/`: the agent-agnostic model in
`crates/core`, the companion binary in `crates/agent-filetree`, and the internal CLI
behind the mise tasks in `crates/xtask`.

## Module seams

- **Keep `crates/core` free of I/O.** The core is the agent-agnostic model, built from the
  normalized events it consumes: Activity and Gap from each agent's adapter, and Focus
  from each agent's reporter. It depends on no async runtime, filesystem-watching, network
  or terminal crate, so it can be tested with plain values.
- **Put adapters at the edge.** Code that talks to an agent, such as the OpenCode adapter
  reading the server's event stream or the Claude Code follower tailing the session file,
  turns what it hears into core events, and both send through the `follow` seam. Nothing
  agent-specific reaches the core.
- **Build the UI on top.** The terminal UI in `crates/agent-filetree` reads the core's
  model and renders it. It never parses agent events itself.

## Clocks and I/O

- **Pass in clocks and I/O.** A function that needs the time, a file, a socket or a
  process takes it as a parameter. Tests then supply a fixed clock and in-memory input
  instead of staging the real world.

## The UI loop

The UI loop is the companion's main loop: it reads input and events, updates the model,
and draws each frame.

- **Do no blocking work on the UI loop.** Reading files, scanning folders, running git and
  waiting on the network happen off the loop, which receives their results as messages. A
  blocking call freezes the tree while the agent works.
- **Listing shown folders may run on the loop.** `Tree::expand`, `reveal`, `sift`,
  `expand_all` and `relist` call `Fs::read_dir` synchronously so `reveal` can return a row
  and the watcher's batches list each changed folder that shows; recursive walks go
  through `Scanner`.
- **Listing the folders a running command changed may run on the loop.**
  `App::light_on_disk` in `app/on_disk.rs` lists each folder under the root that the
  watcher saw change since the last frame, shown or not, to tell files from folders. It
  lists none when there are more than `FOUND_LIMIT` (200).
- **Reading ignore rules may run on the loop.** `App::note_ignored` in `app/ignored.rs`
  reads the `.gitignore` in each folder above a path that the agent touched, that changed
  on disk or that a prompt named, up to its repo's top, and the repo's `info/exclude`.
  `App::keep_ignored` does the same at each read of git, for the paths it found ignored.
  `IgnoreRules` reads each file once for each batch of paths, and `note_ignored` judges a
  path once between two reads of git. Nothing caps the number of folders read. None is
  needed, because the topmost ignored folder settles the answer for all in it, so a build
  that fills one adds no reads inside it. Waiting for git instead would let a frame open
  an ignored folder.
- **Resolving edited paths may run on the loop.** `OutsideWrites::record` resolves each
  path an edit names, up to 2,000 calls each time a session's history loads, and `follow`
  looks for a `.git` in each folder above a new session's directory. When a session starts
  or reaches a new worktree, `follow` also reads a `.git` file and a `commondir` file, and
  a worktree that joins the project resolves the recorded paths again.
  `App::note_agent_directory` canonicalizes a call's directory when it differs from the
  last one, up to once per call of a history that loads. The `ponytail:` note on `record`
  names the move into `follow::forward`'s `spawn_blocking` if it ever stalls the UI.
- **Finding and naming the project may run on the loop.** `App::note_project` in
  `app/git.rs` looks for a `.git` in the root and each folder above it, then reads the
  project's `.git` file and a `commondir` file, on each re-root and on each read of git
  that changes what is shown. Both files are small. `main.rs` also calls it once before
  the loop starts.
- **Finding the companion's own checkout may run on the loop.** `checkout_of` in
  `app/rebuild.rs` tries to read one small manifest in each folder above the agent's
  directory, once per press of `R`.
- **Waiting for a tap's release may hold up the loop.** `flow_for_gesture` in
  `event_loop.rs` waits up to `TAP_SPAN` (25 ms, less than a frame) after each left press
  on a touchscreen, to tell a finger's tap from a mouse's click. In Rex it also waits
  after a left press on a computer that no move to its cell came before, because that may
  be the first touch from a phone or a tablet.
- **Always restore the terminal.** Every exit path, including errors and panics, calls
  `ratatui::try_restore()` so the user's shell gets its normal mode back. Never
  `restore()`, which panics once the pane is gone.
