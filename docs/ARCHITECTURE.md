# Architecture

agent-filetree is a companion process that follows one OpenCode or Claude Code pane. For
OpenCode it learns which session the pane shows from the reporter plugin, and what the
agent does from OpenCode's event stream. For Claude Code it learns both from files: the
session from the Focus mod's pane state file, and the tool calls and the files its prompts
and replies name from the hook's session file. Each component below has its own section; a
PR that changes a component extends that section and leaves the others alone. "Phase N"
names a phase of the MVP epic, EXC-2448, and the issues listed with it build that
component.

## System map

```text
OpenCode TUI pane                        OpenCode server
  └─ reporter plugin ──pane socket──┐      ├─ SSE event stream ──┐
                                    ▼      │                     ▼
                               companion (crates/agent-filetree)
                                 └─ OpenCode adapter → crates/core

Claude Code pane
  ├─ Focus mod ──pane state file──┐
  └─ hooks ──session file─────────┤
                                  ▼
                               companion
                                 └─ Claude Code follower → crates/core
```

The reporter sends its pane's Focus over a per-pane socket. The companion reads raw tool
and session events from the server-sent events (SSE) stream, and the OpenCode adapter
turns them into Activity, Gap, and the files prompts and replies name.

## Core model: `crates/core`

The agent-agnostic model, built from the normalized events it consumes: Activity, Gap and
Turn end from each agent's adapter, and Focus from each agent's reporter. It depends on no
async runtime, filesystem-watching, network or terminal crate.

`src/activity.rs` defines Activity, one phase of one tool call, and Gap, the signal that
events between two times may have been lost or a commit's files could not be read. It also
defines `TurnEnded`, a turn end serialized as `{"turnEndedAt":<ms>}`, `Prompted`, the
files a prompt to the root session named with `@`, serialized as
`{"promptedAt":<ms>,"paths":[…]}`, `Replied`, the lines a reply in the root session named
as `file:line`, serialized as `{"repliedAt":<ms>,"references":[{"path":…,"line":…}]}`, and
`SessionLine`, one line of a Claude Code session file: an untagged Activity, `TurnEnded`,
`Prompted` or `Replied`, told apart by `turnEndedAt`, `promptedAt` and `repliedAt`. A
`Prompted` or a `Replied` never reaches the store: it adds no feed line and no badge.
`src/focus.rs` defines Focus, the session a pane shows, with `ended` set on its last
record. Both serialize as camelCase JSON and ignore unknown fields.

`tests/fixtures/contracts/` holds the examples both languages must agree on: valid and
invalid Focus records, pane channel names and context files. The Rust tests and the
plugins' `bun test` runs both check them.

`src/store.rs` folds Activity into what the companion draws for each session family, keyed
by root session id: a badge per file with the times the family last touched and last
changed it, the feed of recent calls, and each row's touches, one per call. A call's
phases share one feed line, joined by call id. A call still in progress when the agent's
events may have been lost, or when the companion shows another family, ends as unknown. A
Gap from a dropped event stream ends calls; one for a commit whose files could not be read
lost no events and ends none. A successful commit badges the files its Activity lists, and
a successful push promotes the family's committed files to pushed. Records may arrive out
of time order. A succeeded record older than one already folded refolds the family's
badges in time order, within the newest `MARKS`, 64, succeeded records; badges of records
that left that window stay as they were. A record older than the whole window folds alone,
so a badge newer than that record keeps its own time. The feed keeps first-seen order.
Folding a family's records again, in order, changes nothing, so a backfill can replay
history the store holds. A step a call repeats, as in `rm a && touch a && rm a`, counts
where it last ran, so whatever delivers history again must repeat every succeeded record
of each time it covers, in order. Two calls that end in one millisecond take the order
they were last delivered in. The store keeps `FEED_LINES`, 500, feed lines per family and
the `FAMILIES`, 20, most recently used families, and reads no clock.

A `FeedLine` takes its `agent_type` and `subagent` from the call's first record:
`subagent` is the record's agent id, else its session id when the call ran in a child
session, and `None` for the root session's own calls. Its `write_kind` is the first write
kind any phase reported, and its `git_actions` every git action the phases named, in the
order first seen, so `git commit && git push` keeps both. Its `started_at` is the earliest
time any of its records carries and its `at` the latest, and its `commit` is the first SHA
one carries. Its `badge` is the badge the call leaves, folded by the file badges' rule in
arrival order as if every path it names were one file: a patch that edits one file, then
deletes another is `Deleted`, and a commit the same call pushes is `Pushed`. It is the
call's own, so a read is `Read` even on an edited file. A failed or denied call, or one
its turn's end cut off, leaves none; one a Gap or a switch cut off keeps the badge it
would have left. `Family::truncated` records that the feed is missing older calls: the
family's history was loaded without them, or the feed dropped them past `FEED_LINES`.

Each row keeps one touch per call, in `Family::touches`, at the earliest start held. When
a newer call starts on the row, `drop_dark` keeps every touch still running then, so a row
two calls touch at once stays live until the last ends. Of the ended ones, it drops those
that ended more than `LIT_FOR` (12 s) before the newest start, and all but the last
`ENDED_TOUCHES` (8) of the rest. So a quick next call never cuts their light short. A
touch holds the call's id, the badge the call leaves there by the rule the badges fold
with, its start, and its end. While the call runs its touch carries the badge it would
leave, and a failed or denied call leaves none. A replayed start of a call that already
finished adds no touch. A succeeded, failed or denied record ends every touch of its call
at the record's time, and a Gap or a switch ends a running touch at its start. A touch
whose call has not ended reads as ended `RUN_CAP`, 2 minutes, after its start. A turn end
ends a Claude Code family's calls still running at its time, at that time and with no
badge, and their feed lines read unknown. A Claude Code start folded after its turn's end
is ended the same way, at that turn end. A turn end leaves an OpenCode family's running,
because OpenCode ends every call itself and a root's turn can end before its background
subagents do.

`Family::turn_start` says when the turn of the root session's newest call began: at the
last turn end before that call, so the last turn's work still counts while the agent is
idle, and a subagent working past its root's turn starts none. It is `None` when no turn
ended before that call, and then the whole session counts as one turn.
`Family::last_turn_end` is the newest turn end alone.

## OpenCode adapter

Discovers the OpenCode service, subscribes to its SSE stream, joins tool events into
Activity, resolves each session to its root, and signals a Gap after a reconnect. It runs
inside the companion binary as the `opencode` module, `src/opencode.rs` and
`src/opencode/`. `opencode::follow` reads the service file on every attempt, subscribes to
`/api/event` with Basic auth, backs off from 0.5 s to 5 s between attempts, treats 30 s of
silence as a dead stream, and sends every event and each change of connection state:
connected, reconnecting or no service. `opencode::Client` sends authenticated requests to
the service's other routes. `opencode::Adapter` turns the events into records, each an
Activity with the paths it may name still to be looked up, and each reconnect into a Gap.
It parses shell commands and does no I/O. `opencode::follow_session` looks the paths up
off the loop, as § Paths a tool call names says, and feeds the Activity to the store.
`opencode::fetch_backfill` loads a session family's newest 2,000 calls through `Client` as
a `Backfill`, and `opencode::BackfillGate` folds it before the live events that arrive
meanwhile and drops phases it already holds. `follow_session` runs it on each session
switch. On release the gate seeds the live adapter with each family session's
`session.created`, so a child the Backfill saw resolves to its root. On a Gap while a root
is followed, `follow_session` reloads that family's Backfill through the gate, which seeds
sessions created in the gap and brings back the gap's calls. `fetch_backfill` walks the
requested session up `parentID` and loads the top session's family; `Backfill::root()`
names that top. `follow_session` sends `Released.backfill` before any of that family's
live Activity, so the feed reads oldest first and the Backfill, longer than the store's
refold window, `MARKS`, folds its badges in time order; its touches keep their recorded
times, so only a call still running, or that ended moments ago, shimmers. The gate
de-duplicates only the live events it holds or sees after its release, so the store
tolerates a repeated `(callId, phase)`: folding the family's records again, in order,
changes nothing. When `Released.truncated` is set, `follow_session` sends
`follow::Followed::Truncated` with the family's root after the batch, `app/follow.rs`
calls `Store::mark_truncated`, and while `Family::truncated` is set, the rule above the
feed shows "older activity not loaded" when the oldest line is on screen.

The adapter splits each `shell` call with `shell::parse`. On success it hands the
sub-commands, the exit status and the output to `tool_paths::shell_success`, which gives
one record per write or git action the exit status proves, and one for all the deletes
through a glob or without that proof (§ Paths a tool call names): a zero exit proves only
the sub-commands that must have run (`a || b` proves neither, `a | b` only `b`, and after
`;` only the last list). A commit that printed its SHA counts whatever the exit status. A
git action sits at the directory git ran in; writes and the call itself sit at the call's
`workdir`, joined onto the session's directory when it is relative, or at that directory
when the call names none. The call's plain record comes first unless its first change is a
write or git action that already sits there, so the first record always names where the
call ended, and every shell call that ran rescans its directory. Activities of one call
share their `rescan_dir`, so the companion relists each directory once per batch.
`commits::resolve` fills each commit's files through `git diff-tree` and returns one Gap
spanning the commits it could not read. `follow_session` runs `commits::resolve` off the
loop on each mapped batch, in order, before the store, and sends
`follow::Followed::GitRescan` for that Gap.

OpenCode reports every finished command as a success. The adapter maps one to failed, with
the error `Exit code <n>`, when it exits non-zero and reads, edits or searches a path it
names. Exit 1 doesn't count when the line holds a `grep`, `rg`, `diff` or `cmp`, because
there it can mean "no match" or "they differ". `tool_paths::shell_failure` still puts the
commits that printed their SHAs before the failure, after a plain succeeded record when
git ran elsewhere, so there too the first record names where the call ended. An unknown
tool whose `metadata.error` is true is failed too, without an error text.

`opencode::text` reads the user's prompts from the same stream. `follow_session` takes a
`Prompt` from each `session.inbox.enqueued` event of type `user` before the event goes to
the gate. For a prompt to the followed root, it looks up the paths named with `@` under
the target's directory in `spawn_blocking`, and sends those that exist as
`follow::Followed::Prompts`. The session check needs neither the adapter's session table
nor the gate. A new session's first prompt arrives before the pane's Focus names the
session, and the Backfill reads no prompts, so the follower keeps the newest prompt to any
other session and sends it right after the `Target` if that session becomes the root.
`Prompt` holds its text in `mentions::Unlogged`, whose `Debug` hides it, so the text can't
reach the log.

It reads the agent's replies there too. `follow_session` takes a `Reply` from each
`session.text.ended` event of the followed root, looks up the files it names as
`file:line` in `spawn_blocking`, and sends the references whose file exists as
`follow::Followed::Replies`. It holds no reply from before the session became the root,
because the root's earlier replies come from its Backfill, which reads the text parts of
the message pages it already fetches, newest first, and stops once it has
`follow::REFERENCE_CAP`, 200, references. `follow_session` sends them after the Backfill's
Activity. `Reply` holds its text in `Unlogged` too.

`opencode::turn` reads where turns end. `follow_session` takes a `TurnEnd` from each
`session.execution` end event of the followed root and sends it as
`follow::Followed::TurnEnds`. The Backfill holds the root's earlier ones, from its `idle`
messages. `BackfillGate::release` returns them with those that arrived while it loaded,
and `follow_session` sends them after the calls, because the store drops a turn end of a
family with no activity. A Backfill whose turn ends can't be read still brings its calls.

What `follow_session` sends lives outside the adapter, in the library's agent-neutral
`follow` module, `src/follow.rs`: `follow::Followed`, and the `follow::Target`,
`follow::SessionIds` and `follow::ConnectionState` it carries. The Claude Code follower,
`claude::follower`, sends the same messages without importing `opencode`. It also holds
what both followers share: `BACKFILL_CAP`, `canonical`, `forward`, and the `by_agent`
router.

A refused or interrupted call still ends on OpenCode, as observed on 2.4.6: both send
`session.tool.failed`, which the adapter maps to failed. A refused permission carries
`error.type: "aborted"` and the message `The user declined this tool call`; an interrupt
carries `error.type: "tool.execution"` and `metadata.interrupted: true`. Either way
`session.execution.interrupted` follows, and ends the turn.

## Reporter plugin: `plugins/opencode/reporter`

The reporter runs inside the OpenCode TUI as a plugin, `tui.ts`, and publishes the Focus
of its pane. Its pane id is the TUI process's own `REX_BLOCK`; without one, it publishes
nothing. No event fires when the TUI navigates, so it reads `ctx.ui.router.current()`
every 100 ms, and reads it at once on `session.created`. When the session, its root or its
directory changes, it publishes a new Focus, built in `focus.ts`. `sessionId` and
`rootSessionId` are null on the home screen, and `directory` falls back to the TUI's cwd
until the session is synced.

`channel.ts` publishes each Focus on two channels in
`${XDG_STATE_HOME:-~/.local/state}/agent-filetree/`, a directory it keeps at mode 0700. As
for the companion, `XDG_STATE_HOME` counts only when it is set and absolute.

- `<name>.sock` is a unix socket at mode 0600. It sends each Focus as one line of JSON,
  and sends the last one to each client as it connects. The reporter removes it when the
  TUI exits.
- `<name>.json` is a state file at mode 0600 holding the last Focus, replaced atomically
  through `<name>.json.tmp`. It outlives the TUI, so a reader ignores it when its `pid` is
  no longer running. The reporter never sets `ended`: its cleanup also runs on a hot
  reload, so it can't tell a reload from an exit, and readers rely on `pid` instead.

`<name>` is the pane id with every character outside `A-Za-z0-9_.-` replaced by `_`, so
the pane `block:<uuid>` becomes `block_<uuid>`. When the socket path would pass 103 bytes,
macOS's limit, `<name>` is instead the first 16 hex digits of the SHA-256 of the pane id.
The core's `channel_paths` mirrors `channel.ts`'s `channelPaths`, and
`tests/fixtures/contracts/pane-channels.jsonl` pins the rule for both. When the
`agent-filetree` state directory itself is longer than 81 bytes, even the hashed path is
too long, and the reporter fails to start. A hot reload closes the socket and opens a new
one at the same path, so a client reconnects when its connection drops. The last Focus
survives the reload in `ctx.storage.memory`.

The socket carries Focus only, and only from the reporter to the companion.

`companion.ts` holds the toggle behind the `agent-filetree.toggle` command (`/filetree`,
`<leader>d`, the palette), registered in a global keymap layer whether or not `REX_BLOCK`
is set. Outside Rex the command shows a toast saying it needs Rex. Inside, it resolves
`command` on the TUI's `PATH`, showing an error toast when it is missing, and opens the
companion with `rex split` to the right of the pane, focused, at `ratio` percent, in the
TUI's cwd (`--cwd`), passing `--pane` and `--parent-pid`. A failed split's toast carries
`rex`'s own error. It keeps the block id from `block_ids[0]` in `ctx.storage.memory`,
focuses it with `rex block focus` on the next toggle, and opens a fresh split when that
focus fails, taking the block as already gone. `autoOpen` opens it once per TUI,
unfocused. Cleanup never closes it, because the companion exits with the TUI through
`--parent-pid`.

