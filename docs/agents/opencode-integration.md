# OpenCode integration

*Audience: coding agents changing the OpenCode adapter or the OpenCode plugins.*

These rules govern the OpenCode adapter in the Rust crates, the reporter plugin in
`plugins/opencode/reporter` and the guards plugin in `plugins/opencode/guards`.

## Version

- **Target OpenCode 2.6.7.** The adapter and plugins are tested against 2.6.7, and the
  plugins pin `@opencode/plugin` to that version. `opencode::TESTED_VERSION` holds it, and
  the footer's corner warns when the service file names another. No route reports the
  version; only the service file does.
- **Degrade unknown tools to `other`.** A tool id the adapter doesn't know becomes an
  `other` activity, and an event type it doesn't map is skipped. The adapter logs each
  unknown id or type once, and never crashes the companion.

## Events

- **Join tool events on their id.** `session.tool.input.started` carries the tool name,
  `session.tool.called` the input, then `session.tool.success` or `session.tool.failed`
  ends the call. All four share `data.id`.
- **Resolve the root session from `session.created`.** A child session's `session.created`
  carries `parentID` and arrives before the child's first tool event, so the adapter ties
  the child to its root live. When the event was missed, the Backfill seeds each family
  session's `session.created` into the live adapter on release.
- **Filter by session family yourself.** The server-sent events (SSE) stream isn't scoped
  by directory, so the companion keeps only events whose session belongs to the followed
  root's family.
- **Know the tool ids.** The 2.6.7 tools are `read`, `write`, `edit`, `patch`, `shell`,
  `grep`, `glob`, `subagent` and `todowrite`, among others such as `skill` and MCP tools.
  `read` and `write` take `path`. `grep` and `glob` take an optional `path`, the folder
  they search, absolute or relative to the session's directory; without one they search
  the session's directory. `patch` takes one `patchText` that can touch several files; its
  success `metadata.files[]` lists each one, relative to the session's directory.
  `subagent` returns at once and the child works in the background, so child activity can
  arrive after the calling session has moved on. `shell` takes `command` and an absolute
  `workdir`; its success carries the output in `content[].text` and the exit status in
  `metadata.exit`.
- **Never guess from a shell command.** Report a path or directory only when the command
  names it literally. Stop reading at command substitution, heredocs, subshells, groups
  and control keywords. Trust a commit only through the SHA it printed. A wrong badge
  misleads the user; a missing one only waits for the rescan.
- **Read moves from the patch text.** `patch`'s `metadata.files[].status` is `added`,
  `deleted` or `modified`, and a moved file is listed once, at its destination, as
  `modified`. The adapter pairs it with the `*** Update File:` and `*** Move to:` lines of
  `patchText` to report a move.
- **Read prompts from `session.inbox.enqueued`.** Only `data.item.type` `user` is a
  prompt; `synthetic`, `compaction` and `move` items are not. The text is
  `data.item.payload.text`, and the time is the event's `created`. OpenCode's own `@`
  completion leaves a path with spaces unquoted, so take such a path from
  `payload.files[].mention.text`; `files` and `mention` may each be missing.
- **Never log a prompt, or keep it past its lookup.** The one exception is the newest
  prompt to a session that isn't the root yet, which the follower holds in memory until
  that session's Focus arrives. A prompt's text is the user's, and each `files[]` entry's
  `data` is a file's content. Copy out only the text and the mentions, hold them in
  `mentions::Unlogged`, whose `Debug` hides the text, and pass on only paths that exist.
- **Read replies from `session.text.ended`.** Its `data.text` is a finished stretch of a
  reply; `session.text.delta` carries pieces that can split a path.
- **Never log or keep a reply's text**, from `session.text.ended` or from the Backfill's
  message pages. Hold it in `mentions::Unlogged` until its lookup, and pass on only each
  `file:line` whose file exists.
