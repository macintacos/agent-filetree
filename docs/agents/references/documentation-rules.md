# Editing `docs/agents/documentation-rules.md`

*Audience: coding agents changing any doc.*

`documentation-rules.md` is the docs router. Its `router` fence has one exit per doc, its
landscape has one bullet per doc, and each bullet links the doc's pointer file under
`docs/agents/references/`.

When to edit it:

- A doc is added, removed or renamed.
- A doc's scope, readers or companion docs change, so its bullet no longer describes it.
- The `USER_VISIBLE` table or `USER_DOCS` list in `crates/xtask/src/commands/docs_gate.rs`
  changes. Its `## The docs gate` section lists every path the gate names, and `xtask`'s
  docs-gate tests fail until it does.

How to edit it:

- Give each new doc an exit and an `Edit <path>` step in the fence, and a bullet in
  `## The doc landscape`.
- Start each bullet with the doc's path in bold code, as in ``- **`<path>`**``, and give
  it exactly one `(references/<name>.md)` link. A directory whose docs share one type gets
  one bullet whose key ends in `/`.
- Add a pointer file for the new doc, or link the shared `references/agent-rules.md` for a
  rule file.

`mise run preflight` checks that every doc has a bullet, each bullet has a backticked key
naming a path that exists and a pointer link that resolves, every pointer file is linked,
and every crate and plugin is named in `docs/ARCHITECTURE.md`. It doesn't read either
`router` fence, so add exits and `AGENTS.md` `Load` steps by hand. Run it, then
`mise run lint`, after the edit.