`summary.ts` draws `N files touched` in OpenCode's sidebar, whether or not `REX_BLOCK` is
set. The count is the number of distinct paths across the session family. The paths come
from the `files` of each `session.step.ended` and `session.step.failed` event, and from
each family session's message history, which an effect reads the first time the sidebar
counts that session after the plugin loads. When a history read fails, the count keeps the
paths it has and the next step event retries the read. The first failure shows one toast
saying the count may be low. The paths are kept in `ctx.storage.memory`, so they survive a
reload, and the plugin's cleanup cancels the reads in progress. In Rex, `tui.ts` claims
the summary once Focus is publishing. It imports `summary.ts` dynamically and shows a
toast when the import or the slot claim fails, so an OpenCode without slots still gets
Focus.

OpenCode installs the reporter from a release's Git tag, through the entry
`agent-filetree setup` writes in the global `cli.json` (§ Companion, Setup).

## Claude Code plugin: `plugins/claude`

A Claude Code plugin, written against Claude Code 2.1.340, installed from the repo-root
marketplace, `.claude-plugin/marketplace.json`, whose one entry points at
`./plugins/claude`. `agent-filetree setup` adds that marketplace at the binary's own Git
tag, so it never installs a plugin newer than the binary (§ Companion, Setup). One
`hooks/hooks.json` holds both halves: five command hooks that run `agent-filetree hook` (§
Claude Code hook), and the `register.ts` mod module.

Each command hook runs `"${CLAUDE_PLUGIN_OPTION_COMMAND:-agent-filetree}" hook`, so the
`command` option names the hooks' program as it does the mod's. Claude Code exports the
option to hooks under that name, and refuses a shell-form hook that holds
`${user_config.*}`. `hooks.test.ts` runs each hook's command through `sh`.

The mod's `turn.step` hook reports a call before Claude Code does, while the model is
still writing its input, which takes seconds for a long write. It passes every chunk of
the response on unchanged. `stream.ts`'s `callReader` reads the file's path out of the
partial JSON of `Read`, `Edit`, `Write` and `NotebookEdit` calls, and as soon as a path is
whole, the hook gives `agent-filetree hook` a `PreToolUse` payload with that path and
nothing else of the input. A path the model writes as an invalid string is not reported
early. The command hook's own start record follows with the same call id, and
`Store::apply` folds the two into one call that started at the first. The other tools name
their files in commands or patterns that mean nothing until they are whole, so they start
at their own hook.

The mod's `turn.complete` hook reports the end of a main-loop turn that was interrupted,
refused or failed, as a `Stop` payload, because Claude Code's own `Stop` hook runs only
when a turn ends with an answer. So every call still running ends then, one the response
stopped inside included, and its light fades as any ended call's does. Where the mod
doesn't run, the next prompt ends the calls. The mod's reports run one after another, so
an end never overtakes its start, and one that fails only logs to the debug log.

All five command hooks, `PreToolUse`, `PostToolUse`, `PostToolUseFailure`, `Stop` and
`UserPromptSubmit`, end in `|| exit 1` and run with `async`, so they never hold up a tool
call or a turn, and any failure is a non-blocking hook error.

The mod writes the pane's Focus to the pane's state file, the same file the reporter
writes, so the companion knows which session the pane shows. Without `REX_BLOCK` it writes
nothing. The Focus carries `agent: "claude-code"`, the pane, `sessionId` (also
`rootSessionId`), `directory`, `pid`, `at`, `multiplexer: "rex"` and a `source`:
`session.start` writes `startup`; `session.load` of a new, empty session (`/clear`) writes
`clear`, and any other load (`/resume`, `/branch`, `/rewind`) writes `resume`. On
`session.end` it writes the same fields with `ended: true` and no `source`, except for
reason `clear`, which a `session.load` follows. The reporter never writes `ended`, because
its cleanup also runs on hot reload; a Claude Code reload raises no `session.end`. The
session id comes from `$.session.id()`, and `pid` from
`(await $.process.hookEnv()).CLAUDE_PID`, the `claude` process, since `CLAUDE_PID` is
unset in the mod's own environment.