- **Read turn ends from `session.execution.*`.** `session.execution.succeeded`, `.failed`
  and `.interrupted` each end a turn of the session in `data.sessionID`. They carry no
  `location`, so they can't teach the adapter a session. Only the followed root's end the
  family's turn: a subagent's turn is part of its root's. An `interrupted` whose
  `data.reason` is `shutdown` ends none, because OpenCode records no `idle` message for
  it. A root's turn can end while its background subagents still work, and OpenCode ends
  every call itself, so a turn end closes no calls. A prompt doesn't mark a new turn: one
  sent while a turn runs steers that turn. `tool-turn.sse` and
  `control/s5-write-shell.jsonl` hold a recorded `succeeded` and `interrupted`; `failed`
  and `shutdown` come from the schema package alone.
- **Re-root on `session.moved`, unless the user picked a root.** A moved session reports
  its new directory in this event.
- **Rediscover on every reconnect.** The service's port and password change when it
  restarts. OpenCode doesn't replay events from the gap on resubscribe, so the adapter
  signals a Gap and the tree rescans. While a root is followed, the follower also reloads
  that family's Backfill, which seeds sessions created in the gap and brings back its
  calls.
- **Authenticate as `opencode`.** The event stream and every other route take Basic auth
  with the user `opencode` and the service file's password; any other user gets 401.
- **Treat 30 s of silence as a dead stream.** The service sends a `: heartbeat` comment
  every 15 s, so count every byte, comments included, as activity, and reconnect after 30
  s without any.

## Backfill

`opencode::fetch_backfill` loads a session family's earlier calls, the lines its root's
earlier replies named and where its root's turns ended; `BackfillGate` folds the calls
before live events.

- **Use the session routes.** All take Basic auth; times are epoch-ms numbers. The message
  routes are experimental in 2.6.7.
  - `GET /api/session/{sessionID}` returns `{ "data": Info }`, with `id`, optional
    `parentID` and `location.directory`. `fetch_backfill` follows `parentID` up to the top
    session and loads that session's family, so a manual run never follows a subagent as
    its root.
  - `GET /api/session?parentID={id}` returns direct children only, so walk the tree
    breadth-first. Follow `cursor.next` by sending `cursor=<next>` alone: a session cursor
    carries its filters.
  - `GET /api/session?parentID=null` lists root sessions only, newest `time.updated`
    first; a manual run takes the first whose directory is under `--root`. `directory=`
    matches exactly, not by prefix, so filter by prefix on the client.
  - `GET /api/session/{sessionID}/message?type=assistant&order=desc&limit=200` returns at
    most 200 messages, newest first. Follow with `type=assistant&limit=200&cursor=<next>`:
    keep `type`, drop `order`.
  - The same route with `type=idle` returns one message per turn end, whose `time.created`
    is when the turn ended. The fetch reads the root's newest 200. The schema and
    OpenCode's own client describe these messages, but no recording holds one yet, so a
    failure here logs a warning and keeps the calls.
- **Read the call id from the part's `id`.** A tool part in a message's `content[]` is
  `{ "type": "tool", "id", "name", "state", "time" }`. There is no `callID` field; the
  part's `id` is the call id live events carry as `data.id`.
- **Map parts to live envelopes.** Each part becomes the envelopes the live stream would
  send, fed through the same `Adapter`: `input.started` at `time.created`, `called` at
  `time.ran ?? time.created`, and an end at `time.completed ?? time.ran ?? time.created`.
  `state.status` `completed` ends in `session.tool.success`, `error` in
  `session.tool.failed`, and `running` has no end, so its live end still maps. `streaming`
  yields no Activity; its `input.started` only seeds the live adapter. A part in a status
  the companion doesn't know is treated like `streaming`, so its live `called` still
  starts it.
- **Decode each route into its shape.** The routes are experimental, so a drifted shape
  must not pass for an empty family: a response that doesn't decode fails the whole fetch.
  A tool part that doesn't decode is skipped, and the fetch logs one warning counting
  them.
- **Cap at `BACKFILL_CAP`, 2,000 calls per family.** Memory and request count stay bounded
  however busy the family is. Each session pages until it yields 2,000 tool parts or reads
  11 pages, and each request has one 10 s deadline, from connect to the end of its body.
  After each session the newest 2,000 parts are kept, and `Released.truncated` is set when
  parts were dropped or pages remained.
