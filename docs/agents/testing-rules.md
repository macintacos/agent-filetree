# Testing rules

*Audience: coding agents writing tests, fixtures or test servers.*

These rules govern every test in the repo, the fixtures under `tests/fixtures/` at the
repo root, and the servers tests run against.

## Fixtures

- **Scrub every fixture.** A recorded fixture holds no home paths, user names, hostnames
  or other personal details. `mise run preflight` scrubs every file under
  `tests/fixtures/`. It reads personal patterns from `.scrub-patterns` at the root of the
  main checkout, which is gitignored, so the patterns never land in the repo.
- **Build git fixtures with the shared builder.** `fixture_repo()` in
  `crates/agent-filetree/tests/it/support.rs` makes a scratch git repo with a rename;
  untracked, ignored and conflicted files; a binary; a PNG; a file over 1 MB; and good and
  broken symlinks. Reuse it, and extend it when a test needs a state it lacks, rather than
  building another.
- **Replay the tool recordings in `tools_project()`.** In the same `support.rs`, it makes
  a git worktree that holds the files `tools-hooks.jsonl` and `tools-events.jsonl` name.
  Use it when a test checks which files a shell command or an unknown tool lights, because
  only files that exist light.
- **Resolve records with `on_empty_disk()` when no file matters.** It turns an agent's
  records into Activity as if the disk held nothing, so a file that lights only when it
  exists drops out, and so does a record that only adds such files. Use it to check the
  rest of a call, such as its phase, its error and the paths that need no lookup.
- **Spawn `git` only through `support::git`.** Start a shell, or any program but the
  companion that may run git, through `support::isolated_command`. When the code under
  test takes only a program to run, give it a script that `support::write_script` writes
  from such a command. Git hooks export `GIT_DIR`, and hk's `pre-push` runs the tests
  inside one. Both helpers strip every inherited `GIT_*` variable, so a test never writes
  to the real repo.
- **In `crates/xtask`, spawn `git` only through its own `support::git`.** Its tests can't
  import the companion's helpers, so `crates/xtask/tests/it/support.rs` holds its own
  `git` and the docs-map and scrub fixtures.
- **Put examples in unit tests, not doctests.** `xtask test`'s `rust` target runs
  cargo-nextest, which runs no doctests.

## Snapshots

- **Snapshot views with insta.** Render each view with ratatui's `TestBackend` and
  snapshot it with insta, Rust's snapshot-testing crate. `crates/agent-filetree/src/ui.rs`
  shows the pattern and keeps its snapshots in `src/snapshots/`. Review a changed snapshot
  as you would changed code.

## Neovim in tests

- **Run a real `nvim`, in folders of the test's own.**
  `crates/agent-filetree/tests/it/nvim.rs` starts one through `nvim::Link`, with the four
  `XDG_*_HOME` folders in a temporary one, so a test never reads or writes the user's
  setup. The `test` and `preflight` tasks have mise install the version they name. Test
  what only Neovim can answer there, such as whose key wins; test what `App` makes of its
  news in `crates/agent-filetree/src/app/nvim.rs`, with no `nvim`.
- **Wait for what the screen shows, never for a time.** Neovim draws in its own time, and
  plugins, prompts and the machine's load change it.

## OpenCode in tests

- **Replay streams through the fake SSE server.** Adapter tests replay a recorded
  server-sent events (SSE) stream from `tests/fixtures/opencode/` through `FakeOpenCode`
  in `crates/agent-filetree/tests/it/support.rs`, rather than calling a live OpenCode.
  `FakeOpenCode::push` sends a live event mid-test, `FakeOpenCode::hold_route` holds the
  next answer for one route until its sender sends or drops, `FakeOpenCode::calls` returns
  each authorized request as a `Call { method, target, body }` (PUT and DELETE are
  answered with 204), and `support::family`, `settled` and `info` build its session
  routes.
- **Fake the reporter with `FakeReporter`.** Focus tests serve the pane's Focus from
  `FakeReporter` in the same `support.rs`, rather than a live reporter socket.

## Live OpenCode tests

- **Run them inside the sandbox.** Run every live test inside
  `mise run try sandbox -- <command>`, because the sandbox isolates config and state and
  deletes its sessions on teardown.
- **Keep them local.** Add them to the `opencode` target of `xtask test`
  (`mise run test opencode`), in `crates/xtask/src/harness/opencode/live_test.rs`, never
  to its default targets, `preflight` or a git hook, because CI has no OpenCode and no
  model credentials.
- **Drive turns with `try turn`.** Spend one cheap-model turn per check, with a tiny
  prompt, because every turn costs money and time.
- **Run every client from `$OPENCODE_SANDBOX_DIR`.** Teardown deletes only the sessions
  under it; a session made elsewhere stays in your OpenCode database.
- **Keep the password out of output and fixtures.** The service file and the command's env
  hold it, and fixtures are public.
- **Mark live Rust tests `#[ignore]`.** Give the attribute a reason, read the sandbox from
  `OPENCODE_SANDBOX_SERVICE_FILE`, and add it to `LIVE_TESTS` in
  `crates/xtask/src/harness/opencode/live_test.rs`, which runs it with
  `--ignored --exact`, so `cargo test` and CI skip it.
- **Keep the Claude Code live tests ignored too.** Each is `#[ignore]`d, and
  `crates/xtask/src/harness/claude.rs` sets its variables and runs it
  (`mise run test claude`): `lifecycle::follows_a_live_claude_code_session` reads
  `AGENT_FILETREE_CLAUDE_STATE_HOME`, `AGENT_FILETREE_CLAUDE_PANE` and
  `AGENT_FILETREE_CLAUDE_READY`, and `claude_context::writes_the_context_for_a_live_turn`
  reads `AGENT_FILETREE_CLAUDE_STATE_HOME`, `AGENT_FILETREE_CLAUDE_SESSION`,
  `AGENT_FILETREE_CLAUDE_PROJECT`, `AGENT_FILETREE_CLAUDE_SELECTED` and
  `AGENT_FILETREE_CLAUDE_OWNER_PID`.