`$.fs` has no mkdir mode or `chmod`, so the write runs in five steps, modes through
`$.process.run`: `mkdir -p -m 700` the folder, `chmod 700` it (mkdir's mode applies only
to a folder it creates, and the companion's logger may have made it 0755), write a `.tmp`
file, `chmod 600` it, and rename it over the state file. A failed write logs to the debug
log and the session goes on.

The mod's `prompt.compose` hook reads the session's context file on every request and
appends `context.ts`'s `contextSection` as a session-scoped system-prompt section: the
text after the pid line, while that pid is alive. With no file, a malformed one or a dead
pid it adds nothing, so cleared context is gone from the next turn. `readContext` checks
`$.fs.exists` first, so only a missing file is silent; any other read failure logs to the
debug log. `tests/fixtures/contracts/context-files.jsonl` pins the file's path, the
plain-id rule and its bytes for both the Rust writer and `context.ts`.

A mod has no Node APIs and imports only files inside its plugin, so `channel.ts` ports
Rust's `channel_paths` rather than importing the reporter's: `TextEncoder` for byte
length, `crypto.subtle` for the hash, `/` joins.
`tests/fixtures/contracts/pane-channels.jsonl` pins the port, as it pins the reporter's.
`focus.ts`, `channel.ts`, `companion.ts`, `context.ts` and `stream.ts` are pure and carry
`bun test` files; `register.ts` is the shell. `tsconfig.json` includes only the root
`*.ts` files, because the `claude-code` module `register.ts` imports types from exists
only inside the engine; `claude plugin validate` checks `hooks/` instead. An interactive
`claude --plugin-dir plugins/claude` lays the engine's types into `.claude-plugin/types/`,
which is gitignored.

`companion.ts` ports the reporter's toggle by copy, as `channel.ts` does, but takes the
state as an argument and returns the next state, because `$.state` reads are async. In
`session.start`, after publishing the Focus, `register.ts` registers `/filetree` as
`immediate` and answers it in a `command.run` hook, with no model turn. The block id and
`autoOpened` live in `$.state`, declared by the `types/index.d.ts` contract that
`plugin.json` names, and `companion.ts` derives its state type from that contract.
`$.state` is held per session: it survives the reload a `/config` change causes, but each
session `/clear`, `/resume`, `/branch` or `/rewind` binds starts without it, so the
`session.load` hook carries the value into the new session. A reload runs `session.start`
again, so `autoOpened` keeps `autoOpen` from opening a second companion. The value never
leaves the process, so a new Claude Code opens its own. `autoOpen` is skipped when the
session isn't interactive (`claude -p`, the SDK). Options come from `userConfig`. Outside
Rex the command answers that it needs Rex.

## Companion: `crates/agent-filetree`

The binary the user runs in a split beside the OpenCode pane. It connects to the
reporter's pane socket and to the OpenCode service, feeds the core, and renders the tree
with ratatui. `src/main.rs` wires a single tokio `select!` loop in `src/event_loop.rs`
over terminal input, an `AppEvent` channel, a frame tick that runs only while something
animates, and a faster one that runs only while the tree or a page glides, a folder opens
or a changed file's row moves. Wheel turns that have already arrived share one frame.
While Rex says the pane is off screen (`App::is_shown`), events still update `App` and
reach the workers, but the loop draws nothing and arms no tick or timed wake. The terminal
holds its picture while a frame is drawn, because a new size wipes the screen before the
frame is laid out. SIGTERM, SIGHUP and the `--parent-pid` watch quit through that channel.
Terminal input comes from a thread of its own (`event_loop::spawn_input`), because
crossterm's read spins once the terminal hangs up and would starve that channel. crossterm
reads a colour reply as key presses, so that thread also passes every event through
`terminal_colours::ReplyFilter`, which takes those keys out of the input and gives the
colours they carry, sent on as `AppEvent::TerminalColours` (see Terminal colours below).
`opencode::follow_session`, following `--service-file` or the default service file,
reports what it hears through it as `AppEvent::Followed`, wrapping a `follow::Followed`
from `src/follow.rs`, connection changes included. A new event source adds an `AppEvent`
variant, spawns its producer into the loop's `JoinSet` holding a `Sender` clone, and maps
the variant in `flow_for_event`; a producer that fails ends the loop with an error. The
input thread is the exception: it can't be joined, so it sends to the channel directly.
The log goes to `${XDG_STATE_HOME:-~/.local/state}/agent-filetree/logs/`.

`Previewer`, `Searcher`, `Grepper`, `Reviewer`, `GitReader`, `Recent`, `Paster` and
`rex::Link`, described below, each own a `Worker` (`src/worker.rs`), one background thread
and its job queue. Dropping one cancels its token, closes the queue and joins the thread:
the first three stop their running job, `Reviewer` stops reading but finishes its writes,
and the others ignore the token and finish what is queued.

With `--pane`, `focus::follow_pane` (`src/focus.rs`) reads the pane's Focus from the
reporter's socket, and between connections falls back to the state file while its `pid`
runs, or once it records an ended session. A `FileWatch` (`src/file_watch.rs`) says when
to look again: at once when either file is written, and otherwise after a wait that
doubles from 300 ms to 7.5 s, in case an event was lost. It logs and drops a Focus that
breaks the contract or names another pane, accepts either agent's Focus, and sends each
new one to `opencode::follow_session` (`src/opencode/follower.rs`), which turns it into a
`follow::Target`, with no session once the Focus has ended. Without `--pane`, a manual
run, `follow_session` follows the most recently active root session whose directory is
under `--root`, and switches when another such root acts. On each switch it sends the new
`follow::Target`; when the followed root changes it loads the family's Backfill through
the gate, re-targeting on the Backfill's root when a manual run first saw a subagent, and
then forwards the family's live Activity. It reports everything as `AppEvent::Followed`:
`app/follow.rs` shows the root's family, re-rooting the tree on the target's directory
when the family is new, or when the directory is and the tree follows the agent (the home
screen keeps the tree), folds Activity into the store and relists the folders it rescans,
and on a Gap ends lost calls and rescans. The connection state reaches the screen through
the footer's corner, below. When a Focus's process ends, both followers send
`Followed::Exited` after the ended Focus's target, and the next shown session clears it.

`app/agent_directory.rs` follows the agent's directory from the `location` of the root
session's own Activity, never a subagent's, by one rule for both agents. The first record
of a shell call shows where the agent works. A later record of any call shows it only when
its location differs from the call's first one, as after a `cd`. A call that ran in
parallel with a `cd` can end after it and still name the old directory, so an end that
names the call's own start is ignored. Only the first record of a call's end counts,
because `tool_paths::shell_success` and `shell_failure` put it where the call ended. A
record older than the last one that counted changes nothing, and nor does one older than
the Focus, whose `at` the `follow::Target` carries, because a resumed session starts in
the Focus's directory. A manual run's own targets carry 0. A new directory goes to
`OutsideWrites::follow` at once, and makes a move of the tree due. The move waits until
`App::agent_turn_in` lets the agent move the tree, and while the user has a file open, the
feed holds the keys, a palette is open or a name search is active. `event_loop::run` calls
`App::make_agent_move` at the start of a turn, ahead of the git read, because a re-root
asks for one; inside `App::advance` it would wait for the next event. `follow.rs`'s `show`
re-roots only on a new family or a new session directory, so a repeated Focus leaves the
tree with the agent, and `Focused.directory` stays the session's, which `@` and context
sends resolve against. When the user picks a root, `navigate_up` and the jump picker call
`App::claim_root`. It stops every move, including the one to a new session directory,
until `_` or another family resumes them. The agent's directory is still recorded
meanwhile, so `_` goes to where the agent works now. A target with no session drops the
agent's directory: the tree stays, `_` does nothing, and the next session to show, even
the same one, starts afresh and is followed. Only a move to the agent's directory keeps
the user's place: `AgentDirectory` remembers the folders open under each root the tree
leaves, except those auto-collapse would close and those that show only what the agent
touched, and `root_at_agent` opens them again, and within one worktree keeps the branch
until the git read lands. `App::restore_cursor` then puts the cursor on the path in
`Selection::left_at`, where the user last left it, else on its nearest ancestor in the
tree, else on the first row. Back at the root where the user left it, it first sifts open
the folders above that path, even when only the agent's activity had opened them.
`left_at` lasts until the user moves the cursor or something else re-roots the tree.

The `tree` module (`src/tree.rs` and `src/tree/`) holds the file tree model: it loads a
folder's children as the folder expands, sorts them, expands and collapses all within
limits, reveals a path, and flattens the visible rows. Two background threads scan file
and folder sizes and line counts and send the results back as messages. A forwarder in the
loop's `JoinSet` batches finished scans into one `AppEvent::Scanned` per wake-up, which
`flow_for_event` records in the tree before redrawing. Expanding and revealing list one
folder at a time on the caller's thread, so `reveal` can return a row; recursive walks run
on the two scan threads.

The scans cover visible files as well as folders, so a file's row shows its own bytes and
lines. `App::take_scan_requests` queues none until `I` shows a column they fill, because a
scan reads every file below its folder.

`tree::NameFilter` (`src/tree/filter.rs`) says which names the tree hides: dotfiles, and
the exact names in `[tree] ignore`. `Tree` holds it and applies it where it flattens the
rows, ghost rows included. Hidden nodes stay loaded, so changing the filter lists no
folder and keeps folds, and a hidden file on disk is never taken for a deleted one. Folder
totals, git statuses and folder signs still count what is hidden. `Tree::reveal` returns
no row for a hidden path and opens no folder on the way to it. `App::new` sets the filter
from the config, and `App::re_root` copies it to the new tree, as it does the sort order.
`src/app/hidden.rs` binds `H`, which shows or hides dotfiles and runs the active name
search again. When a key asks for a hidden path, its `App::note_hidden` makes the footer
say that the path's name is hidden.

The theme tokens live in the library's `src/theme.rs`: the palette, the glyph sets, a
glyph per activity kind, the badge glyphs, a colour per badge, and an icon and colour per
file type. Every view draws its colours and glyphs from them. The same file's `[theme]`
config section picks the glyph set with `glyphs`, and `GlyphSet::detect` runs only for
`auto`. The section's `[theme.palette]` table becomes `SlotOverrides`, a colour per
overridden ANSI slot, which applies in two steps that share the slot as their key:
`App::shades_for` builds the shades with the overridden slots replaced, and `ui::draw`
ends by redrawing every cell drawn in an overridden slot. `Shades`, also there, works out
from the terminal's own colours each `Ground` a row can lie on and each `Ink`, a grey
between background and text, on every ground. `Ground::Added` and `Ground::Removed` tint
what a diff's line lies on, each until it stands off that by the same contrast, and
`Shades::over` gives a tint together with the hover or the band. `App` holds it, and
`ground::lay` in `src/ui/ground.rs` draws every view's cursor row and hover with it, over
any tint already there; `ground::tint` does the same for a tree row and leaves its weight
alone. When the terminal doesn't report its colours, the cursor row is reverse video and a
hovered row is underlined from its icon on. `ui::draw` keeps a margin of one cell,
`MARGIN`, at each side of the pane and of a framed page's inside, and every view draws in
what is left. Once a region has drawn its rows, `ground::draw_ends` ends each row's ground
in the margins: a quarter block in reverse video at the left and a three-quarter block at
the right, which most fonts have, or whole cells in a glyph set without those blocks.
`Mouse::text_cell` gives a pointer in a margin the cell of text beside it. `draw_ends`
also gives `App` each run of lit rows as a `Rounded`, and `ground::round_card` makes one
of a row and what opened from it. Once every view has drawn, `ground::spread` gives each
`Rounded` some room, which is its ground drawn on into the row above it and the row below
it, unless that row is lit too. An edge whose own row is not lit gets none, such as the
top of a peek whose file the cursor has left. It skips one with `Sides::Flush`, the menu's
picked item. After each frame, `event_loop::draw` asks `Corners::show`, in
`src/corners.rs`, for the Kitty graphics commands that draw the corners and the room, and
writes those in the frame's own synchronized update, so neither shows without the other. A
corner's picture fills one cell and is clear except outside the corner. The room is a
strip along the near edge of the next row, drawn under that row's text. The picture that
rounds each end of the strip lies over a margin, which holds no text. A picture's size is
given in cells, because Rex tells the companion the cell size of one screen only, and
another may show the same pane with cells of another size. `main.rs` makes no `Corners`
where the terminal takes no Kitty pictures, in tmux, or in a glyph set without those
blocks, so there the corners are square and a ground ends with its rows. `Ground::Band`
means the cursor or a press and `Ground::Hover` the pointer: `App::control_ground` picks
one for a control, which `ground::lay_control` also makes bold. The cursor's ground is the
fainter one while the pane is out of focus, and in the tree while another region or a
palette has the keys (`App::tree_cursor_state`, whose `CursorState::ground` gives the
ground). A row with its menu open lies on `Ground::Open`, the menu on `Ground::Menu` and
the item under its cursor on `Ground::Picked`, each a step above the last. Their steps are
smaller on a light background. The picked item is a `Rounded` too, inside the menu's. The
tree view, `src/ui/tree_view.rs`, draws only the rows on screen, so a large tree scrolls
at the same cost as a small one.

The tree view gives a name or a sign a hue only for what the agent did, and an icon the
colour of what the row is until the agent's work recolours it. For each row on screen it
gathers a `Subject`, the row with its badges and whether the user points at it, and
decides from that the icon, the name's style and the facts at the right end. Among those
are up to three signs, from `FileBadge::done`, which keeps each kind of thing done to a
file with its time, and from the calls whose light is on the row. Two pure modules share
the width out: `ui/tree_view/right_end.rs` keeps the most important facts that fit beside
a whole name, and `ui/tree_view/name.rs` cuts the middle out of a name too long for the
row and maps a search match through the cut.

`ui::draw` hands the tree view all of the shown family's badges and the `ActivitySection`
that says which of them show, with `Family::turn_start`, which tells this turn's changes,
lit in their badge's colour, from earlier ones. A closed folder takes its signs from
everything inside it (`TreeView::done_to`). `App::refresh_rows` builds its rows with
`Tree::rows_with_ghosts`, which adds a ghost row, a file node outside its folder's
children, for each file the shown family deleted that its shown folder no longer lists,
unless `[activity] kinds` hides its badge; the ghost keeps the file's badge through the
agent's commit and push. Ghost rows trail their folder's listed rows, by name; the tree
view strikes their names through. A moved file's old row is a ghost too.
`FileBadge::moved_to` says where it went, and the tree view draws the row dim and without
signs when that is under the root, and as a deleted file's when not. The store sets it as
it folds the badges, and clears it when a later call badges the old path.
`Touch::moved_to` says the same of one call, for the light and the flight. Focus switches
and folded Activity refresh the rows, so badges and ghosts swap with the shown family and
come back with it until the store evicts the family.

`src/app/hands.rs` holds whose the tree is, the agent's or the user's, which decides
whether the agent may take it to another directory. The cursor is always the user's.
Outside a review, `app::dispatch` gives the tree to the user on every action but
`KEEP_HOLDER`'s, as do a click on a row and the wheel in `src/app/mouse.rs`.
`App::hand_back` gives it back on a focus loss, unless `App::has_users_view` finds
something the user opened still up, and so does 30 s without input in a terminal that
never reported focus or reports it elsewhere. `App::reveals_in` says when folders may open
to the agent's files: `None` while only input can let them, else how long to wait after
the user's last input or the pointer's last move over the tree. `App::agent_turn_in` says
the same of a move to another directory, which also needs the tree to be the agent's.
`App::agent_pointer` names the file off screen that `src/ui/pointer.rs` words for the
footer's corner.

`src/app/agent_scroll.rs` scrolls the tree to the agent's work. `App::scroll_to_work`,
called in `App::advance` before the lights start, moves the view and never the cursor. It
does so when `App::work_out_of_view` finds none of the newest touches on screen, no light
has moved there for `QUIET` (1 s), other than on what git ignores, and
`App::agent_turn_in` and `App::has_users_view` leave the tree to the agent, with no page
or review over it. Without `App::is_shimmer_on`, a touch counts as lit until `FOLLOW_FOR`
after its call ends. When `f` lands on a file, `AgentScroll::note_asked` starts `QUIET`
anew and leaves out the touches that had ended by then. `App::center_on` frames the newest
touch with its folder's row and as many of the others off screen as fit, even where that
cuts off the cursor's peek. `App::next_scroll` says how long until the next such scroll is
due, and `App::next_wake` wakes the loop for it. Both run every frame, so until a scroll
is due they look for the newest touches on the rows on screen alone.

`src/app/step.rs` moves the cursor through a set of files in row order and opens the
folders above each, for `n` and `N` in `src/app/search.rs` and for `w` and `b` in
`src/app/changed.rs`. `src/app/menu.rs` holds the row's menu: its items name the actions
of other modules, and picking one runs it through `app::dispatch`, as its key does.
`src/ui/menu.rs` draws it beside the row and `App::refresh_rows` closes it when the row
goes. The menu's first frame starts its clock (`App::time_menu`), and `theme::menu_opened`
says how much of it shows by then. Every item has its target from that first frame.
`App::menu_button` says which row shows the button for its menu.

`src/app/arrival.rs` times the tree coming up on a new root, which `App::re_root` starts.
As with the menu, the first frame that draws the tree starts its clock
(`App::time_arrival`); both clocks are the `FrameClock` of `src/app/frame_clock.rs`.
`theme::row_arrived` says how far up each row is by then, and `raise` in `src/ui.rs` mixes
the text of the drawn rows back toward their grounds with `Shades::risen`. It is off
without `App::is_shimmer_on`, and while the terminal's colours are unknown.

`src/app/glide.rs` draws the tree's way to where a jump took it, and the tree's or a
page's way to where the wheel scrolled it. The view itself moves at once, so keys and
requests see where it rests, and `App::glide`, called last in `App::advance`, works out
how far from there the frame shows it. `App::drawn_offset` and `App::drawn_cursor` are
what a view draws and what the pointer is tested against, and `App::offset` and
`App::cursor` are where the tree rests. `App::drawn_page_offset` and `App::page_offset`
are the same two for a page.

`src/app/unfold.rs` brings the rows of a folder that opens out from under it.
`App::unfold`, called right after `App::glide`, compares the keys of the rows with those
of the last frame and starts a `Run` for each stretch of new ones that is on screen, over
`theme::UNFOLDS`. When there are more than `FOLDS` (6, in `src/app/row_lines.rs`) such
stretches, their rows come up where they stand instead. `App::drawn_lines` is what the
views draw and the pointer is tested against, less the rows that have yet to come out,
while `App::tree_lines` is where the tree rests. Three kinds of row don't count as new: a
row that several folders shared and that has split, a deleted file's row, and the row of a
file in flight. A run stops moving rows once the view or the cursor has gone on, and then
only brings up their text. `Unfold::opening` says how strongly the folder above a run is
lit, which `TreeView::draw_opening` draws in the colour of the newest call at work inside
it.

A jump runs on a clock, over `theme::GLIDES`, and a scroll to the agent's work over
`theme::AGENT_SCROLLS`, which `App::glide_from` starts. Rows that come or go above a glide
leave it to finish, because `App::refresh_rows` with `Cause::Agent` holds a row at
`App::offset_after_glide`. These start no glide: a finger's swipe, a single step, a row
held in place as others come or go, a change of the tree's height, and anything without
`App::is_shimmer_on`.

A scroll has no clock, because the next turn can come at any time. `Coast` keeps how many
rows are left to show, adds each turn to them, and has `theme::coasted` shrink them by the
time since the last frame. `Glide` holds the tree's, and `Page` in `src/app/page.rs` holds
a page's beside its `View`. Only whole rows are drawn, and no constant says which scroll
is fast. Turns that come one at a time show at once, because less than a row is left by
the first frame, while quick ones add up. Without `App::is_shimmer_on`, every scroll shows
at once.

`Coast` drops what is left when anything but the wheel or a refresh of the rows has moved
the view since, and a jump then sets out from where the last frame drew the tree.
`App::refresh_rows` carries a scroll in progress on with `App::carry_coast`, so a call or
a new file doesn't cut it short. As the rows go by, `App::glide` records the one now under
the pointer with `App::rest_pointer`, so the next frame's `App::note_shift` sees no shift
and the hover stays. While a page is drawn short of its rest,
`App::drawn_page_cursor_rows` keeps the cursor the wheel drags at the edge of what is
drawn.

`src/app/shimmer.rs` owns the live activity. The event loop calls `App::advance(now)`
before every frame. While folders may open, `App::follow_agent` reveals each file of the
shown family whose touch `Touch::reveals`, until `FOLLOW_FOR` (3 s) after its call ends.
`Tree::sift` opens the folders above it to that file alone, and `App::refresh_rows` with
`Cause::Agent` keeps the cursor on `App::selection`, what the user last put it on, and one
row on its line of the screen. That is the first of these that was on screen and still has
a row after the refresh: each of `App::rows_to_keep`, which the agent works on while the
tree is its own, the cursor's, the one under the pointer, and the view's first row unless
the view is at the top. So a cursor on `crates` whose row becomes `crates/core` is on
`crates` again once the row splits. A call that creates a file is heard before the watcher
lists the file, so a touch counts as revealed only once its row is there. Every jump to a
file, `f`'s and those of the modules below, ends with `App::show_folder`, which scrolls
the folder's row onto the screen when both fit. `src/app/on_disk.rs` gives the files the
watcher sees change while a command runs to that command's call, through
`Store::files_changed`, which leaves no badge and reveals each. It lists the folders they
changed in, or none when there are more than `FOUND_LIMIT` (200). `Store::changed_below`
lights the row of a file that git ignores, or of the first closed folder on the way down
to it from the topmost ignored one (`Tree::ignored_front`), and opens nothing. A closed
folder's row also shows the touches on what is inside it, so `ShownTouches::on_row` leaves
out those on ignored files when git doesn't ignore the folder. Once a command would light
more than `FOUND_LIMIT` such rows, `App::fronts` in `src/app/on_disk.rs` gives it the
topmost ignored folder above each file instead, or nothing where there is none or when
those folders are more than `FOUND_LIMIT` too. `advance` then closes the folders activity
opened once `[auto_collapse] delay_seconds` passes after the last call below them ends, by
`Touch::ended_at`; a user fold change claims a folder for the user, and so does the cursor
in it. The frame tick runs only while `App::is_animating(drawn_at)` finds a touch under
the root, other than on the root itself, that shimmers (`Cascades::shimmer`, which the
tree view shares), a file in flight, line counts running up or a folder's rows coming out,
or a menu, a new root's tree or a change in the corner still on its way in the frame on
screen, so the frame that clears them is always drawn. A name that only glows after its
call draws every `COOLING_FRAME` (250 ms) instead. One sleep wakes the loop at
`App::next_wake(now)`, the soonest of the next auto-collapse, the next second a row counts
for a running call while the shimmer is off, a due move to the agent's directory, a due
scroll to its work, a folder waiting to open and the end of a tap's wait for a second. A
faster tick runs in its place only while `App::is_gliding()` or
`App::is_stroking(drawn_at)`, so nothing runs while nothing is lit, moving, opening,
gliding or waiting.

`src/theme/shimmer.rs` holds the light itself, as pure functions of a call's age and a
cell's place: `Shimmer::look` says how far a cell's text and ground have gone, and
`Shades::light` mixes the light's colours so that the terminal's own text keeps 4.5:1 on
the brightest ground. Its `Motion` says what the light does on the row: cross it, write or
strike its name, land on it whole after a flight, or press on it.
`src/ui/tree_view/light.rs` lays it over a drawn row, last of all, so nothing else in the
row knows of it. It draws every light on the row, the newest call's on top, from
`App::shown_touches()`, which leaves out the calls `[activity] kinds` hides. It skips a
denied call's light, and on the row of a folder that git doesn't ignore, the light of a
call on an ignored file inside it. Where `Shades` knows no colours, which `NO_COLOR` also
causes, the same lights draw as bold and an underline.

`src/app/cascade.rs` says when each light starts. When a call runs, or ended less than
`FOLLOW_FOR` ago, the first `advance` that finds its row on screen starts its light there.
`theme::light_starts` puts that start a little after the light before it on the row. So no
light depends on a call still running when a frame is drawn. `Store` keeps an ended call's
touch so that a quick next call doesn't cut its light short; § Core model says for how
long. Nothing starts while the pane is off screen or a page covers the tree.

It also runs a commit's light down the tree. The first `advance` that finds a commit's
touches lit gives each row on screen that they light a delay, in row order and by
`theme::cascade_step`, and `Cascades` keeps those delays until the light is out. The tree
view starts a row's shimmer once its delay has passed. A row that scrolls in later is lit
from when it shows. A push names no files, so it lights none. A new file's light waits in
the same table: `Cascades` notes each row that a call waits for, and the first `advance`
that finds the row starts its light there, with `Motion::Write`. A call and its row can
arrive in one batch, so `App::await_rows` notes the rows as soon as the store has the
call, before any rescan. A deleted file's row starts its `Motion::Strike` once the row is
a ghost. Rows that start in one frame take turns by `theme::stroke_step`.

`src/app/flight.rs` finds the one file that moved in a frame, and `src/theme/flight.rs`
holds how far it has gone. `src/ui/tree_view/flight.rs` draws it over the finished rows.
Its new row waits with `Motion::Land`. When several files moved, or the new row is off
screen, `App::flight_among` gives none and the new rows are written in.

`src/app/tally.rs` runs up line counts. `App::note_recounted` keeps what each path counted
before git's newest read. `RepoView::counted_root` is the root its counts are for, so a
new root's first read is not taken for a change. `App::note_tallies` starts a `Tally` on
each row on screen whose file a followed call edited or created, and on a closed folder
above one, while the Git column shows. It runs after `note_cascades` in `advance`, because
a new row's count waits for its name. It also has the light of an edit press on the name
once it has crossed it, as hard as `shimmer::weight` says, unless a later call's light has
started there. While any of these plays, `App::is_stroking` keeps the glide's faster tick
running.

`src/app/activity.rs` owns the `[activity]` section, whose `kinds` picks which kinds of
call the feed and the tree show. `ActivitySection::shows` decides for one feed line: it
shows when the badge its call leaves is shown, or when the kind of the call's first record
is listed. A read badge shows under `read`, and an edited, created or deleted badge under
`write`. A committed or pushed badge shows under `write` or `git`, because a committed
file was usually written first. A shell command therefore shows under `shell` or `git`
from its start. One that reads a file also shows under `read`, and one that edits a file
in place or surely deletes one under `write`, both from its start. One that writes a file
any other way shows under `write` once it ends. `App::shown_touches` returns
`ShownTouches`, a borrowed view of the family's touches, on one path or on all those
within a folder, that finds a touch's feed line by call id and skips the touch when that
line is hidden, so a hidden call neither shimmers nor opens folders, and `f` passes over
its files. A touch whose line has left the feed still shows, because only the line says
what kind of call it was. A badge outlives its call's line, so `App::shown_badges` goes by
the badge alone. Auto-collapse's timing, the header, the footer's count of files written
outside the project, the `go` palette and following the agent's directory read the
unfiltered activity.

`src/app/prompted.rs` reveals the files a prompt named. `src/mentions.rs`, in the library,
finds them for both adapters: only the file system knows where the path ends in
`(see @app/[slug]).`, so it asks its caller which spelling exists, trying the text as
written first and at most 100 spellings a text. What reaches the app is absolute paths
that existed. `App::note_prompts` keeps the shown root's newest prompt, and `App::advance`
takes it before the live activity: it opens the folders above each path with `Tree::sift`
and leaves the cursor where it is, silently passing over a path the tree hides, and one
that git ignores unless `zg` or `[activity] gitignored` is on. It drops the prompt instead
when it is over 10 s old, since a Claude Code attach reads every prompt in the file, when
the last input is within `BUSY_FOR`, or while a palette, the search prompt, the feed or a
page has the keys. It never re-roots.

`src/app/references.rs` keeps, for each session family, the lines its root session's
replies named, newest reply first and at most `REFERENCE_CAP` a family, which `gr` lists.
`mentions::references` finds them for both adapters, under the same limit of 100 lookups a
text.

At startup `main.rs` reads `${XDG_CONFIG_HOME:-~/.config}/agent-filetree/config.toml`.
Before logging or the terminal starts, it takes each feature's section from
`config::Config` (`src/config.rs`) and builds the `Keymap` (`src/keymap.rs`) from each
feature's `keymap::Action` constants. `Config::finish` rejects any table no feature took,
and any bad key or value exits 1, naming the file and line. The keys are listed in
[reference.md](reference.md#keys).

`src/app/columns.rs` owns the `[tree]` section. `App::columns` is what the tree view may
draw: the columns `[tree] columns` allows, without size, lines and modified until `I`
shows them. `git` stands for the counts and words git gives a row's right end. The three
details line up at the right, each from the width of the rows' text that `Columns::new` in
`src/ui/tree_view.rs` sets, two cells under the pane's. `App::long_file_lines` returns the
`long_file_lines` limit, or `None` for `"off"`, and the tree view draws a file's line
count over it in bold.

`app::actions()` collects each feature module's `ACTIONS` for `Keymap::load`.
`Keymap::press` matches each key against `App`'s pending keys and count, and fires an
action once a sequence completes; `App::perform` hands the action to each feature module
in turn. While the feed holds the keys, `Keymap::press_in_feed` matches the feed's actions
in `app::ONLY_IN` first, so `inspect` can share `<Space>` with the look, and
`Keymap::press_in_review` does the same for a review's. `src/app/help.rs` holds the keys
sheet, which `?` opens. Its `SHEET` table, or `REVIEW_SHEET` in a review, groups, pairs
and words the actions by name, and a test fails when an action has no row there or a text
is too wide for a 28-column pane. The sheet runs a key or a row through the dispatch a key
press takes, except `quit` from its row, which quits from anywhere but a review.
`src/ui/help.rs` draws its lines, and `src/ui/palette.rs` lays them out, as it does the
`g/` palette's and the jump picker's. `src/app/palette.rs` holds what the three share:
moving over the lines a cursor can be on, clicking and scrolling them, and returning to
the filter line and closing from the results in `?` and `g/`. While `App::is_list_shown`
says there is nothing to list, as before the first hits of `g/`, only the filter line is
drawn, over the tree, which the wheel then scrolls. It also owns the `[palette]` section,
whose `spacing` key `App::palette_gap` turns into a number of blank rows. `areas` in
`src/ui/palette.rs` places the filter line and the results. With `spacing` on, it leaves a
blank row above and below the filter line, unless the palette is under five rows tall;
with it off, a palette at least 17 rows tall has one below. Before each redraw, the event
loop submits the tree's new scan requests, so folders a key or event expands get their
sizes and line counts.

`build.rs` finds the commit a build is made from: in `commit.txt`, which `git archive`
fills in through `.gitattributes`, or in a checkout, from git. `src/version.rs` turns it
into the `Version` that `--version` prints and that tops the keys sheet.

`src/app/help.rs` also owns the `[footer]` section. `App::is_key_hint_shown` reads its
`key_hint`. `ui/footer.rs` asks it whether to draw the help key, `ui/keys.rs` the row
above the footer, `ui/switch.rs` the switch's key, and `src/app/preview.rs` a peek's row
of keys. The line under a look doesn't ask.

The keys on screen: `src/app/key_hints.rs` picks them, as `Hint`s, from what has the keys
now: `App::key_hints` for the row above the footer, `peek_hints` for a peek's last row and
`look_hints` for the line under a look. `src/ui/keys.rs` lays out as many as fit, takes
each one's key from `App::key_for`, and places a `Target::Key` on it for a click.

Only the touched files: `src/app/touched.rs` binds `T`. `App::touched_files` reads them
from the shown family's badges and running calls, and `App::cut_to_touched` hands them to
`Tree::show_only` after each change. That cuts the tree to those paths and the folders
above them, and keeps the folds from before for `Tree::show_all`. `App::reveal` ends the
cut when it goes to a path that the cut leaves out. `src/ui/switch.rs` draws the switch in
the row under the header.

`src/app/pane.rs` owns the `[pane]` section. `App::pane_title` is the root's name, after
`title_icon` when that is set.

The header, the footer and the corner: `ui/header.rs` draws the project and its branch, or
the toggles of `ui/toggles.rs` while the pointer is on it, then its hint over the row
below. Otherwise `header::draw_place` draws that row: the root's path in `App::project`,
then the way on to `App::folder_above`, the cursor's folder once its row has scrolled off.
`ui::draw` gives a pane under 24 rows that row too while the root is not the project's
top. While `App::is_on_touchscreen`, it also gives `toggles::draw_bar` two rows under the
header for the same toggles as buttons, and `ground::raise_control` lays a ground under
the small controls of the footer and of a page over the tree. `ui/footer.rs` draws the
help key or the kept search, the line of a page over the pane where `corner::width` leaves
it room, and the counts, or a notice in their place, and words every `Notice`.
`ui/corner.rs` draws the icon at the footer's right end and what the agent is doing beside
it, which `App::agent_state` in `app/corner.rs` works out from the connection and the
shown family's feed, or the pointer to its file off screen, or the keys sheet's own line;
`ui/command.rs` shortens the command it names. `app/signs.rs` picks the sign of a call's
tool from `Signs`, for the corner's strip of recent calls, the feed and the rows.
`App::settle_corner` in `app/corner_motion.rs` takes what the corner says now and returns
how this frame draws it on the way there. `App::advance` notes which call the corner
names, so that a name stays for 1.5 seconds, and `App::note_input` ends its word on the
files the last turn changed. Each control draws within cells that do not depend on what it
says, so nothing moves under the pointer. `App::next_agent_change` and the 3 s limit on a
pointer resting on the header join `App::next_wake`, so the loop redraws when a running
command's seconds or a line's age change and nothing else would wake it.

Marks, copying and the mouse: `src/app/marks.rs` holds `Marks`, the marked absolute paths,
which `App::marks()` exposes to the tree view and the footer. `App::picked_paths()` gives
the marked paths, or the cursor row's when nothing is marked, to `src/app/context.rs`,
`src/app/insert_path.rs` and `src/app/yank.rs`. `src/app/yank.rs` fills
`App::take_clipboard`, which the loop writes as OSC 52 through `src/clipboard.rs`.
`main.rs` turns mouse capture and focus reporting on, and every restore path, normal exit
and the panic hook in `logging.rs`, turns both off and clears the pane's title, which the
loop sets to `App::pane_title` after the first frame that shows the root. The loop routes
`Event::Mouse` to `app::flow_for_mouse` with the time it read and every other input to
`flow_for_input`.

On a computer, Rex keeps the click that focuses a pane and sends only the focus gained, as
it does when a key moves the focus there. It does send an unfocused pane the pointer's
moves. So when the pane gains the focus, `App::focusing_click` decides whether a click
gave it, and the loop follows the focus with the press and release it makes up where the
pointer last was. `rex::HostMouse` (`src/rex/host_mouse.rs`) reads this Mac's mouse with
each mouse event and each focus gained. A mouse event that came while that mouse was in
use is its own, and then a click is a press just now with the pointer still in place. Any
other came from another machine's Rex, whose button nothing reports, and then a click is a
focus soon after a move. On a touchscreen it makes up no click, because Rex's iPhone and
iPad app sends the click itself.

Rex's iPhone app sends what a finger does as mouse input. Measured with
1.0.4-preview.2506, it sends:

- one turn of the wheel for each row a finger crosses, on the cell the finger is on, and
  after a flick more turns on the last cell, slower and slower, for about three seconds
- a press and its release at once for a tap, for a finger held in place, and for a tap
  with three fingers; on an iPad, nothing for a finger held in place
- nothing for a tap or a drag with two fingers, or for a sideways swipe
- no moves, and nothing when a finger lands for a swipe or lifts after one

An iPad's trackpad or mouse differs from that in what it sends:

- a press, then its release 51 to 216 ms later, and the same for the right button
- the cells it crosses while a button is held, and no moves while none is
- turns of the wheel that all come on the pointer's cell
- the press that gives the pane the focus, right after the focus gained

A computer's mouse reports a move to a cell before it presses or turns the wheel there. So
`App::note_pointing` looks for a finger only where no such move came, and only while Rex
says the pane is on a phone or a tablet (`TouchInput::device`): some terminals report no
moves at all. There, `flow_for_gesture` in the event loop waits up to `TAP_SPAN` after a
left press for its release. When none comes, it calls `App::hold_press` before it passes
the press on, so the press already goes to a mouse's target. Any other button is a
mouse's. A turn of the wheel counts as what the last press came from, or as a finger's
once two turns in a row each go on to another row the way a finger takes the rows, in one
direction and within `CROSSING_GAP` of the turn before (`Turn::is_crossed_to`). One such
turn is not enough, because a mouse can drift over a row's edge as its wheel turns. Turns
on one cell never show a mouse, because a short flick sends those too.
`App::note_new_size` goes back to a finger and drops a mouse's press, because a phone and
a tablet are the same `Device`. It is not called for a size that the look's own zoom gave
the pane, which `App::take_look_resize` tells, even when a frame opened the look before
the loop read the resize. The question is due at the start. `App::ask_device` makes it due
again on a new size, on a focus and on such a press or turn from a computer, once for each
cell. While an answer is on its way, it waits for that answer and is then asked once more.
`App::take_device_question` hands it to the loop. When the answer names another device,
`App::device_found` forgets the mouse's last cell and the pointer, so a touch on that cell
is a finger's. From then on a touchscreen counts as used by a finger, and a computer as
used by a mouse, until the next input says otherwise.

The first press on a tablet comes while Rex's last answer is still the computer, and the
answer, the tablet's size and the release can follow it in any order. So
`App::is_press_timed` also has `flow_for_gesture` time a left press in Rex that no move to
its cell came before. When that press, or one of another button, is a mouse's and only its
drags and release follow it (`TouchInput::is_first_press`), `App::device_found` keeps the
mouse, its pointer and its press, and `App::note_new_size` ignores the first size after
the answer.

`src/app/touch.rs` holds that and what a finger does. Its `Pointing` is the mouse or the
finger. For a finger, `App::aimed_at` turns the target under it into the cursor's row.
`App::swipe` moves the cursor of the tree or of an open menu by one, the way the finger
goes, or scrolls what else the swipe started on. `App::tap` keeps a tap on the tree or on
an open menu as a `WaitingTap`. A second within `DOUBLE_TAP` opens the menu or closes it.
`App::next_wake` covers the end of that wait. When it is up, the event loop calls
`App::finish_tap`, and `App::act_on_tap` does what one tap asks. `CursorState::Tapped`
lights the row meanwhile. While a menu is open, `App::reachable_at` gives a finger the
menu's highlighted item wherever it is. A swipe takes the pointer away, and
`App::menu_button_row` in `src/app/mouse.rs` then gives the menu's button to the cursor's
row. Before a finger's press or release looks for its target, `App::touched_cell` moves it
onto a small control within `FINGERTIP` of it, which `App::nearest_control` finds in the
hit map. `App::turn` there picks `App::wheel` or `App::swipe`, which share
`App::scrolled_at` and `App::scroll`.

All of a swipe scrolls what is at the first cell it came to where something scrolls, which
`TouchInput::swipe` keeps with the place and time of its last turn. `Swipe::goes_on` takes
the next turn as part of it within `SKIPPING_GAP`, because a fast thumb skips rows, or
within `SWIPE_PAUSE` when the turn comes under the same `FINGERTIP`. `App::note_pointing`
ends it on any mouse event but a turn.

`src/app/mouse.rs` works from a hit map: as `ui::draw` draws a thing the pointer can rest
on, it places a `Target` over its cells with `App::place_target`, and a later target lies
over an earlier one. `App::set_areas` places the tree's rows and each folder's icon, and
`App::place_toggles` the header's toggles. A new control adds a `Target` variant and its
arm in `App::click_target`. A left press records its target and what the row or feed line
shows, a path or a call, and the release clicks that when it is over the same cells,
because the rows can change in between. After a user's change that leaves the cursor on
its node, `App::refresh_rows` holds the pointed row on its line with `View::hold`. After
any other cause it holds the row the agent works on or the cursor's while one is on
screen, so rows can slide under the pointer. `App::note_shift`, at the end of
`App::advance`, clears the hover when another row or feed line has slid there. A press
within `SHIFT_GRACE` of that goes to the one that was there before. The wheel scrolls the
tree with `View::wheel`, which leaves the cursor behind until something moves it.
`App::reachable_at` leaves out the targets a palette or the menu covers, for a press and
for a hover alike, so nothing lights that a click cannot use. `Mouse::spent` remembers the
last clicked key, list item or corner's words for a call until the pointer moves, so what
its click uncovers neither lights nor takes the second click of a double-click.

What a click, a drag of the rule and the wheel do to the feed is in `src/app/feed.rs`. The
rule is the one control that acts on the press. A feed that doesn't hold the keys stays on
its newest line at each draw until the wheel scrolls it back, which is its
`Mode::Scrolled`.

`src/app/toggles.rs` holds what each toggle runs and the `toggle_details` action, and
`src/ui/toggles.rs` draws the toggles. A clicked toggle runs its action through the
dispatch a key press takes. `hint` in `src/ui/toggles.rs` words what a click on the
hovered toggle does at each draw. `src/app/context.rs` queues a `ContextJob` that
`event_loop::spawn_context` starts both sinks and returns `ContextSinks`, which routes
each job by the agent watch `main.rs::spawn_follower` sets whenever the pane's Focus
changes agent. For OpenCode, `opencode::send_context` debounces the job and puts or
removes the session's `agent-filetree` instructions entry. For Claude Code,
`claude::context::write_context` writes
`<state>/agent-filetree/claude/<session_id>.context`, atomically at mode 0600, holding the
companion's pid on the first line and `context_entry`'s text after it. Its file I/O runs
in `spawn_blocking`, off the UI loop's thread. A clear removes the held context whichever
session it names; when the shown session changes it moves the held context to the new
session's file and removes the old one; on quit it removes the held file, so the pid check
covers only a crash.

The preview's core is the library's `preview` module (`src/preview.rs` and
`src/preview/`). It reads at most the first 1 MiB of a file, spots binaries by a NUL in
the first 8 KiB, highlights with syntect and two-face's `ansi` theme, whose slots `SLOTS`
in `src/preview/highlight.rs` replaces with those that terminal themes tune for each part
of code, and renders control characters inert in caret notation. One `Previewer` thread
reads the first path that opens at once, and of those that follow within `PREVIEW_PAUSE`,
100 ms, only the last (`Jobs` in `src/preview/worker.rs`). It caches file results by path,
length and modified time. The app requests a file as its peek or page opens, and for a
folder its diff. The loop submits the request before drawing and once more after it, and
results come back as `AppEvent::Previewed`.

A file's peek and page: `src/app/preview.rs` holds which of them shows (`Mode`), what
going back from a page returns to (`Back`), and the one `Loader` both read, so opening a
second file closes the first. `App::show_on_page(path, line)` is what `App::open_at` calls
after moving the tree cursor onto the file, for content search and `gr`, and `gr` calls
after re-rooting at the folder of a file outside the root. With `P` on,
`App::follow_cursor` moves the peek under the cursor once before each draw, so a held key
asks for one file a frame and the `Previewer` reads only the first and the last.

A step never blanks the page. When the page goes to another file or view, `PreviewState`
holds the one on screen as a `Shown`, its content and its laid-out `Page`, until
`App::apply_preview` takes in the next. `App::shown_path`, `shown_kind` and
`shown_content` give what is on screen, for drawing, and `App::preview_path` and the
`Loader` what was asked for. `App::time_page` starts a clock at the first frame that waits
and drops the held page after `SLOW`, 200 ms, and `App::next_wake` wakes the loop then. A
call's page runs the same clock to say that its diff is loading. `/` sets the page aside
the same way, as a `PageAside` in the search's `Start`, for `<Esc>` to put back.

A peek puts lines under a tree row that are no row, so the tree's scroll counts lines and
its cursor counts rows. `src/app/row_lines.rs` alone turns one into the other: `RowLines`
holds the row count and the one block under a row, and answers which line a row is on and
what a line holds. `View` scrolls by it, and `App::row_at`, following and
`ui/tree_view.rs` ask it. `App::reflow` runs every change to the block and keeps the
cursor's row on its line of the screen.

`src/app/peek.rs` picks which lines a peek shows in its height, and `src/app/page.rs` lays
a page out: `Rows` wraps a file's lines or a `Patch` to a width as `PageRow`s, remembers
where each change starts, and `Page` keeps the cursor on its line when the width or the
content changes. `src/app/wrap.rs` picks where a long line breaks, and a long value on a
call's page, and `src/app/indent.rs` tells a file's indent unit from its lines and how
deep a peek, or a page under 60 columns, draws each one, so a line keeps its column when
its peek becomes a page. `src/preview/scope.rs` picks the functions and types out of the
lines git names hunks after, by the words that open one in the languages it knows, and
drops the modifiers before that word. A row says which bytes of its line it shows and at
which column, so the content stays the file's own text. `ui/peek.rs` and `ui/page.rs` draw
them, `ui/trail.rs` draws the calls on the file, and `ui/code.rs` slices a styled line and
puts a changed line on its ground. While a page covers the pane, `ui::draw` draws neither
the tree nor the header, only the open feed under the page, and leaves the tree's height
alone, so going back finds its scroll. The feed can hold the keys under a page:
`App::are_keys_on_feed_lines` says so, and the page's cursor then lies on the fainter
ground. From `BESIDE_MIN_WIDTH`, 100 columns, the page draws in a frame that `ui::split`
puts beside or below the tree.

Pictures: PNG and JPEG files, spotted by their magic bytes, become pictures instead of
text. `src/preview/picture.rs` refuses one over 50 MiB, or over 50 MP by its header,
without decoding it; otherwise the `Previewer` thread decodes it and scales it down to fit
1024×1024. `main.rs` asks the terminal which image protocol it speaks once it is raw
(kitty in Rex), falling back to half-blocks. `src/app/preview.rs` turns a loaded picture
into ratatui-image's `StatefulProtocol`, and `ui/page.rs` draws it into the page's body,
resizing and encoding it when the area changes. A peek names a picture's size instead.

Terminal colours: once the terminal is raw, `main.rs` asks it for its foreground, its
background and ANSI slots 0–15, and `src/terminal_colours.rs` reads the replies for up to
200 ms. The request ends with DA1 (Primary Device Attributes), a query every terminal
answers, so its reply ends the read early. `main.rs` doesn't ask when stdin or stdout
isn't a terminal, or when `NO_COLOR` is set. Without an answer for every colour there is
no cursor band, and cursor rows and a pressed control draw in reverse video. `main.rs`
asks before the image query, because a late DA1 reply to the image query could otherwise
end the colour read early. The image query drops colour replies that arrive while it runs,
so a terminal that slow gets its band the next time the pane gains focus. Both this read
and the one on focus, below, build the shades through `App::shades_for`, which puts
`[theme.palette]`'s overrides in place of the reported slots first. The band's contrast
steps then cover the overrides, and an override survives a theme switch. `ui::draw`'s last
step can't do this for the band, because band cells already hold RGB values rather than
slots; it handles every other cell drawn in a slot.

Each time the pane gains focus, the loop asks for the colours again
(`terminal_colours::ask_again`), unless start-up didn't ask, so the band follows a theme
switch. It writes the queries between frames, where they can't land inside an escape
sequence ratatui is writing, and without DA1, whose reply crossterm would keep queued.
`ReplyFilter` reads the answer from its key presses, rather than `terminal_colours::read`
from the terminal, so no key or click is lost. Without an answer the band stays as it was.
While the pane is on screen but out of focus the loop asks every 5 s (`COLOUR_POLL`), so a
tree beside the agent follows the system's appearance; with the focus it never asks on a
timer, so no typed key can meet a reply. The terminal's own notice of a colour-scheme
change (mode 2031) stays off, because crossterm 0.29 can't read its report and swallows
the keys typed after it.

Diffs: a node that changed since the branch started opens in its git diff against that
commit. The `GitReader` finds it with each read of the root's status:
`git_status/since.rs` asks the review's `find_base` and counts the lines changed since.
Its `BranchStart` keeps the base and the counts of the committed files until a ref moves,
and counts the uncommitted ones on each read. `App::opening_kind` decides from that read,
and from what the agent changed since, with no git call of its own. A `PreviewJob` carries
the base to the `Previewer`. A file in another work tree under the root is diffed against
the start of that work tree's own branch instead.

The snapshot marks a wholly untracked folder but not the files in it, so a node with no
status whose nearest folder with one is untracked, with no changed path under that folder,
counts as untracked (`Tree::in_untracked_folder`). `d` switches the file on screen between
its diff and its lines, and a folder has only its diff.

`src/git_diff.rs` reads the diff with plumbing only, `diff-index` and `ls-files --others`,
through `commits::run_git`; it never runs porcelain `git diff`, which rewrites the index
and would set the watcher off. The `Previewer` thread runs diff jobs beside file jobs but
reads each diff again, since a diff changes when the index or HEAD moves.
`src/preview/diff.rs` styles the result into a `Patch` (`src/preview/patch.rs`), whose
lines each know their kind and their number in the new file, and a git read of the root
reloads a shown diff. That refresh always waits out the pause, since the diff it replaces
is on screen. `git_diff::list` sets the file order, and `DiffConfig` carries
`[preview] diff_groups` to the `Previewer` thread.

No external program draws a diff: `preview::load_diff` is the one way to read one for the
screen, for a file and for the page of a feed line. A review reads its own, below, into
the same `Patch`. To change how one looks, start from `src/preview/patch.rs` for its lines
and their styles, `src/app/page.rs` for its rows and numbers, and `src/ui/code.rs` and
`src/ui/page.rs` for the signs, the grounds and the drawing.

Review: `src/review.rs` and `src/review/` hold what needs no screen. `base.rs` finds the
commit a branch started from: where it left the branch it was created from, else the
default branch, else the last commit. `git_diff::read_since` reads the work tree's diff
against that commit in two git calls, however many files changed: `diff-index` for the
tracked files and `ls-files` for the untracked ones. A file that left the index but not
the disk, or whose name git quotes, takes one more. `section.rs` puts each file in its
group, `comment.rs` finds a comment's lines again in a newer diff, `notes.rs` keeps the
comments and the viewed marks in one JSON file for each work tree and branch, and
`text.rs` writes what the agent gets. A `Comment`'s `remark` holds its kind, its `body`
and, apart from that, its `suggestion`: the code to put in place of its lines, or that
they should go. Only `text.rs` fences the code, as a `suggestion` block like GitHub's. The
code has to be exactly what the file should hold, so a `PatchLine` whose `text` shows a
line otherwise, such as with spaces for a tab, keeps the file's own in `source`.

One `Reviewer` thread (`worker.rs`) does all the reading and writing. It sends the whole
diff in plain text first, as a `Snapshot`, then each file in its syntax colours. A file
whose diff has the same digest keeps the colours it had. Notes to write wait in the
`Review`, one entry for each root and branch (`ReviewOf`), where newer notes replace the
waiting ones. `Workers::submit_review` queues them all before a read, and closing the
companion waits for the last write.

`src/app/review.rs` and `src/app/review/` hold the `Review`, which outlives its closing so
that it opens where it was left. `document.rs` puts every file's rows, from
`app/page.rs`'s `patch_rows`, and the comments between them in one list, and says which
rows the cursor can stop on. A `Spot` names a file, a line or a comment, not a row, so the
cursor stays on its line when rows come or go. While a review is open, `app.rs`'s
`dispatch` hands every action to `review::perform_open`, and the tree gets none.

`landing.rs` takes in what the `Reviewer` read, and `files.rs` holds the changed files,
then a stand-in for each other file that has comments. A `Snapshot`'s notes count only
when it is of another review than the one held, so a read never replaces comments written
since it was asked for. One of another review that comes without notes is dropped and read
again. A read that fails while files show leaves them up, and the footer says so through
`Notice::ReviewNotRead`. With no files, the screen itself says why. `arrival.rs` takes the
file and line of the tree or the page into the review. A file it can't place yet waits for
the read, and the keys typed meanwhile wait with it for the comment's box.

`src/ui/review.rs` and `src/ui/review/` draw it: across the look that
`App::ask_for_review_look` asks for, or in the pane. `App::lay_out_review` fits the rows
to the room before each draw. A submitted review goes through the `Paster` that `@` uses,
and `app/review/comments.rs`'s `pasted` takes the comments out only once the paste went
through, and only out of the review they were sent from. Text typed over one meanwhile
stays as a draft.

Name search: `app/search.rs` owns the `/` prompt and its matches. Each query change
cancels the last walk and queues a `SearchJob` tagged with a new generation; `Searcher`
(`src/search.rs`) walks that one folder on its own thread with the scanner's
`tree::walker`, streaming `Found` batches back through `event_loop::forward`, and batches
from an older generation are dropped. Once a walk is done, `Search::note_rows` adds the
matching names on the tree's rows that it left out, such as an ignored file's, and again
whenever the rows change. While the prompt is open, `Search` keeps the cursor, the scroll
and the folders opened since, so that each query's first match is found from where the
prompt opened and `<Esc>` puts all three back. `n` and `N` list a pick's folders with
`Tree::load_ancestors` so `Tree::row_order` orders it exactly, reveal it with
`Tree::reveal`, and drop a match the tree cannot reveal, so the count shows what `n` can
reach. Before each draw, the loop's `event_loop::Workers::submit` queues the walk along
with the scans and the preview's request, and `main.rs` keeps the workers until the
terminal is restored.

Content search: `app/grep.rs` owns the `g/` palette: its query, which shares
`app/prompt.rs` with name search, and its hits, which `HitList` lists under a heading for
each file and `ui/grep.rs` builds the rows of. `ui/excerpt.rs` cuts a text to its cells
and marks its matches, for these rows and the jump picker's. `<CR>` queues a `GrepJob`
tagged with a new generation; `Grepper` (`src/grep.rs`) runs one tool per job on its own
thread, `rg`, else `git grep`, else `grep`, found on the `PATH` it was given, and kills it
on cancel or past 200 hits. `Grepped` messages come back through `event_loop::forward`
while the search runs. Each is `Progress::Searching` with every hit so far, and the last
is `Progress::Done` with the search's result. `App::sort_hits` puts the hits of each in
order before `HitList::show` lists them: the files with a badge other than a read first,
then `Tree::row_order`, which follows the tree's rows as far as the tree has listed and,
below a folder it has not listed, puts folders first and then goes by name. `show` finds
the cursor's hit again by its path and line, and holds it on its screen row as far as the
lines allow. Opening a hit calls `App::open_at`, which reveals its file and opens its page
at the line, and closes the palette.

Outside changes: the library's `watch` module (`src/watch.rs`) watches the folders whose
listings show, plus the git files a read of git depends on, which `GitDirs::is_read`
names: the work tree's `HEAD`, its log and its `index`, and what the worktrees of a repo
share, which is the remotes' branches, `packed-refs`, `config` and `info/exclude`. Each
new root brings its own git dirs. On FSEvents it watches the root once, recursively; on
inotify and polling it watches each folder on its own and releases it when the folder
collapses. In a repo on inotify, `WorkTree` (`src/watch/work_tree.rs`) also watches every
folder that git doesn't ignore, from a thread and a `notify` watcher of its own, and keeps
up as folders come, go and move and as a `.gitignore` changes. When watches run out it
gives all of its own back, because the user's other programs share the limit, and tries
again every 5 minutes (`RETRY_INTERVAL`). A folder that shows and finds no watch left
makes it do the same. On inotify `Watcher::rewatch`, which `event_loop::run` calls before
applying a batch, watches a folder again when the batch names its parent, because a folder
deleted and made again at the same path is a new inode. A `Watcher` polls instead when the
native backend cannot start or the folders that show find no watch left even then. One
thread batches events for 200 ms from the first and sends `Changes`, naming each changed
path, back through `event_loop::forward` as `AppEvent::Changed`. `App::apply_changes`
lists the folder of each path again with `Tree::relist`, which skips a folder whose
listing doesn't show and keeps the nodes of entries still there; after lost events it
lists every shown folder. Before each draw `Workers::submit` hands the watcher
`Tree::shown_folders`, and expanding a collapsed folder lists it again. On a git change, a
changed path or a rescan that changes a listing, `App::apply_changes` asks `GitReader` for
a fresh read, unless `Tree::is_ignored` says that git ignores everything that changed, as
during a build or an install. FSEvents can lose an event without saying so, so on FSEvents
the batching thread also asks for a rescan every 10 s (`RESCAN_INTERVAL`), alone or on the
batch it is sending. That rescan leaves `Changes::git` unset, so one that finds nothing
new neither redraws nor reads git. It also shows when `fseventsd` stops reporting:
`Changes::quiet` says that no raw event of any kind came since the last periodic rescan.
When a quiet rescan finds that an entry came or went (`Relisted::Entries`) and the next
one is quiet too, `WatcherHealth` (`src/app/watcher_health.rs`) is `Silent` until an event
comes, and the footer says so. A size or a time that changed is no evidence, because
FSEvents reports a write only once the file is closed.

Git status: the library's `git_status` module (`src/git_status.rs`) runs up to five git
calls through `commits::run_git`, which strips inherited `GIT_*` variables.
`rev-parse --show-prefix` finds the root's place in the repo, and failing means no work
tree. `status --porcelain=v2 -z --branch`, with flags that override the user's `status.*`
config, gives each entry and the branch. Plumbing `diff-index --numstat -z -M HEAD` gives
line counts, skipped on an unborn branch or when no tracked file changed. When a whole
folder is untracked, `ls-files --others --exclude-standard -z` names the files in it. Both
name the paths `status` listed, up to `MAX_NAMED`, 100, because without them git looks at
every file in the repo again. The thread counts each untracked file's lines as added: up
to `MAX_COUNTED_FILES`, 1,000, files of 1 MiB each, and past that many it counts none.
`with_folder_sums` then gives each folder the sum of the files below it, so a row looks
its counts up by path, closed folder or file. Every call passes `--no-optional-locks`,
which also keeps the agent's own git commands from meeting our lock, and turns off git's
index threads, which double the CPU time of a read. Line counts use plumbing because
porcelain `diff` rewrites the index anyway: a rewritten index would reach the watcher as a
git change and ask for another read, a loop. Paths are parsed as bytes. `root_statuses`
keeps the entries under the root and gives each folder its strongest entry's status by
`status_rank`; ignored entries don't roll up, and nothing is pushed down into a wholly
untracked folder. A folder whose contents are all ignored, but which no pattern names,
isn't marked as a whole; each file in it is. `GitReader` is one thread: it coalesces a
burst of requests into one read of the newest root, and sends a polled read only when it
changed. `src/git_status/pace.rs` says when it reads. A change after a quiet time is read
at once. In a burst, reading rests until it has taken no more than a fifth of the time, or
a twentieth while the pane is out of focus. The poll is for changes no event tells of. It
starts at 5 s (`GIT_POLL` in `main.rs`) and doubles each time it finds nothing or fails,
up to 30 s with the focus and 5 minutes without, and getting the focus catches up at once.
While the focused pane's root is a folder inside its work tree, or the watcher polls or
has no `WorkTree` watching all of it on inotify, the poll stays at 5 s, because
`Watcher::sees_work_tree` says that a change can go unseen. So it does while
`App::is_watcher_silent`. Results come back as `AppEvent::GitRead` tagged with the root
they read, and `app/git.rs` drops one for another root and ignores one that matches what
is already shown. Reads are asked for at startup, on a re-root, on outside changes, a
`Gap` or a git rescan; the event loop submits a raised request at the top of each turn.
When a write, shell or git Activity ends, it brings the next poll forward to 5 s, in case
an event was lost, or reads at once when the watcher does not see the whole work tree. In
a repo, the header shows the branch or detached short commit, `⇡N ⇣N` ahead and behind and
`N changed`, its hint adds the shown family's newest git or gh call, such as
`committed 16m ago`, and, when `[tree] columns` lists `git`, the tree view ends a changed
file's row, and a closed folder's, with its line counts. Outside a repo all of these hide.
`App::project` is the git worktree that holds the root, or the root outside git, and
`App::main_checkout` names it by its main checkout's folder when it is a linked worktree.
`App::note_project` finds both at startup and on every re-root, so the header names the
project before git answers. It runs again on each read of git that changes what is shown,
because a repo may have appeared or gone away.

Ignore rules: a read of git doesn't name a folder made after it, and the files in such a
folder change before the next read lands. So `App::note_ignored` (`src/app/ignored.rs`),
the first step of `App::advance` that asks about git, judges paths before the frame opens
a folder: those the shown family touched, however long ago, those that changed on disk and
those a prompt named. `T` asks for that before it first cuts the tree down. The library's
`IgnoreRules::top_ignored` (`src/ignore_rules.rs`) reads the `.gitignore` files from the
repo's top down to the path, and the repo's `.git/info/exclude`, which its worktrees
share. `main.rs` reads the user's own file for every repo (git's `core.excludesFile`) once
and passes it in. The walk stops at the topmost ignored folder and reads nothing inside,
so a repo in there is ignored too. A path that is gone counts as a folder, though git
takes it for a file, because a call that deletes an ignored folder still names it. What it
finds goes into the tree's snapshot as `Ignored`, so every later question gets the same
answer.

git applies ignore rules only to files it doesn't track, so a folder that holds a file in
`Repo::tracked_ignored` is never ignored whole. After a read, `GitReader` lists those
files with `ls-files --cached --ignored`. That takes about as long as the status, so it
runs only for a new root, a changed index or after a failure. When it fails, the root's
last list stays and the status still arrives. `App::keep_ignored` judges the ignored paths
again on each read of git, because a read that started before the folder was made doesn't
name the folder, and git never names what a repo below the root ignores. It also marks a
folder whose own `.gitignore` ignores everything, because git names only the files in one.
git's own status for a path always wins.

`src/app/git.rs` also owns the `[branch_row]` section. `App::shown_upstream` returns the
upstream's name when the `upstream` key is on, and the header's hint draws it after the
branch. The name shows whole or not at all, and gets a narrow row's room before the git
call does.

Launching: `app/launch.rs` binds `e`, `t`, `gx` and `gq`. `App::to_edit` says what the
keys are on, for `e` and for the key hints that name it, and `App::is_peek_on_file`
answers for an open peek's own hints. `e` asks `rex::Link`, below, for a floating pane
that `launch::editor_float` describes; the others store a `Launch` for the node under the
cursor. Before the next draw, `Workers::submit` hands it to the library's
`launch::Launcher` (`src/launch.rs`), which resolves it with `launch::argv`: a Rex split
below the companion's own block; `open` or `xdg-open`; or `qlmanage -p`. The companion's
own block is a `rex::OwnBlock` (`src/rex.rs`), which `main.rs` builds from `REX_BLOCK`;
unset or empty means the companion is not in Rex. `launch::spawn` starts the argv in its
own process group with no terminal and reaps it on a detached thread. It keeps stderr only
for `rex`, whose message names a bad block or flag, and discards it for the openers, whose
apps would inherit the pipe. Every failure goes to the log. A user `quit` records its
intent on `App`; after restoring the terminal, `run_tui` calls `hand_over`. It queues the
review's notes on the `Reviewer`, then the `Unzoom` of an open look on `rex::Link`. After
a user's quit, `Request::GoToAgent` goes behind it, so focus returns to the pane the
companion opened from once the layout is back. `stop_workers` then waits up to
`rex::CALL_LIMIT` in all for the queued calls, pastes included, and leaves behind one
still running.

Rebuilding: `app/rebuild.rs` binds `R` and finds the checkout of agent-filetree that holds
the agent's directory. `event_loop::run` runs that checkout's `.mise/tasks/build` as a
task beside the loop. Once it succeeds the loop ends as a quit does, and `main` replaces
the process with the program it was started as, so the pid, the pane and the arguments
stay and the new build follows the same session. A failure goes to the log and the footer.

Adding a path to the prompt: `app/insert_path.rs` binds `@` and stores the `Paste` that
`pane_paste::paste_paths` builds. Its text is one paste per path, because OpenCode
collapses a long paste into a chip, and each is bracketed, so no character in a path acts
as a key press. Before the next draw, `Workers::submit` queues it on the library's
`pane_paste::Paster` (`src/pane_paste.rs`), one thread that runs
`rex send -b <pane> -- <text>` for each paste in order. What became of each paste comes
back as `AppEvent::Pasted`: a failure shows in the footer, and a review's success takes
its comments out. `rex send` without `-b` falls back to another pane, so the pane is a
type, `AgentPane`, built only from a non-empty `--pane` and an `OwnBlock`, and nothing is
sent without one. `Paster` runs rex through `rex::run`, which waits and returns why it
failed.

Rex: `rex::Link` (`src/rex/link.rs`) is one thread that runs `rex` for the companion's own
pane, so the loop never waits on it. `App` queues each `rex::Request` but `FindDevice`,
`Workers::submit` hands them over, and what Rex answers comes back as `AppEvent::Rex`.
`Workers::submit_rex` sends `FindDevice` when `App::take_device_question` says to, because
many events raise that question and one answer settles them all. Each call, a paste's
included, runs in its own process group, which is killed after `rex::CALL_LIMIT`, 5 s, and
the call then fails like any other. `Request::Locate` reads `session.view`, which
`src/rex/place.rs` turns into the pane's `Place`: its window, its share of the window's
width, whether it is zoomed and whether it has the focus. The loop asks for the place once
at start, after focus reporting is on, so a companion opened beside the agent draws out of
focus at once; a focus change the terminal reports outranks the answer.
`Request::FindDevice` asks for the pane's `size`. In the answer, `src/rex/device.rs` finds
the pane's owner, the Rex app the user last used it from. While the pane has no owner, it
takes the last app that asked for a size. Then it reads from `client.inspect` whether that
app runs on iOS. A phone becomes the owner of a Mac's pane only with its first touch, so
that touch is still a mouse's. Zooming goes by window, because `rex zoom -b` also focuses
the pane and shows its window. `Unzoom` first checks that the companion's pane is the one
zoomed, and answers with the place the pane has after it. `Float` wraps its program in a
shell that focuses the companion's pane once the program is done, because Rex picks the
next pane by its place in the layout; one that can't open comes back as
`News::FloatFailed` for the footer. While a look is open, the thread reads the agent's
`program_status` every second (`STATUS_POLL`), and `src/rex/status.rs` picks the record to
show.

Visibility: `rex::watch_visibility` (`src/rex/visibility.rs`) is a task that keeps one
`rex do` running for as long as the companion does. Its Lua script prints the session's
layout at start and after each change, and `src/rex/place.rs` works out from each whether
the pane's window is the shown one and nothing in it hides the pane, sent on as
`News::Visibility`. It reads the layout because the focus can't tell: the tree sits beside
the agent, out of focus and in view. Nor can the terminal's own visibility report (mode
2033), which Rex 1.1.0-preview.2 answers without ever saying a pane is hidden. When `rex`
stops, or a layout doesn't hold the pane, the pane counts as shown and `rex` is started
again after 30 s (`VISIBILITY_RETRY`). A key, a click or a gained focus also counts as
shown, since it can come before Rex's word.