- **De-duplicate by `(callId, phase)`.** The gate forgets Activity mapped before `hold`,
  since remembering it would grow without bound. It drops live phases the Backfill holds,
  but only for live events held during the load or seen after release. The store tolerates
  a repeated `(callId, phase)`: the phase joins its call's feed line, and folding the
  family's records again, in order, changes nothing.
- **Resolve a moved session against its current directory.** A moved session's earlier
  calls resolve against its current `location.directory`.

## Paths

- **Resolve paths against `location.directory`.** Resolve relative paths against the
  session's directory, which every event carries as `location.directory`; some tools
  report absolute paths, such as `read` and `write` when the model wrote one, and `grep`
  and `glob` output. `shell`'s `input.workdir` is already absolute. Never call
  `location.get()` without a directory header: it returns the server process's own working
  directory.
- **Fold every path a call names.** Join it with `shell::join_normalized`, which folds `.`
  and `..` without resolving symlinks. The tree finds a row's badge by exact path, so an
  unfolded `src/../lib.rs` badges nothing.

## Plugins

- **Ship plugins as directories.** A `plugins` entry must name a directory; OpenCode
  rejects a file path. A Git specifier names one with `::path:`, as in
  `github:macintacos/agent-filetree#v<version>::path:plugins/opencode/reporter`. The
  directory's `package.json` `exports` maps `"."` to a server entry and `"./tui"` to a TUI
  entry, as `plugins/opencode/guards` (`index.ts`) and `plugins/opencode/reporter`
  (`tui.ts`) do.
- **Install the reporter through the global `cli.json`.** A TUI plugin loads from the
  `plugins` list in the user's global `cli.json` or in `OPENCODE_CLI_CONFIG_CONTENT`. A
  project-level `cli.json` is ignored. Server plugins, such as guards, load from the
  `plugins` list in `opencode.json` or `opencode.jsonc`. Install guards in a global one,
  under `${XDG_CONFIG_HOME:-~/.config}/opencode/`, because OpenCode gives each directory
  its own plugin instance and a project's plugins see only sessions there.
- **Register both plugins through `agent-filetree setup`.** It edits those global files,
  and moves an existing entry to the binary's version with its options kept.
  `opencode plugin add` suits only a first install: on an upgrade it appends a second
  entry instead of moving the first. With two guards entries OpenCode runs the first and
  ignores the second, so the old version keeps running.
- **Survive hot reload.** OpenCode reloads a plugin when its source or options change:
  `setup` runs again and closures reset. Keep state that must outlive a reload, such as
  the companion's pane handle, in `ctx.storage.memory`.
- **Poll the route for Focus.** No event fires when the TUI moves between sessions,
  subagent sessions and home, so the reporter reads `ctx.ui.router.current()` every 100
  ms. `session.created` only lets it publish a new session sooner.
- **Clean up in the function `setup` returns.** OpenCode calls it before a reload's new
  `setup`, and when the TUI exits on `/exit` or SIGHUP. Close sockets and timers there,
  never in `process.on("exit")`, whose listeners pile up across reloads.
- **Register commands in a global keymap layer.** Call `ctx.keymap.layer(() => …)`, which
  takes a factory, with `mode: "global"`: the default mode, `base`, limits a layer to one
  input mode. `palette: true` and `slash` list a command; `bind` sets its default keys in
  OpenCode's grammar, where `<leader>` is `ctrl+x`. OpenCode removes the layer when the
  plugin deactivates.
- **Never close the companion's split in cleanup.** Cleanup also runs on a hot reload. The
  companion's `--parent-pid` ends it when the TUI exits.
- **Draw in OpenCode's UI through a slot.**
  `ctx.ui.slot({ append: "sidebar.content", … })` adds to the sidebar and returns its
  remove function. `render` runs once, so read its input and any `ctx.storage.memory`
  store inside a memo or an inserted function, which rerun when those change. Never start
  a request or write a store from a memo, because a store write reruns it; use an effect.
  The sidebar puts a gap between its children, so return no element when there is nothing
  to show; an empty box leaves a blank row.
