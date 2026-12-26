---
Status: superseded by ADR-0008
---

# Guard files outside the repo

Guards live in a guard file outside the repo, keyed per worktree, which the companion
writes and the guards server plugin reads on every permission check. The research spike
that tested guards suggested a file in the project only because OpenCode's TUI and server
stores are separate, and any file both sides read works. Keeping it outside the repo keeps
guards out of commits, as claude-code-filetree, the Claude Code file tree this project
ports, did with its guard list.

## Considered Options

- **A file in the project, such as `.filetree/guards.json`:** rejected because it lands in
  the working tree and can be committed.
- **OpenCode's TUI or server storage:** rejected because the two stores are separate, and
  writing the TUI's store files directly relies on an undocumented layout.