The look: `src/app/look.rs` binds Space and `ga` and holds the look's stage. Space asks
where the pane sits, then asks for the zoom, and the look opens on the `Event::Resize`
that widens the pane; closing asks for the zoom's end and keeps the tree in its column
until the pane narrows, so no frame shows the tree elsewhere. The file stays drawn beside
it for as long: `App::keep_look` holds the cells and the round grounds of the look's last
frame, which `App::show_kept_look` draws again. No resize comes when Rex refuses or has
nothing to undo, so the place that answers `Unzoom` also ends the wait, unless it says the
pane is now only part of the window. Rex leaves the pane zoomed while another pane, such
as the editor's floating one, has the window's focus, so `LookState::unzooming` remembers
the zoom until Rex says it is gone, and `App::unzoom_again` asks again when the pane gets
the focus. A zoom the user made is never undone. `App::lay_out_look` gives `ui::draw` the
tree's column, the file's place beside it and the row `src/ui/look.rs` draws the agent's
status in. A pane that narrows by itself, as when Rex focuses another pane, closes the
look. `Asked` says who asked: Space leaves the keys where they are and falls back to the
pane, while the rung above a page (`App::climb`) gives the page the keys and does nothing
without room. Such a page's `Back::BeforeLook` makes going back from it close the look.
`App::expander` says what the control on an open file does, from the last place Rex gave,
which a new width of the pane asks for again, and `src/ui/expander.rs` draws that control
on a page's header and its frame, and on a peek's last row while that names no keys.
`run_tui` closes a look on the way out, before the focus goes back.

