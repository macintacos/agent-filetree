# Development

This guide covers setting up the repo, running its checks, and trying the companion
against a private OpenCode server. The repo uses mise for tools and tasks, and hk for
linters, formatters and git hooks.

## Setup

Install mise, then run from the repo root:

```bash
mise trust
mise run setup
```

`mise run setup` installs the pinned tools, registers the git hooks, fetches the Rust
crates with `cargo fetch --locked`, and runs `bun install --frozen-lockfile` in each
plugin under `plugins/opencode/`.

## Tasks

| Task | What it runs |
| --- | --- |
| `mise run check` | `setup`, then `docs-map`, `lint` and `test`; run it before you open a PR |
| `mise run lint` | every linter, through `hk check --all` |
| `mise run format` | every formatter, through `hk fix --all --no-stage` |
| `mise run test` | the Rust and Bun test suites, then `docs-map-test` |
| `mise run docs-map` | checks every doc is on the doc landscape and every crate and plugin is named in `docs/ARCHITECTURE.md` |
| `mise run docs-map-test` | the docs-map check's own tests |

## Running against a private OpenCode server

Never run the companion or a test against your shared OpenCode service. Use a private
`opencode serve` instead. EXC-2453 adds a harness that starts one, writes a service file
for it, and keeps its password out of the output.

The companion will read the default service file,
`${XDG_STATE_HOME:-~/.local/state}/opencode/service.json`. EXC-2458 and EXC-2467 add a
`--service-file <path>` flag that points it at the harness's file instead.

## Loading the plugins

OpenCode loads the reporter, a TUI plugin, from the `plugins` list in your global
`cli.json` or in `OPENCODE_CLI_CONFIG_CONTENT`. To try this repo's reporter without
editing your global `cli.json`, set that variable to a config that lists its directory.
The EXC-2453 harness sets it for you. To set it by hand, set it for one command only and
start a standalone TUI, so it never attaches to your shared service:

```bash
OPENCODE_CLI_CONFIG_CONTENT='{"plugins":["/path/to/agent-filetree/plugins/opencode/reporter"]}' opencode --standalone
```

Run only an `opencode` CLI whose version matches your shared service's.

The guards plugin is a server plugin, so the private server loads it from the `plugins`
list in its `opencode.jsonc`, as a directory path.

## Fixtures

EXC-2455 adds test fixtures under `tests/fixtures/` at the repo root. They are recorded
from real sessions, so scrub every one of home paths, user names, hostnames and other
personal details before you commit it. EXC-2455 adds a scrub check to `mise run check`. It
reads your personal patterns from a gitignored local file.
