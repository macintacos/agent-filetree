# Remove guards

agent-filetree no longer stops an agent from editing a path, because guards were the only
reason Claude Code waited for a hook before each tool call, and both agents have
permission rules of their own that deny edits. Every Claude Code hook now runs in the
background, so a plugin newer than its binary can no longer block a call, one of ADR
0007's reasons for installing plugins from the release tag. That decision stands, because
the plugin and the binary still have to agree on what the hook records.