Recent folders: `zi` opens the jump picker and queues a `recent::RecentJob::Rank` for the
library's `recent` worker (`src/recent.rs`). `app/jump.rs` holds the picker's palette and
filters its places, and `ui/jump.rs` builds its rows. The worker runs
`zoxide query --list --exclude <root>` and, when zoxide lists none, ranks the root
history, the file `roots` under the state folder (`recent::history_file`), then sends up
to 10 folders back as `AppEvent::Ranked`. `main.rs` records the startup root, and a pick
queues `RecentJob::Record`, which rewrites the file through a rename. Every root change
goes through `App::re_root` in `app/navigate.rs`, which `-` and the picker share,
`app/follow.rs` calls on a session switch, and `app/agent_directory.rs` calls on a move to
the agent's directory.

The picker's `Offer` holds what it lists: `Ranking` until the worker answers `zi`, while
the picker takes the keys but isn't drawn (`App::is_palette_shown`), then `RecentFolders`.
With nothing to list the picker closes, or never opens under `go` and `gr`, and the footer
shows a `Notice`. Under `go` it is `OutsideFiles`: the picker opens already filled from
`app/outside.rs`'s record, with no job for the worker. The list is a copy, so a write that
lands while the picker is open doesn't move its rows. A pick re-roots at the file's
folder, because the tree can't reveal a path outside its root, with the cursor on the
file, or on the first row when the tree hides it. The root history doesn't record the
pick.

