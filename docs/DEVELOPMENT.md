# Development

This guide covers setting up the repo, running its checks, trying the companion on your
own OpenCode and Claude Code sessions, and running it against a private OpenCode server.
The repo uses mise for tools and tasks, and hk for linters, formatters and git hooks.

## Setup

Install mise and rustup, then run from the repo root:

```bash
mise trust
mise run setup
```

`mise run setup` builds `xtask`, installs the pinned tools, registers the git hooks,
fetches the Rust crates with `cargo fetch --locked`, and runs
`bun install --frozen-lockfile` in each Bun package under `plugins/`. Rust comes from
rustup, not mise: the first `cargo` call in the repo, the one that builds `xtask`,
installs the toolchain `rust-toolchain.toml` pins.

## Try it

To run the companion beside your own OpenCode sessions, run this from the repo root in a
Rex pane:

```bash
mise run try tui
```

It builds the companion with cargo, the same build `try tui -t claude` runs, then starts
an OpenCode TUI on your shared service with this repo's reporter loaded through
`OPENCODE_CLI_CONFIG_CONTENT` and the build's directory first on the TUI's `PATH`, so
`/filetree` with the reporter's default `command` runs the build, never the
`agent-filetree` you installed. It installs nothing and writes no config, and the shared
service never reads the CLI config, so the service is neither reconfigured nor restarted.
In the TUI, `/filetree` or `<leader>d` opens the companion in a split beside it. `try`
refuses to run, before building, when your `opencode` CLI's version differs from the
shared service's. Arguments after `--` go to `opencode`, so
`mise run try tui -- --server <url>` targets a private server instead. Against the
sandbox, run `try` from the sandbox's project dir, or its sessions escape teardown:

```bash
mise run try sandbox -- sh -c 'cd "$OPENCODE_SANDBOX_DIR" && exec "$0" tui --server "$OPENCODE_SANDBOX_URL"' "$PWD/.mise/tasks/try"
```

`mise run try tui` opens the TUI in the repo root, because mise runs tasks there. To try
the companion on another project, run `<repo>/.mise/tasks/try tui` from that project's
directory.

Without mise, nothing builds the companion for you: put an `agent-filetree` on your `PATH`
first, as § Building from source says. Then load the reporter by hand, with your clone's
path, and the same `opencode` your service runs:

```bash
OPENCODE_CLI_CONFIG_CONTENT='{"plugins":["/path/to/agent-filetree/plugins/opencode/reporter"]}' opencode
```

The guards plugin is a server plugin, so `try` can't load it into your shared service. To
try guards, use the private server in § Running against a private OpenCode server, which
loads guards and exports the reporter's config to the command it runs.

To try the Claude Code adapter, run this in a Rex pane:

```bash
mise run try tui -t claude
```

It builds the companion with cargo, the same build `mise run test claude` runs, then
starts `claude --plugin-dir plugins/claude` with the build's directory first on that
session's `PATH`, so the hooks, the mod and `/filetree` with the plugin's default
`command` all run the build, never the `agent-filetree` you installed. Claude Code reads
your own config, so your login works, and the plugin loads for that session only: nothing
is installed and no config is written. It fails before building when `REX_BLOCK` is unset
or empty, since the companion needs a Rex pane. Arguments after `--` go to `claude`. Like
the OpenCode `try tui`, it starts Claude Code in the directory it was run from, which for
`mise run` is the repo root; to start it in another project, run
`<repo>/.mise/tasks/try tui -t claude` from there. `try sandbox` and `try turn` refuse
`-t claude`.

Then check by hand:

1. `/filetree` opens the companion beside Claude Code.
2. Press `A` to open the feed, then ask for a turn that reads one file and edits another:
   both show in the tree and the feed.
3. Select a file and press `a`: the next turn knows it. `gc` clears it.
4. Guard a file with `x`, then ask Claude Code to edit it: the edit is denied, and the
   feed shows the denial.

