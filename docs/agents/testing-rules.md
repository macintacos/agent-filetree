# Testing rules

*Audience: coding agents writing tests, fixtures or test servers.*

These rules govern every test in the repo, the fixtures under `tests/fixtures/` at the
repo root (added by EXC-2455), and the servers tests run against.

## Fixtures

- **Scrub every fixture.** A recorded fixture holds no home paths, user names, hostnames
  or other personal details. EXC-2455 adds a scrub check to `mise run check`. It reads its
  personal patterns from a gitignored local file, so the patterns never land in the repo.

## Snapshots

- **Snapshot views with insta.** Render each view with ratatui's `TestBackend` and
  snapshot it with insta, Rust's snapshot-testing crate (EXC-2467). Review a changed
  snapshot as you would changed code.

## OpenCode in tests

- **Replay streams through the fake SSE server.** Adapter tests replay a recorded
  server-sent events (SSE) stream through the fake server EXC-2458 adds, rather than
  calling a live OpenCode.
- **Run live tests against a private `opencode serve`.** Start it through the EXC-2453
  harness. Never use the shared OpenCode service.