Under `gr` it is `References`, a copy of `app/references.rs`'s list. A pick goes through
`App::open_at`, which content search's hits share: it reveals the file and opens its page
at the line. For a file under the root that the tree can't show, the cursor stays, but the
folders above it may open. A file outside the root re-roots as a `go` pick does, then
shows at the line unless the tree hides it.

Activity feed: `ui/feed.rs` draws a rule, then one line per call, newest at the bottom.
`CallText` works out what a line names: a path's last part and its folder, skipping the
tree's root and its ancestors, a command shortened by `ui/command.rs`, or a commit's
subject. `LineView::fit` gives the row out in order: the gutter, glyph, outside mark, `+N`
and age keep their cells, trouble shortens the name, in its middle as `ShownName` does in
the tree unless it is a commit's subject, and a subagent's label, on its first line on
screen, or the folder gets what the name leaves. `ui/lanes.rs` gives each subagent's rail
one of the gutter's lanes, worked out each frame from every line the feed shows, on screen
or not; the pane's width sets how many lanes there are, and the gutter is drawn only while
a subagent's line is on screen. Every drawn string is stripped of control characters. The
rule gives the type of the one subagent at work, whose lines then go without it, or counts
several: those with a call in progress or one under 60 s old. `feed::last_git_call` words
the newest git or gh call for the header's hint: its outcome or git action, else `ran`, in
the feed's outcome style. `app/feed.rs` holds the feed's runtime state, its keys and its
`[feed]` config section: the feed starts closed, and can be shown, hidden, resized, and
given the keys with `enter_feed` (`<C-w>j`). Until a resize it takes a third of the rows
it shares with the tree, `feed.height` at most. While it holds the keys it is the active
region, and a key reveals the selected line's first path other than the root and its
ancestors; the feed hands the keys back when the shown family changes.
`App::keep_feed_cursor` keeps the feed's cursor on the same call when a full feed drops
its oldest lines or `O` hides or shows lines. When that call's own line is hidden, the
cursor goes to the nearest shown line before it; when there is none, or the call's line
dropped, to the oldest line shown.

Outside edits: `app/outside.rs` records, per session family, each path an edit tool named
outside the family's project, as its feed line holds it, and the realpath of each file an
edit wrote there, with when one last did. The project is the record's `projects`: the git
worktree holding the session's directory when the companion first follows the family, or
that directory outside git, then each other worktree of the same `repository` the agent
moves to. `repository` is the git folder those worktrees share, which `watch::common_dir`
finds. A worktree that joins drops the edits recorded under it, so a session followed live
and the same session replayed from its history count the same files. A path's `..`s are
folded, then its symlinks resolved, before it is compared with `projects`.
`App::fold_activity` fills the record from every batch. The footer's count and `go`'s list
read the realpaths, so a file spelled two ways counts once, and the feed's lines are
matched by the paths they hold. The record is apart from the feed because the feed drops
its oldest lines, and apart from the core's `Store` because the core doesn't know a
session's project. `FeedFilter`, in the same file, decides which lines the feed shows, by
`[activity] kinds` first and then by `O`, and which get the outside glyph. Its
`hidden_edits` counts only the lines `O` hides, for the rule above the feed. The feed's
cursor in `app/feed.rs` and `ui/feed.rs`'s `FeedView` share it, so the cursor always
indexes the lines on screen.

Inspect, the page of a feed line: a mode of the feed, `Mode::Inspecting` in `app/feed.rs`,
which stays under it, so whatever hides or leaves the feed closes it; any other session
switch closes it in `follow.rs`'s `show`. `App::inspected` gives the line under the feed's
cursor, and while there is one `ui::draw` draws it with `ui/page.rs` in place of a file's
page: the details `ui/inspect.rs` builds, as the page's first rows, then the current git
diff of the call's first path other than the root and its ancestors.

