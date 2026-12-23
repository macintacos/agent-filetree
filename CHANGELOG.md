# Changelog

Each release has a section here, which becomes its GitHub release notes.

## 0.1.0

The first release: a live file tree that sits in a Rex split beside OpenCode or Claude Code and follows what the agent reads, edits and runs.

- Follows the focused session, and re-roots the tree when you switch sessions or the agent moves to another directory.
- Reveals and selects a file in the tree when you send a prompt that names it with `@`.
- Lights up the files the agent is working on, and badges every file it read, edited, created or deleted.
- Lists the agent's recent calls in an activity feed, where you can inspect each call and its diff.
- Shows each file's git status, the current branch and the agent's last git call.
- Searches file names and contents, and jumps to recent folders and to files edited outside the project.
- Lists each `file:line` the agent named in its replies when you press `gr`, newest reply first, and opens the file's preview at that line when you press Enter.
- Shows or hides dotfiles with `H`, hides any file or folder names you list, and shows only the kinds of agent activity you pick.
- Previews files, inline images included, and draws git diffs with your own pager.
- Marks files to copy their paths, add them to your prompt, send them to the agent as context, or guard them from its edits.
- Opens a file in your editor, or a shell, in a Rex split.
- Adds a count of the files the session changed, such as `3 files touched`, to OpenCode's own sidebar.

### Install

Install the companion with [mise](https://mise.jdx.dev), then let it register its plugins with OpenCode and Claude Code:

```bash
mise use -g github:macintacos/agent-filetree
agent-filetree setup
```

The binaries run on macOS and Linux, on arm64 and x86_64. The [README](https://github.com/macintacos/agent-filetree/blob/v0.1.0/README.md) covers installing without mise, the keys and the configuration.
