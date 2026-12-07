# Standalone companion

agent-filetree runs as a standalone companion process in a terminal split beside OpenCode,
rather than as an in-process `session.panel` plugin. As a separate process it can't stall
the transcript, and it owns its width at any terminal size while OpenCode's sidebar stays
usable.

## Considered Options

- **In-process `session.panel` plugin:** the documented path, with OpenCode's theme and
  command palette included and no multiplexer needed. Rejected because the panel replaces
  OpenCode's sidebar, goes full-screen below 108 columns, and renders with whatever
  OpenTUI version the host bundles. No third-party plugin used the slot yet.