`app/inspect.rs` holds inspect's `Page` and its diff, and `app/preview.rs` the file's.
Each loads through a `Loader` of its own (`app/loader.rs`), which asks for one path's file
or diff and keeps only the results it still waits on. Both feed the one `Previewer`, which
drops every waiting job but the newest and sends no result for it, so only one of them
asks at a time. Before each draw, `App::take_preview_request` calls `App::follow_feed`,
which points inspect's loader at the feed cursor's call. Opening inspect suspends the
file's loader: its jobs stop, and what it shows stays. Closing inspect resumes it, which
asks again for a file or diff still loading, or for a fresh copy of a shown diff.
`Tree::reaches` refuses a path outside the tree, so inspect doesn't ask for its diff, nor
for a denied call's. `App::move_by_fields` scrolls the page's fields under `j` and `k` and
hands the cursor to the diff, since `App::is_page_cursor_shown` hides it above that. A
path behind a symlinked folder the tree hasn't listed yet still passes.

`main.rs` reads the system's time zone with `jiff` and hands it to `App::set_time_zone`;
`ui/inspect.rs`'s `details` takes it as a parameter, so its tests pin one.

Setup: `agent-filetree setup` registers the plugins at the Git tag of the binary that runs
it, because the plugin and the binary have to agree on what the hook records (ADRs 0007
and 0008). `setup::run` (`src/setup.rs`) takes its surroundings as three parameters: an
`Env` (the version, the running binary, `PATH`, both agents' config folders, and whether a
mise shim, the stand-in that starts a tool through mise, started it), a `RunCommand` that
runs a program, and a `Terminal` to ask on. `main.rs` builds all three, and refuses when
stdin or stdout isn't a terminal. `run` first checks that the first `agent-filetree` on
`PATH` is this version and not a shim, which fails in a folder whose mise config isn't
trusted. That isn't enough when a shim started `setup`: mise puts the real binary's folder
first on the `PATH` it passes on, even where an agent would find the shim. mise sets
`__MISE_SHIM` for a program started through a shim, so when it is set, `run` also stops if
any `agent-filetree` on `PATH` is a shim. Then `run` checks that GitHub has the version's
tag. It asks every question before it changes anything, and one agent failing doesn't stop
the other.

`setup/opencode.rs` edits OpenCode's config files itself, because `opencode plugin add`
can't move an entry to another version or set its options. It edits through
`jsonc-parser`'s syntax tree, which keeps the user's comments. It also offers to take the
entry of a plugin agent-filetree no longer ships out of `opencode.json` and
`opencode.jsonc`. `setup/claude.rs` drives `claude plugin` instead, because those commands
can install from a tag and set options. They have no way to move a plugin to another tag
except removing the marketplace, which deletes the plugin's options, so it reads them from
`settings.json` first, passes them back to the install, and checks afterwards that Claude
Code stored them. Before it moves a plugin that has saved options or is disabled, it
prints the `claude plugin` commands that finish the move by hand, because an interrupted
run would otherwise lose the options.

## What the companion may cost

The companion stays open beside an agent all day, so a change to it keeps to these limits.
The tests count what is done instead of timing it, so a busy machine doesn't fail them.

| While | The companion may | Tests |
| --- | --- | --- |
| it starts | list the folders it shows and read `git` once, and once more on Linux when the whole work tree is watched, and read no file for its size or lines until `I` shows them | `scans_are_queued_only_while_a_column_they_fill_shows`, `a_read_asks_git_for_the_lines_of_the_changed_files_alone` |
| nothing happens | wake about 4 times a second, half of that inside `notify`, draw nothing, and run `git` every 30 s with the focus and every 5 minutes without | `a_quiet_hour_polls_less_and_less`, `a_quiet_hour_wakes_the_pane_a_few_times_a_minute` |
| other programs change files | spend a fifth of the time in `git`, or a twentieth without the focus | `a_long_burst_leaves_reading_its_share_of_the_time` |
| a row glows | draw 30 frames a second, or 60 while a changed file's row moves, that look only at the rows on screen, and none while the row is off screen | `a_frame_over_20000_rows_looks_only_at_the_rows_it_shows`, `a_light_off_screen_asks_for_no_frames_until_its_row_scrolls_into_view` |
| the user types a search | look at no row for a letter, and compare a batch of matches with one other | `a_letter_typed_over_20000_rows_looks_at_none_of_them`, `a_batch_is_compared_with_the_match_shown_and_the_last_with_every_one` |
| a session grows | keep 500 feed lines and one entry for each file touched, and read the session file 1 MiB at a time | `a_read_holds_the_lock_for_one_piece_of_a_long_file` |

It never takes the lock on git's index, which `reading_leaves_the_index_untouched` and the
two like it in `tests/it/git_diff.rs` hold.

## Internal CLI: `crates/xtask`

`xtask` holds the logic behind the repo's mise tasks as subcommands of one `clap` CLI. It
is a workspace member, so `cargo nextest run --workspace` and clippy cover it; the
companion does not depend on it, so `cargo install --path crates/agent-filetree` never
builds it; and `publish = false` blocks an accidental `cargo publish`.

`src/` is laid out by role:

- `main.rs` parses `Cli`, calls `commands::run`, and prints a failure with the command's
  label. Nothing else.
- `cli.rs` holds the `clap` types only.
- `commands.rs` dispatches each `cli::Command` to its module under `commands/`, one per
  command (`commands/docs_gate.rs` for `docs-gate`), which holds the command's entry point
  and its glue: reading stdin, mapping a result to an exit code.
- `checks/` holds the repo checks `preflight` runs, `docs_map.rs` and `scrub.rs`.
- `harness/` holds one module per agent harness `try` drives. `harness/opencode.rs` holds
  what the OpenCode commands share, and `harness/opencode/` its `sandbox`, `turn`, `tui`
  and `live_test` (the `test opencode` target). `harness/claude.rs` is the `test claude`
  target, which runs one `claude -p` turn with `--plugin-dir plugins/claude` in a scratch
  `CLAUDE_CONFIG_DIR`. `harness/claude/tui.rs` is `try tui -t claude`. `harness.rs` holds
  the companion build and `PATH` both `try tui`s share with `test claude`.
- `git.rs`, `plugins.rs` and `step.rs` are the shared helpers: git calls, the plugin list
  and the step runner.

Each module keeps its unit tests at its foot. Tests of the binary, where a command has CLI
behaviour, live in a module named after it under `tests/it/`.

A task forwards to its subcommand in one `exec` line:

```bash
#!/usr/bin/env bash
#MISE description="Run the linters (read-only)"
#MISE raw_args=true

set -euo pipefail

exec cargo run -q --locked -p xtask -- lint "$@"
```

`raw_args` hands every argument, `--help` included, to `xtask`. mise runs a task from the
repo root wherever it is invoked, so cargo reads the repo's `rust-toolchain.toml` and
cargo config, and rebuilds `xtask` only when its source changed. `setup` forwards the same
way, so its `cargo run` builds `xtask`, and on a fresh clone installs the pinned toolchain
through rustup, before `xtask setup` runs.

Every git call `xtask` makes drops every inherited `GIT_*` variable, so a hook's `GIT_DIR`
cannot point git at another repository.

`src/checks/docs_map.rs` checks every doc, pointer file, crate and plugin is on the doc
landscape, which it reads from `docs/agents/documentation-rules.md` with `pulldown-cmark`,
so a `##` line in a code block is no heading and a nested bullet is no bullet.
`src/checks/scrub.rs` checks every fixture under `tests/fixtures/` for personal data.
Neither has a subcommand: `preflight` runs both. Scrub matches in Rust rather than through
`git grep`, so no `.scrub-patterns` entry reaches an argument list or an error message,
and it exits 2 on an error where a match exits 1.

`docs-gate` reads a PR's changed paths on stdin and its labels from `PR_LABELS`, so it
needs no repository and has no mise task: the `docs gate` workflow and the branch check in
`AGENTS.md` pipe paths into `cargo run -q --locked -p xtask -- docs-gate`. Its
`USER_VISIBLE` table and `USER_DOCS` list live in `src/commands/docs_gate.rs`.

`release-notes` checks that the Claude Code plugin's `version`, and the tag when it is
given one, match the workspace's version, then prints that version's `CHANGELOG.md`
section, and fails when the section is missing or blank. It has no mise task either: the
`Release` workflow runs it before it builds, and `docs/DEVELOPMENT.md` § Cutting a release
runs it by hand.

`release` publishes a release once its PR is open, or from a commit already on `main`: it
merges the PR, tags the merged commit, waits for the `Release` run and checks what that
published, through `git`, `gh` and `mise`. `docs/DEVELOPMENT.md` § Cutting a release gives
the order. It keeps no state of its own: it reads the PR, the tag and the runs from
GitHub, so a second run goes on from where the first stopped. `main` has no required
checks, so GitHub's auto-merge would not wait for any, and the command waits for each
workflow's run by name instead. A PR that it merges may change only the files a release
changes, because nobody reviews it. `src/commands/release.rs` holds the steps up to the
`Release` run, and `src/commands/release/check.rs` the checks after it. `release` has no
mise task, because it isn't an everyday command. Its tests run it against a scratch
`origin` with stub `gh` and `mise`.

`test` is the single test entry point behind `mise run test`. With no arguments it runs
`rust` (`cargo nextest run --workspace --locked`) then `plugins` (each plugin's
`bun test`); given targets, it runs only those, so the live tests, `opencode` and
`claude`, run only when named. It runs in the repository cargo ran in, not the caller's
directory, and stops at the first suite that fails, exiting with its status.

`src/step.rs` holds the runner shared by every subcommand that runs other tools: a `Step`
is a program and its arguments run in a directory, and `step::run` runs a list of them in
order with inherited stdio, stopping at the first that fails and exiting with its status,
through `step::first_failure`, which `preflight` shares. `test`, `setup`, `lint`, `format`
and `build` assemble their steps and hand them to it; `src/plugins.rs` lists the plugin
directories `test` and `setup` run `bun` in. `step::stdout_of` runs one command and
returns what it prints, for `git.rs` and `release`.

`setup` runs `mise install`, whose postinstall hook runs `hk install --mise` to register
the git hooks, then `cargo fetch --locked`, then `bun install --frozen-lockfile` in each
plugin. Its task declares mise `sources`, `outputs={auto=true}` and `quiet=true`, so mise
skips it silently until a source is newer than its last run; it is not `silent`, which
would hide a failing step's stderr. `lint` runs `hk check --all`, whose hook in `hk.pkl`
holds the linters only, and `format` runs `hk fix --all --no-stage`, the formatters.
`install` runs `cargo install --locked --path crates/agent-filetree` in the repo root. It
lands in `$CARGO_INSTALL_ROOT/bin` when that is set, else `~/.cargo/bin`, then prints the
reporter's directory and the config it belongs in.

`preflight` runs docs-map, scrub, `format`, `lint` and `test` in-process, in that order,
on the repository cargo ran in, and stops at the first that fails with its status.
docs-map and scrub come first because they do not depend on formatting, so a binary test
whose fixture fails at either never spawns hk. It formats rather than checking formatting;
CI runs it and then `git diff --exit-code`, which fails the job when the formatter changed
a file. mise runs `setup` first as the task's dependency, so `xtask preflight` neither
re-runs setup nor rebuilds itself. It lives in `src/commands/preflight.rs`, with the
mapping of docs-map's gaps and scrub's hits to exit codes.

To add a subcommand, add a `cli::Command` variant, a `src/commands/<name>.rs` with its
entry point and unit tests, a `mod <name>;` line in `src/commands.rs` (`pub mod` only when
`tests/it` or a module outside `commands` uses it), an arm in `commands::run` that calls
it, binary tests under `tests/it/` when it has CLI behaviour, and a `.mise/tasks/<name>`
like the file above, with its own description and subcommand. Logic a second command or a
harness shares goes in its own module beside the runners, not under `commands/`. A ported
task's bash tests become Rust tests, and its `xtask test` target goes.

`try` takes a subcommand, `sandbox`, `turn` or `tui`, and each takes
`-t`/`--target <harness>`. `cli::Harness` lists the harnesses: `opencode`, the default,
and `claude`, which has only `tui`; `commands/try.rs` refuses `sandbox` and `turn` on it.
A harness adds a variant, a `src/harness/<name>.rs` with its `sandbox`, `turn` and `tui`
under `src/harness/<name>/`, and the match arms `commands/try.rs` then needs to pick them.
The arguments after the subcommand pass through to the harness.

`try`'s forwarder differs: it records `$PWD`, `cd`s to the repo it lives in, and passes
the caller's directory as `--dir`. It runs by path from `$OPENCODE_SANDBOX_DIR`, outside
the repo, where cargo would find no workspace and rustup no `rust-toolchain.toml`, and
`MISE_ORIGINAL_CWD` there names the outer sandbox's caller, not `try`'s.

`try turn` reads the sandbox's `OPENCODE_SANDBOX_URL` and `OPENCODE_SANDBOX_DIR`, and runs
`opencode run --archived --format json` against that server from the project dir in its
own place, so the turn's NDJSON is its only stdout.

