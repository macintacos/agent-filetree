# Contributing

*Audience: people changing agent-filetree's code or docs.*

This page gets you set up and points you onward. If you want to use the companion, start
at the [user guide](docs/guide.md). [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) is the full
development guide, and coding agents start at [AGENTS.md](AGENTS.md).

## Setup

You need [mise](https://mise.jdx.dev) and [rustup](https://rustup.rs).
`rust-toolchain.toml` pins Rust, and `mise.toml` pins everything else. Trust the repo's
mise config, because mise won't run a cloned repo's tasks until you do. Then install the
tools, the git hooks, and the Cargo and Bun dependencies:

```bash
mise trust
mise run setup
```

## Try your change

In a Rex pane, from the clone, one of these builds the companion and starts an agent with
its plugin loaded for that session only. They install nothing and write no config. Then
type `/filetree`:

```bash
mise run try tui            # OpenCode, on your usual OpenCode service
mise run try tui -t claude  # Claude Code
```

[Try it](docs/DEVELOPMENT.md#try-it) says how to run them in another project, and what to
do without mise. The OpenCode one is for a person: a coding agent runs it against the
sandbox, as [AGENTS.md](AGENTS.md#verifying-changes) says.

## Everyday tasks

- `mise run preflight` runs everything CI runs except the docs gate, formatting files as
  it goes. Run it before you push, and commit what it changed. The docs gate is a PR check
  that fails when a change to something a user sees leaves the pages that describe it
  alone, and names those pages; [AGENTS.md § The docs gate](AGENTS.md#the-docs-gate) has
  the local command and the `docs-not-needed` label.
- `mise run format` applies every formatter.
- `mise run lint` runs every linter, and no formatter.
- `mise run test` runs the Rust and Bun test suites and the try task's own tests.

Apart from `try tui`, never run tests, experiments or manual checks against your shared
OpenCode service, the long-running server your own sessions connect to.
`mise run try sandbox` starts a private one; see
[Running against a private OpenCode server](docs/DEVELOPMENT.md#running-against-a-private-opencode-server).

The full task catalog, private OpenCode servers and fixtures are in
[docs/DEVELOPMENT.md](docs/DEVELOPMENT.md).

## Going deeper

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md): how the companion's parts fit together.
- [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md): tasks, private servers, logs and fixtures.
- [docs/README.md](docs/README.md): the index of every doc, by reader task.
- [CONTEXT.md](CONTEXT.md): the terms the code and issues share.
- [AGENTS.md](AGENTS.md): the rules coding agents follow, and which rule file a change
  needs.