To keep the session out of your Claude Code config, set `CLAUDE_CONFIG_DIR` to a throwaway
directory, as § Loading the plugins shows. Without `ANTHROPIC_API_KEY` or
`CLAUDE_CODE_OAUTH_TOKEN` exported, that session has no login, so `/filetree` works but a
turn doesn't.

## Building from source

To install the companion from your checkout instead of a release, run this from the repo
root:

```bash
mise run build
```

It runs `cargo install` and prints both OpenCode plugin directories. Without mise, run
`cargo install --locked --path crates/agent-filetree`. Either way the binary lands in
cargo's bin directory, `$CARGO_INSTALL_ROOT/bin` when that is set and `~/.cargo/bin`
otherwise. Put that directory on your `PATH` ahead of any released copy.
[install.md § From a clone](install.md#from-a-clone) says how to register the checkout's
plugins.

Once that companion runs beside an agent working in a checkout or worktree of this repo,
press `R` in it to run the same build there and restart it on the same session.
[behaviour.md § Rebuilding the companion](behaviour.md#rebuilding-the-companion) says what
it keeps.

## Tasks

| Task | What it runs |
| --- | --- |
| `mise run preflight` | `setup`, then, through `xtask preflight`, checks every doc is on the doc landscape and every crate and plugin is named in `docs/ARCHITECTURE.md`, scrubs `tests/fixtures/` for personal data, applies every formatter, and runs `lint` and `test`; run it before you open a PR and commit what it formatted |
| `mise run setup` | installs the pinned tools, registers the git hooks and fetches the Rust and Bun dependencies; skips, printing nothing, until one of its inputs changes |
| `mise run lint` | every linter, and no formatter, through `xtask lint`, which runs `hk check --all` |
| `mise run format` | every formatter, through `xtask format`, which runs `hk fix --all --no-stage` |
| `mise run test` | the Rust and Bun suites through `xtask test`; `mise run test <target>` runs only that suite, `mise run test opencode` and `mise run test claude` the live tests below, and `mise run test --help` lists them |
| `mise run build` | `cargo install --locked` of the companion through `xtask build`, then the plugin directories and where each goes |
| `mise run try tui` | an OpenCode TUI on your shared service with this repo's reporter loaded and the companion built from the clone first on its `PATH`; local only |
| `mise run try tui -t claude` | an interactive Claude Code with `plugins/claude` loaded and the companion built from the clone first on its `PATH`; needs Rex; local only |
| `mise run try sandbox` | a throwaway private `opencode serve` with the guards plugin loaded; local only |
| `mise run try turn` | one cheap-model `opencode run` turn inside the sandbox, printing its NDJSON; local only |
| `mise run test opencode` | the live test: one turn in a fresh sandbox must emit tool events on its SSE stream, three guard turns must be denied or asked, and the refused shell call must end; fifth: the companion streams live events through `--service-file`; sixth: a context send reaches the session as `session.instructions.updated`; seventh: a guard the companion writes denies an edit the companion then sees; local only, not part of `preflight` or CI |
| `mise run test claude` | the Claude Code live test: `claude plugin validate`, then one `claude -p` turn with `--plugin-dir plugins/claude` in a scratch `CLAUDE_CONFIG_DIR`, checking the pane's state file names the session and the hook wrote its session file, then starting a companion on the turn's pane and checking it folds the turn's Activity, then two guard turns: a Write under a guarded `secret/` and a Write in the guard directory must both be denied and leave `denied` lines in the session file, and a companion following the first must receive its denial; then a refused shell command naming a guarded path sends no end record, and the turn-end line must close it; last, the companion writes context for a fixed session, and a turn in that session must name the selected file; needs `claude` and `CLAUDE_CODE_OAUTH_TOKEN` or `ANTHROPIC_API_KEY`; local only, not part of `preflight` or CI |

Every task forwards to `xtask`, the repo's internal CLI in `crates/xtask`: each task file
ends in one `exec cargo run -q --locked -p xtask -- <subcommand> "$@"` line, so cargo
rebuilds `xtask` when its source changes, and `mise run <task> --help` shows the
subcommand's help. mise runs them from the repo root, so they build with the repo's
toolchain and cargo config from any directory, `mise -C <repo> run test` from outside the
repo included. `try turn` reads the sandbox's `OPENCODE_SANDBOX_URL` and
`OPENCODE_SANDBOX_DIR`; every other task acts on the repo cargo runs in.
`mise run preflight` runs `setup` once, as its mise dependency; `xtask preflight` then
runs its steps in-process, so it neither re-runs `setup` nor rebuilds `xtask`. `setup`
skips, printing nothing, while none of the files in its `sources` header (`mise.toml`,
`mise.lock`, `Cargo.lock`, the plugins' `package.json` and `bun.lock`, and others) is
newer than its last run. That check cannot see a deleted `node_modules` or pruned mise
tools; after either, run `mise run --force setup`. `mise run test` is the single test
entry point: add a suite as a Rust test or an `xtask test` target, never as another task.
`try`'s forwarder first `cd`s to the repo and passes the caller's directory, so it runs by
path from any directory. `docs/ARCHITECTURE.md` § Internal CLI says how to add a
subcommand.

## Running against a private OpenCode server

Never run a test or a spike against your shared OpenCode service; `mise run try tui` is
the one task that attaches to it, and it never reconfigures or restarts it. Use a private
`opencode serve` instead, started by `mise run try sandbox`. It needs `curl` and an
`opencode` CLI whose version matches your shared service's, and exits 1 before starting
anything if they differ or either version cannot be read. A missing shared service file
passes the check.

The sandbox starts the server in a temp root with its own XDG config and state dirs, loads
the guards plugin into its config and denies skills, generates the server's password, and
writes a service file for it at `<temp root>/state/opencode/service.json`. Its output goes
to stderr and names the URL, never the password:

```text
try sandbox: ready at http://127.0.0.1:<port>
  service file  <temp root>/state/opencode/service.json
  project dir   <temp root>/project
```

It runs in one of two modes:

- **No command.** `mise run try sandbox` waits until Ctrl-C, SIGTERM or SIGHUP, then tears
  down and exits 0. It exits 1 if the server exits on its own. Use it to attach a client
  from another terminal: the client reads the password from the service file and must run
  from the project dir, or its sessions escape teardown.
- **With a command.** `mise run try sandbox -- <command> [args…]` runs the command with
  the sandbox env exported, tears down when it exits, and exits with its status. It exits
  127 if the command cannot start.

A signal to the sandbox tears down first, then exits `128 + signal` (130, 143 or 129),
except once the no-command mode is waiting, which exits 0. A second Ctrl-C during teardown
is ignored, so teardown always finishes. Teardown that leaves anything behind exits 1.

The command sees these variables:

- `OPENCODE_SANDBOX_URL`: the server's URL, `http://127.0.0.1:<port>`.
- `OPENCODE_SANDBOX_DIR`: the sandbox project dir. Run clients from here.
- `OPENCODE_SANDBOX_SERVICE_FILE`: the path to the service file.
- `OPENCODE_SANDBOX_STATE_HOME`: the server's `XDG_STATE_HOME`, where the guards plugin
  finds guard files.
- `OPENCODE_PASSWORD`: the server password, which `opencode --server` reads.
- `OPENCODE_CLI_CONFIG_CONTENT`: a config that loads this repo's reporter plugin.

The sandbox shares your OpenCode data dir, because that dir holds your provider
credentials. So its sessions briefly land in your OpenCode database. Teardown deletes the
sessions under the sandbox project dir, stops the server, removes the temp root, and
prints `try sandbox: deleted <n> session(s), stopped server <pid>`. If any may remain, it
adds `try sandbox: sessions under <project dir> may remain` and exits 1. A server that
does not stop within 10 s of SIGTERM is never killed, since it writes to your data dir:
teardown reports
`try sandbox: deleted <n> session(s); server <pid> did not stop within 10 s` instead and
exits 1.

Run one scripted turn, or attach a TUI:

```bash
mise run try sandbox -- mise run try turn -- "<prompt>"
mise run try sandbox -- sh -c 'cd "$OPENCODE_SANDBOX_DIR" && exec opencode --server "$OPENCODE_SANDBOX_URL"'
```

`try turn` uses `openai/gpt-6-luna-fast`, so it needs OpenAI credentials in your OpenCode
data dir. `OPENCODE_TURN_MODEL` picks another model, such as `opencode/claude-haiku-5-5`,
whose tool set has `edit` and `write`.

`mise run test opencode` runs one turn in a fresh sandbox and checks the SSE stream for
that session's tool events. Three guard turns follow: a guarded edit and an edit in the
guard directory must be denied, and a shell command naming a guarded path must ask, and
the refused call must end with a `session.tool.failed` or `session.tool.success`. It then
runs the companion's live test, which follows the sandbox through `--service-file` across
a fifth turn, and its context-send test, which puts an instructions entry on a new session
and drives a sixth turn until the server reports `session.instructions.updated`. Its
companion-written guard test then guards a file through `guards::open` and
`guards::toggle` and drives a seventh turn until the companion follows the edit's denial,
with the plugin's reason. Last, it checks your shared service file is unchanged. It fails
before starting anything when `opencode` is not on `PATH`, and before the first turn when
the turn model's provider has no credentials in your OpenCode data dir. It spends seven
model turns, so bare `mise run test`, `preflight` and CI skip it.

The companion reads the default service file,
`${XDG_STATE_HOME:-~/.local/state}/opencode/service.json`. Its `--service-file <path>`
flag points it at another one, such as the sandbox's. The log records each connection
change at `info` and each event's type at `debug`. Without `--pane`, it follows the most
recently active root session under `--root`:

```sh
mise run try sandbox -- sh -c 'cargo run -q -p agent-filetree -- --service-file "$OPENCODE_SANDBOX_SERVICE_FILE" --root "$OPENCODE_SANDBOX_DIR" --log-level debug'
```

## Logs

The companion writes
`${XDG_STATE_HOME:-~/.local/state}/agent-filetree/logs/agent-filetree.<date>.log`, one
file a day, keeping seven. Each line names the companion's pid and pane. `--log-level`
sets the level: off, error, warn, info (the default), debug or trace. Panics are logged
there too, and so are errors that end the companion.

## Loading the plugins

OpenCode loads the reporter, a TUI plugin, from the `plugins` list in your global
`cli.json` or in `OPENCODE_CLI_CONFIG_CONTENT`. To try this repo's reporter without
editing your global `cli.json`, set that variable to a config that lists its directory.
`mise run try tui` sets it for the TUI it starts, and `mise run try sandbox` for the
command it runs. To set it by hand, set it for one command only and start a standalone
TUI, since nothing checks your CLI's version against the shared service's:

```bash
OPENCODE_CLI_CONFIG_CONTENT='{"plugins":["/path/to/agent-filetree/plugins/opencode/reporter"]}' opencode --standalone
```

Run only an `opencode` CLI whose version matches your shared service's.

A `plugins` entry that takes options is an object. To open a local build of the companion
whenever the TUI starts:

```bash
OPENCODE_CLI_CONFIG_CONTENT='{"plugins":[{"package":"/path/to/agent-filetree/plugins/opencode/reporter","options":{"autoOpen":true,"command":"/path/to/agent-filetree/target/debug/agent-filetree"}}]}' opencode --standalone
```

The reporter's `/filetree` and its Focus publishing work only inside Rex, whose
`REX_BLOCK` names the pane. To watch the Focus, connect to the pane's socket, which prints
one line of JSON per change, starting with the current one:

```sh
nc -U "${XDG_STATE_HOME:-$HOME/.local/state}/agent-filetree/block_<uuid>.sock"
```

`<uuid>` is the pane's block id after `block:`. The state file beside it,
`block_<uuid>.json`, holds the last Focus. When the socket path would pass 103 bytes, the
files are named after a hash of the pane id instead, as `docs/ARCHITECTURE.md` § Reporter
plugin describes. The companion reads both through `focus::follow_pane`, and
`tests/fixtures/contracts/pane-channels.jsonl` pins the naming rule for the Rust and
TypeScript sides.

The guards plugin is a server plugin. To install it at user level, add its directory to
the `plugins` list in the global `opencode.json` or `opencode.jsonc`, under
`${XDG_CONFIG_HOME:-~/.config}/opencode/`. The private server loads it from its own
`opencode.jsonc` the same way.

To check the Claude Code plugin by hand without touching your Claude Code configuration,
run `try tui -t claude` (§ Try it) in a Rex pane with a throwaway config directory, seeded
past Claude Code's first-run onboarding so the session reaches its prompt:

```bash
config="$(mktemp -d)"
printf '%s\n' '{"hasCompletedOnboarding":true}' > "$config/.claude.json"
CLAUDE_CONFIG_DIR="$config" mise run try tui -t claude
```

Its mod writes the pane's Focus to the same state file the reporter does,
`${XDG_STATE_HOME:-$HOME/.local/state}/agent-filetree/block_<uuid>.json`, on every session
start, switch and end; the hook appends tool calls, turn ends, and the files prompts and
replies name to
`${XDG_STATE_HOME:-$HOME/.local/state}/agent-filetree/claude/<session_id>.jsonl`.

## Fixtures

Test fixtures live under `tests/fixtures/` at the repo root. They are recorded from real
sessions, except `opencode/s1-activity.jsonl`, generated from the mapping rules, and the
hook half of `claude/activity.jsonl`, kept by hand to them, so scrub every one of home
paths, user names, hostnames and other personal details before you commit it.
`mise run preflight`'s scrub step fails on home paths, email addresses, `Authorization`
headers, `password` values and git remote URLs in any file there, committed or not. Put
your own names, handles and hostnames in `.scrub-patterns` at the root of the main
checkout, one per line: the file is gitignored, every worktree reads it from there, and
the check matches each line as a case-insensitive fixed string.

`tests/fixtures/opencode/` holds the OpenCode event-stream (SSE) and control-lane
recordings, the reference adapter's sample Activity and s1's expected Activity and the
reporter's Focus records; `tests/fixtures/claude/` holds a Claude Code hook and transcript
recording and the Activity they map to; `tests/fixtures/contracts/` holds the Focus and
guard-file examples, repo-key vectors and guard decision cases (`guard-decisions.jsonl`)
both languages test against. `opencode/adapter-activity.jsonl` and the transcript half of
`claude/activity.jsonl` are the spike mappers' output renamed to the contract's field
names, so they omit optional fields the recordings could support;
`opencode/adapter-activity.jsonl` comes from a separate live run whose events were not
recorded, so it is a sample of the shape, not the expected output of `s1-events.jsonl`.
`opencode/s1-activity.jsonl` is that expected output: the Activity the adapter must map
`s1-events.jsonl` to, written from the mapping rules independently of the adapter's code
by the jq oracle `tests/oracle/opencode-activity.jq`. Regenerate it with
`jq -n -c -f tests/oracle/opencode-activity.jq tests/fixtures/opencode/s1-events.jsonl > tests/fixtures/opencode/s1-activity.jsonl`.
`opencode/s1-backfill.jsonl` holds the session routes `s1-events.jsonl` implies, one
`{"path", "body"}` line per route, generated by `tests/oracle/opencode-backfill.jq`.
Regenerate it with
`jq -n -c -f tests/oracle/opencode-backfill.jq tests/fixtures/opencode/s1-events.jsonl > tests/fixtures/opencode/s1-backfill.jsonl`.
When the mapping rules change, change the oracle and regenerate the golden from it, never
from the adapter. `claude/activity.jsonl` is the hook mapping (lines 1–26) followed by the
transcript mapping (lines 27–50) of one session, so each call appears in both halves. The
hook half is what `agent_filetree::claude::hook` maps `hooks.jsonl` to, edited by hand
from the spike's output to add each subagent call's `agentType`, the failed call's
`error`, and the Bash call's split `commands` and `commit` git action. When the hook's
mapping rules change, edit it by hand, never by regenerating it from the mapper. Each line
of a `contracts/*-valid.jsonl` or `*-invalid.jsonl` file is
`{"case": "<what it shows>", "value": <the example>}`, where invalid values are
well-formed JSON that breaks the schema, and `repo-keys.jsonl` lines are
`{"root": …, "key": …}`. Every fixture is JSONL, one record per line, or a raw SSE stream
like `tool-turn.sse`, so no formatter rewrites it.

Tests that need a git repo build one with `fixture_repo()` in
`crates/agent-filetree/tests/it/support.rs`, which ignores your git config and any `GIT_*`
variables a git hook sets, and uses a neutral identity. It needs `git` 2.28 or later on
`PATH`.

## Cutting a release

Pushing a `v<version>` tag publishes a release. Every release needs a new version, because
Claude Code keeps its cached copy of the plugin while the version stays the same. You
choose whether the release is a `patch`, `minor` or `major` one, and
`scripts/bump_version.py` works out the version. It raises that part of the highest
`v<version>` tag on GitHub, or of 0.0.0 before the first release. From 0.1.2, a `patch`
gives 0.1.3, a `minor` 0.2.0 and a `major` 1.0.0.

If the last release run failed and its tag is still there, follow § When the release run
fails first, because the script would skip that version.

1. On a branch from the latest `main`, set the version. The script needs uv, which
   `mise run setup` installs:

   ```bash
   scripts/bump_version.py <patch|minor|major>
   ```

   The script prints the version, which is `<version>` in the steps below, and writes it
   to `Cargo.toml`, `Cargo.lock` and `plugins/claude/.claude-plugin/plugin.json`. If
   `main` already carries that version, it changes nothing. Until the version's tag is
   pushed, the same choice gives the same version, so you can run it again. With
   `--dry-run`, it only prints the version.

2. Write the version's `## <version>` section in `CHANGELOG.md`, which becomes the release
   notes:

   1. If the first section is `## Unreleased`, or a version that
      `git ls-remote --tags origin` doesn't list, rename it and put the new version in its
      links. If the new version already has a section, move the unreleased entries into it
      instead. If there is no section to rename or add to, start one at the top.

   2. List the commits since the last release, where `<last version>` is the highest
      version `git ls-remote --tags origin` lists:

      ```bash
      git fetch --tags origin
      git log --oneline v<last version>..origin/main
      ```

      The first release has no last version, so list the whole history with
      `git log --oneline origin/main`.

   3. Read the PR each commit names, because its subject leaves out most of what a user
      sees. When a commit names no PR, read the commit with `git show <sha>`:

      ```bash
      gh pr view <number> --json title,body
      ```

   4. Write the section from what you read and the entries already there, as
      [`agents/references/changelog.md` § What a release's section holds](agents/references/changelog.md#what-a-releases-section-holds)
      says.

3. Check that the versions agree and the changelog has the section, and read the notes it
   prints:

   ```bash
   cargo run -q --locked -p xtask -- release-notes v<version>
   ```

4. Open a PR, unless the steps above changed nothing. Its `Release` workflow builds and
   packs all four targets, macOS and Linux on arm64 and x86_64, and publishes nothing.
   When the PR changes only versions and the changelog, add the `docs-not-needed` label,
   because the docs gate counts `plugin.json` as user-visible.

5. Once `main` has the changes, check out its latest commit, which is the one to release.
   The last command prints its full sha:

   ```bash
   git fetch origin main
   git switch --detach origin/main
   git rev-parse HEAD
   ```

   Repeat step 2, the changelog, and step 3, the version check, on this commit, because
   the tag publishes this commit's changelog. Then check that its `CI` run succeeded,
   because the `Release` workflow runs no tests:

   ```bash
   gh run list --workflow ci.yml --commit <full commit sha>
   ```

   If the changelog needs a change or the `CI` run failed, go back to your branch with
   `git switch -`, merge a PR with the fix, then start this step again.

6. Tag that commit, push the tag, and go back to the branch you were on:

   ```bash
   git tag -a v<version> -m v<version> <full commit sha>
   git push origin v<version>
   git switch -
   ```

The tag runs `.github/workflows/release.yml` again. The workflow fails if the tag,
`Cargo.toml` and `plugin.json` name different versions, if the changelog has no section
for the version, or if a build fails. Otherwise it publishes a GitHub release with one
archive per target, their checksums in `SHA256SUMS`, and the changelog section as its
notes.

### Check the release

1. Wait for the tagged commit's run to succeed. The list is empty for the few seconds
   before the run appears:

   ```bash
   gh run list --workflow release.yml --event push --commit <full commit sha>
   gh run watch <run id> --exit-status --compact --interval 15
   ```

2. Read the release. It lists the four archives and `SHA256SUMS`, and its notes are the
   changelog section:

   ```bash
   gh release view v<version>
   ```

3. Download it into an empty folder, then check the archives there. The check prints `OK`
   for each of the four:

   ```bash
   gh release download v<version> --dir <download folder>
   (cd <download folder> && shasum -a 256 -c SHA256SUMS)
   ```

4. Install it with mise in another empty folder outside the repo, giving that folder's
   absolute path as `<install folder>`. The four directory variables keep your own mise
   installs and config out of it, and `MISE_USE_VERSIONS_HOST=0` makes mise read the
   release from GitHub, not from its own version server:

   ```bash
   env MISE_DATA_DIR=<install folder>/data MISE_CACHE_DIR=<install folder>/cache MISE_STATE_DIR=<install folder>/state MISE_CONFIG_DIR=<install folder>/config MISE_USE_VERSIONS_HOST=0 mise -C <install folder> exec github:macintacos/agent-filetree@<version> -- agent-filetree --version
   ```

   It prints `agent-filetree <version>`. Name the version, because mise's `latest` skips a
   release for its first 24 hours.

   The variables don't change `PATH`, so `mise exec` falls back to a copy already on it
   when the install provides no program. Check that mise installed the program:

   ```bash
   env MISE_DATA_DIR=<install folder>/data MISE_CACHE_DIR=<install folder>/cache MISE_STATE_DIR=<install folder>/state MISE_CONFIG_DIR=<install folder>/config MISE_USE_VERSIONS_HOST=0 mise -C <install folder> which agent-filetree --tool github:macintacos/agent-filetree@<version>
   ```

   It prints a path inside `<install folder>`. If mise didn't install the program, it
   fails with "is not a mise bin".

If the run in step 1 fails, follow § When the release run fails. If a later check fails,
the release is already out, so fix the cause and release a new version. Never move or
reuse a published tag, because users and Claude Code's plugin cache may already hold that
version.

### When the release run fails

A failed run publishes nothing, but its tag stays. Until you fix that,
`agent-filetree setup` can install the plugins for a version that isn't out, because it
checks only that the tag exists. `scripts/bump_version.py` counts that version as released
too, so the next release would skip it. Do one of these soon:

- If the failure was temporary, such as a download that timed out, rerun it with
  `gh run rerun <run id> --failed`, then start again at § Check the release.

- If the repo needs a change, first check that the run was not cut off after publishing:

  ```bash
  gh release view v<version>
  ```

  It should print `release not found`, or show a draft, which was never published. If it
  shows a published release, keep the tag and release a new version, as § Check the
  release says. Otherwise delete the tag, merge the fix, then start again at step 5,
  checking out the commit:

  ```bash
  git push origin --delete v<version>
  git tag -d v<version>
  ```