- **Draw from a `.ts` file, not `.tsx`.** Write elements with `createElement` and
  `insert`, because the docs gate and the `pre-push` hook don't match `.tsx`.
- **At run time, import only packages the plugin loader supplies.** A user's install has
  no `devDependencies`. OpenCode's loader supplies `@opentui/core`, `@opentui/solid`,
  `solid-js` and `solid-js/store` from its own copies, even when `node_modules` beside the
  plugin holds others. The reporter pins the versions OpenCode 2.6.7 uses, for types and
  tests.
- **Import sidebar code dynamically, inside a `try`.** `tui.ts` does so with `summary.ts`,
  so a failed import or slot claim costs only the count, never Focus. The `try` doesn't
  cover an error thrown later, in `render` or an event handler.
- **Count touched files from a step's `files`.** `session.step.ended` and
  `session.step.failed` carry the paths the step changed as `data.files`, relative to the
  project; the field may be missing. For earlier steps, page `ctx.client.message.list` as
  § Backfill describes and read each assistant message's `snapshot.files`. The TUI's own
  message store can't stand in: it loads only the newest messages, and its live updates
  drop `files`.

## Guards and context

- **Guard through the permission hook.** The guards plugin sets `deny` for the `edit`
  action on a guarded path, which the `edit`, `write` and `patch` tools all report, and
  `ask` for `shell` sub-commands that name one, from `permission.hook("evaluate")`. Don't
  throw from `execute.before`: it can't ask, and its error isn't a permission error.
- **Realpath both sides.** Resources keep the model's spelling (`/var/…` where
  `ctx.location.directory` is `/private/var/…`) and are relative to the session's
  directory. Realpath each guard too, so a guarded symlink protects its target.
- **Never weaken a deny.** Leave an evaluation already at `deny` alone, so the user's
  config wins and its message stays.
- **Protect the guard directory.** Deny edits and ask before shell commands naming it or
  its parent, even with no guards set, always folding case, so the agent cannot switch
  guards off.
- **Keep the Rust port in step.** `crates/agent-filetree/src/guards/paths.rs` and
  `decide.rs` port `paths.ts` and `decide.ts` for the Claude Code hook. The plugin is the
  specification: a change to either side updates
  `tests/fixtures/contracts/guard-decisions.jsonl`.
- **Send marked paths as an instructions entry.** The companion keeps one entry per
  session under the fixed key `agent-filetree`. It reads the service file on every send,
  so a restarted service's port and password are picked up. Each change adds a message to
  history, so sends are debounced by about a second, and put and remove share one queue
  where the latest wins. Neither PUT nor DELETE emits an event: the server appends
  `session.instructions.updated`, whose `data.delta` holds the key `api/agent-filetree`,
  at the start of the session's next turn. An unknown session is 404
  `SessionNotFoundError`, and the entry survives a server restart. The routes:
  - list: `GET /api/experimental/session/{sessionID}/instructions/entries`, 200 with
    `[{key, value}]`.
  - put: `PUT /api/experimental/session/{sessionID}/instructions/entries/{key}` with body
    `{"value": "<text>"}`, 204; 413 when the value is too large.
  - remove: `DELETE /api/experimental/session/{sessionID}/instructions/entries/{key}`,
    204, also for a key never put.

## Servers

- **Test against a private `opencode serve`.** Use `mise run try sandbox`, which starts a
  private server and writes a service file for it. Never pass `--service` to
  `opencode serve`: in a spike, a `--service` server with an isolated state directory
  wrote no registration file, never listened, and exited. Never point a test at the shared
  service, and never run an `opencode` CLI whose version differs from the shared
  service's.
- **Never print the password.** `try sandbox` generates the password and hands it to the
  server through `OPENCODE_SERVER_PASSWORD`, so the server never prints it, but the
  service file and the command's `OPENCODE_PASSWORD` hold it. Keep it out of logs, test
  output and fixtures.
