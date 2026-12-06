# Rust and ratatui

The companion is written in Rust with ratatui, and only the OpenCode plugins are
TypeScript, because OpenCode loads plugins only in TypeScript. The OpenCode adapter is
Rust too, inside the companion, so the companion ships as one binary and needs no Bun
runtime.

## Considered Options

- **A TypeScript/Bun sidecar emitting NDJSON:** it could use OpenCode's own TypeScript
  client and pipe newline-delimited JSON (NDJSON) events to the Rust companion. Rejected
  because it adds a second process and a Bun runtime to every install.
- **OpenTUI (Rust bindings or Solid):** a side-by-side comparison of ratatui, OpenTUI's
  Rust crate and `@opentui/solid` was started, then cancelled in favour of ratatui.
