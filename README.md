# agent-filetree

A live file tree that follows your AI coding agent's reads, edits and commits, in a split
pane beside OpenCode (Claude Code next)

## Development

Needs [mise](https://mise.jdx.dev) and [rustup](https://rustup.rs): `rust-toolchain.toml`
pins Rust, `mise.toml` pins everything else.

```bash
mise run setup # tools, git hooks, Cargo and Bun dependencies
mise run check # everything CI runs
```