`try sandbox` shares `src/harness/opencode.rs`, the version check and reporter config,
with `try tui`, which lives in `src/harness/opencode/tui.rs` and, like
`try tui -t claude`, builds the companion and puts the build first on `opencode`'s `PATH`.
`sandbox.rs` starts the server, waits until it answers a request for its plugin list, so
no command starts against a server that can't answer yet, and handles signals. Its two
child modules under `sandbox/` split by concern: `server.rs`, the set-up (the layout, the
server's command and env, its config and the service-file JSON), where only
`Layout::create` touches disk; and `teardown.rs`, the session sweep and the teardown
report, where only `stop_server` signals. The config denies skills and asks before shell
commands. The OpenCode server API client, `src/harness/opencode/client.rs`, is shared by
`sandbox` and `live_test`: it holds `Password`, `Curl`, the `Api` trait, the curl config
with the credentials on stdin, and the target builders, and only `Curl::call` spawns.
Teardown reaches the server through `Api`, so tests fake the server in process.

`try tui -t claude` lives in `src/harness/claude/tui.rs`. It fails outside Rex, builds the
companion with `src/harness.rs`'s `build_companion`, the build `test claude` runs, and
replaces itself with `claude --plugin-dir plugins/claude <args>` in the caller's
directory, with the build's directory first on `PATH` through `path_with_companion`, which
`test claude`'s turns share. The mod resolves `agent-filetree` on that `PATH` before it
opens the companion, so with the plugin's default `command` the hooks, the mod and
`/filetree` all run the build. It sets nothing else, so Claude Code reads the caller's
config, or the `CLAUDE_CONFIG_DIR` the caller set, and the plugin loads for that session
only.

`test opencode` reads the shared service file, runs the hidden `opencode-checks`
subcommand as `try sandbox`'s command, and fails when the file's bytes changed.
`opencode-checks` reads the sandbox's env, fails before any turn when `/api/provider` does
not list the turn model's provider, follows the server's SSE stream through `curl -fN` on
a reader thread, bounding every wait on it at 10 s, drives two turns through
`turn::command`, the second to check that a refused shell call ends, then runs the
companion's two `#[ignore]` live tests with `cargo test --ignored --exact`. Both live in
`src/harness/opencode/live_test.rs`, which reaches the sandbox's `Curl` and `Password`
crate-internally.

`test claude` lives in `src/harness/claude.rs`. It reads the pane's Focus and the session
file's lines with `agent_filetree_core`'s types, which makes `crates/core` `xtask`'s one
workspace dependency.

`scripts/` holds standalone uv scripts that a person or an agent runs by hand. Each
declares its own dependencies, and the `.lock` file beside it pins them. Logic behind a
mise task, a hook or a workflow goes in `xtask` instead. `bump_version.py` sets the next
release's version, and `release-notes` checks it. A script's tests are a module named
after it under `crates/xtask/tests/it/`, so `mise run test` runs them.

## Claude Code hook

`agent-filetree hook` is how Claude Code reports tool calls, turn ends, and the files
prompts and replies name, since it has no event stream like OpenCode's. Claude Code runs
it once per hook event with the event's JSON payload on stdin, and the plugin's mod runs
it with a payload of its own for a call the model is still writing and for a turn that
ends without an answer. `main` branches to it before any of the companion's startup work:
it loads no config, scans no tree, starts no tokio runtime, sets up no terminal and looks
up no OpenCode service. It prints nothing on stdout. On any error, an argument it does not
know included, it reports the error on stderr and still exits 0, because the plugin of
0.0.2 and earlier runs `PreToolUse` with `onFailure: "block"`, so there a non-zero exit
blocks Claude Code's tool call, and that plugin stays installed until `setup` runs again.

`claude::hook` parses the payload and dispatches on its `hook_event_name` through a table:
each event module exports a `HANDLERS` slice and `hook::MODULES` lists the slices, as
`app::actions()` collects each feature's `ACTIONS`. `claude::hook::turn` and
`claude::hook::text` are the modules outside the `MODULES` table, because a turn end, a
prompt and a reply are not Activity: `handle` appends their lines after the Activity. A
handler maps the payload to records and does no I/O; `handle` looks up the paths they may
name, as § Paths a tool call names says, before it writes. `claude::hook::tool` maps
`PreToolUse` to started, `PostToolUse` to succeeded and `PostToolUseFailure` to failed,
each carrying `tool_use_id` as its call id and stamped with the hook's clock. File tools
read `tool_input.file_path`; Glob and Grep name their search root, `tool_input.path`
joined onto `cwd` (else `cwd`) with `.` and `..` folded lexically, in their started and
failed records; a succeeded one names the files `tool_response.filenames` lists under that
root, and Grep falls back to the `file:line:` prefixes of `tool_response.content`; Bash
goes through `shell::parse` with the folder the call started in and shares
`tool_paths::shell_success` with the OpenCode adapter. An ended call's `cwd` is the folder
it ended in, so when `shell::may_change_folder` says its command holds a program such as
`cd`, `pushd` or `source` outside a subshell, or can't be parsed, `handle` takes the
starting folder from the call's start record through `claude::started_in`, which reads the
session file. Without that record it uses `cwd`. A Bash `PostToolUse` counts as a clean
exit only when it was not interrupted, not run in the background, and carries no
`returnCodeInterpretation`; otherwise only a commit that printed its SHA counts. A failed
call keeps its whole error only for the file and search tools. Any other tool's error can
hold output, so only its first line is recorded. A subagent's calls keep its `agent_id`
and `agent_type`, under the session id `<session_id>/<agent_id>`.

`claude::append` writes each `SessionLine`, an Activity, a turn end, a prompt's files or a
reply's references, as one JSON line to
`<state>/agent-filetree/claude/<session_id>.jsonl`, the session file, with the folder at
mode 0700 and the file at 0600. Each line goes out in one `write_all` while the hook holds
an exclusive `flock` on the file, so concurrent hooks never interleave. A `session_id`
holding anything but ASCII letters, digits, `-` and `_` fails the payload parse and writes
nothing. The hook that creates a session file deletes the session files beside it
untouched for seven days. Mapping before writing keeps file contents and command output
off disk. The hook runs no `git`. The Claude Code follower, `claude::follower`, reads
these files and resolves commits, as the OpenCode adapter does.

Claude Code sends no end record for a call whose permission is refused or that the user
interrupts ([hooks reference](https://code.claude.com/docs/en/hooks), as of Claude Code
2.1.341, one patch past the 2.1.340 the plugin is written against). A refusal fires only
`PreToolUse`: "Permission denials fire `PreToolUse` but not this event"
(`PostToolUseFailure`), and `PermissionDenied` "doesn't run when you deny a permission
dialog". An interrupt fires nothing: "Cancelling a running tool does not fire this hook;
the tool result carries the interruption message instead". And `Stop` "does not run if the
stoppage occurred due to a user interrupt". So the plugin's mod sends a `Stop` payload of
its own when a turn is interrupted, refused or fails, and `claude::hook::turn` maps `Stop`
and `UserPromptSubmit` to a `{"turnEndedAt":<ms>}` line, the core's `TurnEnded`, written
after any Activity of the same payload. Claude Code's `Stop` ends a turn that carried on
past a refusal, and the mod's ends one cut short. The next `UserPromptSubmit` ends that
one where the mod doesn't run. Its `line` is pure; the session file's lines are the core's
`SessionLine`, an untagged Activity, `TurnEnded`, `Prompted` or `Replied`.

Every hook is async, so a call's start can be written after the end of its turn. When the
call was refused no later record closes it, so `Store::apply` ends a start it folds after
its turn's end, at that turn end's time. Two kinds of late start stay open until the next
turn end: a start *stamped* after its turn's end, which looks like the next turn's first
call, and a late start that is its session's first record, because the store keeps no turn
ends for a session it hasn't seen.

`claude::hook::text` maps a `UserPromptSubmit` without an `agent_id` to a `Prompted` line,
written after the turn end. Its `line` reads the file system: it looks each `@` path up
under the payload's `cwd`, then the project directory, and keeps only those that exist. An
`@word` can be any text, so checking before writing keeps the rest of the prompt off disk.
It maps a `Stop` without an `agent_id` to a `Replied` record the same way, from each
`file:line` in `last_assistant_message` whose file exists. That field holds the turn's
final message only, so what the agent wrote before its last tool call is never read. On
`StopFailure` it holds an API error, so `text` ignores that event. A prompt or final
message that is not a string reads as none, and the turn end is still recorded.

## Claude Code adapter

`claude::follower::follow_session` follows one Claude Code session by tailing its session
file, and sends the same `follow::Followed` messages as the OpenCode adapter. Claude Code
has no event stream, so the follower reads the file when a `FileWatch` hears of a write,
or after a wait that doubles from `POLL`, 200 ms, to 5 s, in one `spawn_blocking` task
that reads only what the file gained, parses it, caps it and sorts it, so nothing is
parsed on the UI loop. Until the folder exists it polls every `POLL`. When the file
shrinks it reads from the start again, as a fresh attach. It reads at most 1 MiB at a time
(`PIECE`) and drops the older calls after each piece, so a long session never sits in
memory whole. It holds `File::lock_shared` only around each read, in `read_from`. The hook
writes each line under an exclusive `flock`, so the shared lock never sees half a line.
Releasing it after the read keeps the hooks from waiting on the companion.

Attaching to a session mid-way folds the newest `follow::BACKFILL_CAP`, 2,000, calls in
the file, chosen by the `at` of each call's first line, and sends
`Followed::Truncated(root)` when it dropped any, as the OpenCode backfill does. The hooks
run async, so lines of different calls can land out of time order. The follower
stable-sorts each batch by `at`, and the store refolds a late succeeded record, as § Core
model says. Each batch then goes through `follow::forward`, which runs `commits::resolve`
off the event loop before the store, as the OpenCode adapter does.

The session file also holds the turn-end lines that `Stop` payloads, Claude Code's and the
mod's, and `UserPromptSubmit` ones append, `{"turnEndedAt":…}`. The follower parses each
line as a `SessionLine` and splits the read into its Activity, turn ends, prompts and
replies; the attach cap drops only calls. After the batch's Activity, and before any
`Truncated`, it sends one `Followed::TurnEnds { root, ats }` holding every turn end the
read found, in file order, when there is at least one. The App folds each `at` through
`Store::turn_ended`, which ends the family's calls still running at `at`, and redraws
once, since Claude Code sends no end record for a refused or interrupted call.

The `{"promptedAt":…}` lines go the same way: after any `TurnEnds`, the follower sends one
`Followed::Prompts { root, prompts }` holding every prompt's files the read found, in file
order, and the attach cap drops none. After those, the `{"repliedAt":…}` lines go in one
`Followed::Replies { root, replies }`, which the attach cap leaves whole too.

The connection state is `ConnectionState::Tailing` while the follower reads the session
file, and `ConnectionState::NoSessionFile`, `waiting for Claude Code` in the footer's
corner, while no session is open or its file doesn't exist yet. Any other error reading
the file leaves the state `Tailing` and is logged once per kind of error, until a read
succeeds.

`follow::by_agent(focus, start)` routes the pane's Focus. It hands each Focus to the
running follower. On the first Focus, or one naming another agent, it aborts that follower
and starts a fresh one. `main.rs`'s `spawn_follower` maps `Agent::Opencode` to
`opencode::follow_session` and `Agent::ClaudeCode` to `claude::follower::follow_session`.
With `--pane`, no follower runs until the pane's first Focus arrives. A manual run,
without `--pane`, follows OpenCode only.

## Paths a tool call names

`src/tool_paths.rs`, in the library, finds which existing files and folders a call names,
for both agents. Each agent's mapper stays free of I/O and returns `Unresolved` records:
an Activity, the paths the call itself names (`named`), and what only a lookup can settle
(`found`): text that may name more, globs to match, what a delete is about to take, a move
whose destination the disk decides, or what must be gone once a delete has run. `resolve`
looks both up through a `World`, which passes in the disk, the clock and the project's
folders, so tests replace all three. `resolve_on_disk` is the real one. The Claude Code
hook calls it before it writes the session file. The OpenCode follower calls it in
`spawn_blocking`, for live events and for the Backfill.

`src/shell/line.rs` parses a command line with the `brush-parser` crate and turns it into
the steps a shell takes: each simple command, a nested list for each part that changes
folder only for itself, such as a subshell or a pipeline's command, and where the folder
stops being known. Each command carries whether it surely runs and whether the line
exiting 0 proves it. The parser recurses into nested commands and takes exponential time
on nested `case`s and unclosed `(`s, so `line.rs` first bounds the work: the line's length
in bytes, doubled for each word that opens a construct, such as `(`, `{`, `if` or `!`, and
twice for a `case`. A line longer than 48 KiB, with more than 4,096 tokens, or whose work
is over 4,194,304, is not parsed. No closing word lowers the work, because `}` or `done`
may be a plain argument and a `)` may end a `case` pattern. Such a line, and any other the
parser rejects, is one sub-command of which nothing is known. `word.rs` unquotes words
itself, in one pass (`Word::read`), because the parser's own word reader takes exponential
time on nested expansions. A line is not parsed either when a word other than a heredoc's
body starts with an array element whose index could nest something, as in `a[$((1))]=x`.

A sub-command's text ends with each heredoc it opens, down to its closing tag, so it reads
as a command again. `src/shell/written.rs` splits that text with the same tokenizer for
the feed and the corner: `written_words` gives the words that name the command, and
`commit_message` what a `git commit` holds. A text over 48 KiB, or one that leaves a quote
or a heredoc open, gives the words of its first line, and a commit's message only from a
heredoc.

`shell::parse` follows those steps and says what each sub-command names:
`SubCommand::names` holds the paths, whether the program reads, edits, searches or runs
them, and what its output says about files. `src/shell/programs.rs` holds that knowledge,
program by program. Both mappers turn it into records through the same functions:
`shell_call` for a phase with no output, `shell_success` for a success, and
`shell_failure`, which only the OpenCode adapter needs. Each adds one record per kind of
access after the call's plain record, which holds only its commands. In a success, each
in-place edit gets a record of its own instead, which sits where its sub-command sits
among the writes and git actions the exit status proves. So a file edited and then
committed by one command ends as committed, and one edited after the commit ends as
edited. An edit never comes first, because the feed takes a call's kind from its first
record when it never saw the call start. A record of this kind is dropped when none of its
paths exists. An `mv` or `git mv` is one `Effect::Move` for each file it moves, because
the line doesn't say where each one landed. One with an option the parser doesn't know,
such as `-t`, or an operand it can't resolve has no effect. `shell_success` gives each a
record of its own with `Found::Move`, which `resolve` turns into the file's old and new
paths when the old one is gone and the new one is a file, and drops otherwise.

An `rm` or `git rm` is an `Effect::Write` for each path it names and an `Effect::Delete`
for its globs, and what it deletes exists only before it runs. `SubCommand::deletes`, set
only when the command surely runs, says what it takes: files, or folders too when the
delete is recursive. A `Glob` says so itself, because one that ends in `/` takes only
folders. `shell_call` looks up both, each a `Target`, while the call starts, and at no
later phase. A `Target::Path` is never matched as a glob, and is looked up outside the
project too. A named path whose delete the exit status proves needs no more, because its
write says so, even in a history loaded after the file is gone. For the rest,
`shell_success` adds one record that names no path, `Activity::ends_started_deletes`, and
the store badges the paths that the call's own touches say it started to delete. The
record carries in `Found::Gone` each glob whose delete the exit status can't prove, as
with an `rm` in a loop, and every named path, since a later command may have written it
again. `resolve` drops the record when something they take is left or the time is up.

A read or an edit lights only files, a search lights folders too, and any other program
lights only files.

`unknown_tool` reads every string in a tool's input and, once it succeeded, its output,
including JSON held in a string. A string whose key contains `path`, `file`, `dir`,
`folder` or `root` counts as a path whole; an array's strings take the array's key. Any
other text gives only the words that hold a `/` or a `.` and something besides them, and
`mentions::path_in` drops the punctuation around each. Lines numbered as `cat -n` prints
them are skipped, because they are a file's content. The tools whose text names files the
agent isn't touching, `Tool::Quiet` in the hook and `subagent` and `todowrite` in the
adapter, give no such record.

Two limits bound the found paths. `RECOGNITION_LIMIT`, 250 ms, covers one batch: a hook
payload, a stream batch or a Backfill. `resolve` starts with the newest record, so in a
long Backfill the oldest calls lose out. `FOUND_LIMIT`, 200, covers one record. A record
past either keeps none of its found paths. Named paths are looked up whatever the limits
say. A path found in text outside the project is dropped by its text, before any lookup. A
move is looked up wherever it is while the batch has time left, because the command named
both its paths. The project is the worktree holding the session's home, plus the one
holding the folder the call ran in when both belong to one repository. Home is the
session's directory on OpenCode, and `$CLAUDE_PROJECT_DIR`, else the payload's `cwd`, on
Claude Code. Outside git the project is home itself. `capped` applies the same 200 to the
agents' own search tools, and names the searched folder instead.

In the store, `Touch::reveals` says whether a closed folder opens to show the file. It
holds for every file a call read, changed or committed, even if the call failed, for every
file that changed on disk while a command ran, and for the first `FOUND_REVEALED` (10)
files of any other call.

`src/shell/word.rs` works out what a word of a command stands for where the line alone
says: a variable the line sets to plain text, `{a,b}`, and the values a `for` loop gives
its variable, up to `MAX_WORDS` (64) words. A variable set after `&&` is known for the
rest of that list alone, and a word that a variable makes longer than `LONGEST_PATH`
(4,096 bytes) isn't known. Nor is a value that takes all the variables together past
`MAX_HELD` (16 KiB). A word with `*` or `?` stays a pattern in `Names::globs`, and becomes
a record with `Found::Matches`, which `resolve` matches against the disk one path part at
a time. The record keeps its kind however many files it matches, up to `FOUND_LIMIT`.
