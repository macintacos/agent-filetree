# Changelog

Each release has a section here, which becomes its GitHub release notes.

## 0.0.1

The first release: a live file tree that sits in a Rex split beside OpenCode or Claude Code and follows what the agent reads, edits and runs.

- Follows the agent from file to file until you use the tree yourself, and changes root when you switch sessions or the agent changes directory.
- Lights up the files the agent is working on, then turns each one's icon into what it did, such as read, edited or deleted.
- Says in the bottom corner what is running, what went wrong, and how many files the last turn changed. `A` opens a feed of the agent's calls, where you can inspect each one and its diff.
- Steps through every change the agent made with one key, `]c`.
- Opens a file the way a folder opens, a step at a time with `l`: a peek under its row, then the whole pane, then the whole window.
- Shows the branch, the lines added and deleted in each file, inline images, and diffs, which your own git pager draws where there is room.
- Takes the mouse everywhere, with a menu on every row of what you can do with it.
- Searches file names and contents, and jumps to recent folders and to files edited outside the project.
- Goes to a file you name with `@` in a prompt, and lists each `file:line` the agent named in its replies when you press `gr`.
- Marks files to copy their paths, add them to your prompt, give them to the agent as context, or guard them from its edit tools.
- Opens a file in your editor, in a pane floating over the window, or a shell in a split below the tree.
- Hides dotfiles with `H`, any file or folder names you list, and the kinds of agent activity you don't want to see.

### Install

Install the companion with [mise](https://mise.jdx.dev), then let it register its plugins with OpenCode and Claude Code:

```bash
mise use -g github:macintacos/agent-filetree
agent-filetree setup
```

The binaries run on macOS and Linux, on arm64 and x86_64.

Start with the [user guide](https://github.com/macintacos/agent-filetree/blob/v0.0.1/docs/guide.md): it has a recommended setup and a walkthrough of each common task. The [install page](https://github.com/macintacos/agent-filetree/blob/v0.0.1/docs/install.md) covers installing without mise, upgrading and troubleshooting, and the [reference](https://github.com/macintacos/agent-filetree/blob/v0.0.1/docs/reference.md) lists every key.
