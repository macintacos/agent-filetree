# Changelog

Each release has a section here, which becomes its GitHub release notes.

## 0.4.0

agent-filetree 0.4.0 lets you comment on a line of any changed file from the file's own page, give each comment a type and suggest the code you want instead. It also shows all that the branch changed in a file's diff, and scrolls the tree to the files the agent works on.

### Added

- **Gives each review comment a type.** In the box you type a comment in, press Tab to pick `Feedback`, `Issue`, `Question` or `Nit`, or click one. The agent's prompt names it.
- **Suggests code in a review comment.** Press `s` on a line or a selection, or Ctrl-G while you type a comment, and change the code to what it should be. The agent gets it as the code to put there. To suggest deleting the lines, empty the code and press Backspace once more.
- **Comments straight from a file.** Press `c` on a line of a file's page, or on a changed file in the tree, and the review opens there with the box ready. `r` also opens the review on the file or line you were on.
- **Opens the file you are on with `e`, wherever you are.** It now works on the file of a call in the activity, on that call's page and on a match of a text search, and opens at the line. In Rex, the keys on screen name it for every file. On a deleted file it opens nothing and says `this file is gone`.
- **Scrolls to the files the agent works on** when its newest ones are all off screen, so you can watch it work without scrolling yourself. The tree stays there until a second after the last file on screen stops shimmering, then goes on to the agent's newest files. Your cursor stays where you left it. Once you press a key, click or scroll, the tree stays where you took it until you leave the pane or press `f`. While the agent works on a file you can see, that file keeps its place as folders open above it, and your cursor's row can move instead. No setting turns the scrolling off, but with `enabled = false` under `[shimmer]` the tree gets there in one step.

### Changed

- **Uses your `$EDITOR`** when you press `e`, and `nvim` without one. It used to be `nvim` unless you set `command` under `[editor]`, which still comes first.
- **Compares a file with the start of the branch.** A file's peek and page, and the page of a call, now show all that the branch changed, committed or not. They used to show only what changed since the last commit. The counts on the tree's rows are still of uncommitted lines only, so they can be lower.
- **Takes the key `c`** in the tree and on a page, and `s` in a review. If your `[keymap]` already gives `c` to another action, the tree doesn't start until you change that. The error names both actions.
- Names each file in a review's prompt by its path from the folder the agent's session started in, such as `src/app.rs:L52`. It used to be the whole path from the top of your disk.

### Fixed

- Shows the diff of a moved file on the page of the call that moved it. The page used to look at the file's old path, where nothing is left.
- Puts the cursor on the line a comment was about when you press `S` with the cursor on that comment. The cursor used to be left on nothing.

**Full Changelog**: https://github.com/macintacos/agent-filetree/compare/v0.3.0...v0.4.0

## 0.3.0

agent-filetree 0.3.0 adds a review of everything a branch changed, which puts your comments in the agent's prompt, names the most useful keys on screen, and shows only the files the agent touched when you press `T`. After you upgrade, run `agent-filetree setup` again, because some of the new lights in Claude Code need this release's plugin.

### Added

- **Reviews a branch.** Press `r` to see everything the branch changed as one diff, beside a list of its files. Press `c` on a line, or on lines you selected with `v`, to comment. `S` then pastes your comments into the prompt of Claude Code or OpenCode, each with its file and lines. `x` marks a file viewed and goes to the next one. In Rex the review takes the whole window. Comments and drafts are still there after you close the tree. `?` lists the review's keys, and the user guide walks through a review: https://github.com/macintacos/agent-filetree/blob/v0.3.0/docs/guide.md#comment-on-a-branchs-changes
- Puts your own text above or below the comments that a review hands over. Set `header` or `footer` under `[review]`, such as `header = "Fix these, then run the tests."`.
- **Names the most useful keys on screen**: above the bottom row, in a peek, and under a file that fills the window. They change with what the cursor is on, and a click on one runs it. To hide the first two, set `key_hint = false` under `[footer]`.
- **Shows only the files the agent touched** when you press `T`, or click `touched` under the project's name. `T` again shows every file, with your folders as they were.
- **Lights a file while Claude Code is still writing the call.** A read, an edit or a new file lights up as soon as Claude has named it, not when the call runs. For a long file, that is several seconds sooner, and the call's running time counts from then too. This needs the plugin of this release, so run `agent-filetree setup` again.
- **Shows more than one sign on a file**, at the right end of its row: an eye and a pencil for a file the agent read and then edited. The newest is at the edge, and a closed folder shows what was done inside it.
- **Opens folders with a short animation.** The files slide out from under the folder, whether you or the agent opens it. When the agent does, the folder lights up too. To turn off this and every other animation, set `enabled = false` under `[shimmer]`.

### Changed

- **Takes the keys `r` and `T`**, for the review and for the touched files. If your `[keymap]` already gives one of them to another action, the tree doesn't start until you change that. The error names both actions and says how to fix it.
- **Draws every diff itself.** A page of 60 columns or more used to show a diff as the pager in your git config drew it, such as delta. It now looks as it does in a narrow pane, with line numbers. `]c` steps through its changes one by one, and `42G` goes to line 42.
- **Keeps the icon of a file's type and of a folder.** What the agent does now changes the icon's colour, and its sign stands at the right end of the row. The sign used to take the icon's place.
- Lights files that git ignores, more faintly than others, when their row or an ignored folder above them already shows. These files used to stay dark. The agent's work on them still opens no folder. Naming a file that git ignores with `@` in a prompt no longer opens its folder. Press `zg`, or set `gitignored = true` under `[activity]`, to open it.
- Greys a folder whose own `.gitignore` ignores everything in it, such as `.ruff_cache`, like any other folder that git ignores.
- Draws a peek on your terminal's own background, beside a thin line, in place of a grey block.
- Gives code the colours your terminal's theme picks for it, such as strings in yellow, functions in green and comments in its comment colour, so a peek and a page look closer to your editor.
- Works with a mouse or a trackpad on an iPad as on a computer. In Rex's iPad app, a click acts on the row under the pointer, a right-click opens that row's menu, a drag marks rows or resizes the feed, and scrolling moves the rows and not the highlight. It used to treat a mouse there as a finger. Rex's app doesn't report where the pointer goes until you click or scroll, so nothing lights as you point at it, and scrolling moves the highlight until your first click. Taps and swipes work as before.

### Fixed

- Keeps a folder that git ignores closed when a command has just made it. A `.venv` or a build folder used to open to all its files.
- Shows a light for every call on a file. When the agent read a file and then edited it, or edited it twice in quick succession, the second call used to cut the first one's light short, and a quick edit often showed no light at all.
- Puts out a file's light as soon as you interrupt Claude Code or its turn fails. It used to stay lit until your next prompt, or for two minutes. This needs the plugin of this release.

**Full Changelog**: https://github.com/macintacos/agent-filetree/compare/v0.2.0...v0.3.0

## 0.2.0

agent-filetree 0.2.0 shows which tool the agent is running, opens folders to only the files the agent touched, and lights more of the files that its commands name or change. It also leaves the cursor to you, so press `f` where you relied on the tree to follow the agent. You don't need to change your config file.

### Added

- Shows which tool the agent is running. The row of a file that a command works on takes the tool's icon until its light and glow fade, such as a magnifier for `rg`, `.*` for `sed` and a logo for `git`. The list of calls that `A` opens uses the same icons. They need a Nerd Font.
- Takes icons for your own tools, under `[theme.tools]` in the config file, such as `make = { icon = "⚒", colour = "yellow" }`.
- Shows the agent's last four calls as icons in the bottom right corner while its turn lasts, beside the command that runs now. A new icon comes up in place in 0.15 seconds, and the older ones slide over.
- Keeps the files of the agent's last calls lit. Once a call ends, its files' names keep a soft glow that fades over eight seconds. To turn it off with the other lights, set `enabled = false` under `[shimmer]`.
- Lights the files that change on disk while a command of the agent runs, such as those a script writes, even though the command doesn't name them.
- Follows a shell command's variables, `{a,b}`, `*`, `?` and `for` loops to the files they name, so `for f in src/*.rs; do wc -l $f; done` lights each file. Files that `rm src/*.rs` deletes keep their rows, struck through, and so do the folders that `rm -r src/*` deletes.
- Marks the files that `rm` deletes when more commands follow it, as in `rm a.rs; ls`, and when it runs in a `for` loop, once they are gone from disk.
- Marks the files that `git rm` deletes, as it does those of `rm`.
- Lights the files that `cp` copies from as read.
- Adds `zg`, which shows or hides the agent's activity on files that git ignores. It starts hidden. To start with it shown, set `gitignored = true` under `[activity]`.
- Shows which version is running at the top of the keys that `?` lists: `0.2.0` for a release, or `0.2.0-4f2a91c` for a build from another commit. Click it, or press `k` and then Enter, to open that commit on GitHub. In Rex, the page opens on the device you are using.

### Changed

- **The agent no longer moves the cursor.** The selection stays on the row where you left it, and on the same line of the screen while folders open around it. Press `f` to go to the file the agent is on. The tree used to follow the agent until you pressed a key, and `f` gave the cursor back to it. When the agent moves to another directory and comes back, the cursor returns to the file where you left it.
- Opens a folder to only the files the agent touched in it, and counts the rest in one dim row, such as `12 more`. Click that row to show them all. Folders that lead to one place share a row, such as `crates/core/src`.
- Opens folders for a search or any other call that names files too, for its first ten files. It used to light only the closed folder.
- Leaves files that git ignores dark: the agent's activity on them opens no folder, lights no row and leaves no badge, unless you turn it on with `zg`. A build no longer fills the tree.
- Shows a file you name with `@` in a prompt without moving the cursor to it.
- Keeps a peek that `P` holds open on the file under your cursor. It used to move with the agent from file to file. When the agent edits that file again, the peek goes to the new change, unless you are using the tree.
- Lights the files that `rm` deletes in red as soon as the command starts, not once it ends.
- Names a command in the bottom right corner as soon as it starts, not after two seconds, and names a running MCP tool too. The time still shows from two seconds.
- Prints the commit with `agent-filetree --version` too: the same version, then a link to its commit on GitHub. A script that needs only the version can use `agent-filetree -V`.

**Full Changelog**: https://github.com/macintacos/agent-filetree/compare/v0.1.0...v0.2.0

## 0.1.0

agent-filetree 0.1.0 shows what the agent did to a file in how its row moves, lights the files the agent works on through any tool, shell commands included, and works by thumb in Rex's iPhone and iPad app. It also removes guards, so if you used them, read the steps under Removed before you upgrade.

### Added

- Puts an icon of your own in front of the name in the pane's title, which Rex shows. Set `title_icon` under `[pane]` in the config file, such as `title_icon = "🌲"`. Without it, the title is the name alone.
- Says `no file events` in the bottom row when macOS stops reporting file changes, as it can when a Mac has been on for days. Until macOS reports one again, the count of changed files comes from asking git every 5 seconds while the pane has the focus. The [troubleshooting section](https://github.com/macintacos/agent-filetree/blob/v0.1.0/docs/install.md#troubleshooting) says how to get the events back.

### Changed

- Shows what the agent did to a file in how its row moves. A new file's name is written in letter by letter, one after another when several come at once. A deleted one is struck out from its last letter to its first. A moved one flies from its old row to its new one and leaves a trail that fades. An edited one glows stronger the more lines changed, and its line counts run up to their new numbers. Each name is written, struck or moved in under a third of a second. To turn them off with the other lights, set `enabled = false` under `[shimmer]` in the config file.
- Follows a file the agent moves with a plain `mv` or `git mv`. Its new row gets the created badge and the cursor, and its old row stays, struck through and dim.
- Shows a file that Claude Code creates with its Write tool as created, with a green plus, not as edited.
- Lights the files the agent works on through any tool, not only its own file tools. A shell command that reads a file, such as `cat`, or edits it in place, such as `sed -i`, now looks like the agent's own read or edit: the file gets its badge, and the cursor goes to it. Files that a shell search such as `rg` finds, or that an MCP tool or a command such as `sh check.sh` names, light up in cyan and open no folder. With OpenCode, a shell command that fails to read, search or edit a file now shows as failed, and so does an MCP tool that reports an error.
- Lights only the folder the agent searched when its own search tool finds more than 200 files, not every file it found.
- Keeps only the first line of the error, such as `Exit code 1`, when a shell command or an MCP tool fails in Claude Code. The call's page no longer shows what the command printed.
- Puts out a row's light at once when a call on it is denied in OpenCode. The row no longer flashes red. The feed still marks the call `denied`.
- Reads the whole of a longer shell command. The files it names after a heredoc, a `$(…)`, a loop, an `if`, a command in parentheses or a background job now light up, and a file written from a heredoc, as with `cat > notes.md <<EOF`, gets its badge.
- Shows where the tree is in your project. When the agent works in a folder inside it, the top row keeps the project's name, and the row below gives the folder's path, such as `crates/core`. The tree's rows fade in from the top down when it goes to another folder, unless `[shimmer] enabled` is `false`.
- Glides the tree and the selection to where a jump, such as `G` or a click, takes them, in 0.15 seconds, unless `[shimmer] enabled` is `false`.
- Works by thumb in Rex's iPhone and iPad app. Swipe up or down to move the highlight, which is the cursor's row, one row for each row you cross. A swipe moves only what it started on, so a page or the feed stays still when your thumb crosses onto it. Tap anywhere on the tree to open or close the highlighted row, and tap twice for its menu. In the menu, swipe to an item and tap anywhere to run it, or tap twice to close the menu. A single tap acts after a quarter of a second, once no second tap has come. On an iPad, a trackpad or a mouse works the same way, so a click on the tree acts on the highlighted row, not on the one under the pointer.
- Shows its buttons in Rex's iPhone and iPad app, where a finger can't bring them up as a pointer does. The five toggles for sorting, closing or opening every folder, auto-collapse, the peek and the details are now labelled buttons under the top row, always in view. `?`, the icon in the bottom corner, and a page's back arrow and its `⤢`, which shows the file across the window, look like buttons there too. A tap close beside one presses it. On a computer, nothing changes.
- Scrolls one row for each turn of the wheel that your terminal sends, not three. Rex sends a turn for each row your fingers cross on a trackpad, so the rows now move as far as your fingers do. After a fast scroll, the tree or a page slows to a stop, unless `[shimmer] enabled` is `false`. Your terminal chooses how many turns one click of a mouse's wheel sends, so a click may scroll less than before.
- Stops drawing and animating in Rex while its pane is off screen, because you are in another tab of the session or another pane is zoomed over it. It keeps following the agent, so everything is there when you come back, and a call that is still running lights up again.
- Keeps up with a fast scroll or a flick over a slow connection.
- Shows a change in a closed folder within half a second on Linux, as it does on a Mac. The count of changed files could take 5 minutes to follow while the pane was out of focus. This takes one inotify watch for each folder that git doesn't ignore. If your system allows too few, only the open folders are watched, and the [troubleshooting section](https://github.com/macintacos/agent-filetree/blob/v0.1.0/docs/install.md#troubleshooting) says how to raise the limit.
- Is tested with OpenCode 2.6.7. Beside any other version, the bottom corner says `untested` until the agent's first call.
- Gives the background of a marked row, and of the row under the cursor or the pointer, a little more room around the text. The room above and below needs a terminal that shows pictures through the Kitty graphics protocol, such as Rex.
- Claude Code no longer waits for agent-filetree before each tool call. If the hook can't run, the tree misses the call instead of Claude Code blocking it. To get this, run `agent-filetree setup` after you upgrade, then restart Claude Code.

### Removed

- Guards. `x` no longer locks a path, and agent-filetree no longer stops the agent's edits. To keep an agent out of a file, use the agent's own permission rules.

If you used guards, do these when you upgrade:

- With OpenCode, run `agent-filetree setup`, say yes to removing the guards plugin, and restart the OpenCode service. To remove it by hand instead, delete the entry ending in `plugins/opencode/guards` from `plugins` in your global `opencode.json` or `opencode.jsonc`, then restart the service. Until then, the old plugin still denies edits to every path you guarded.
- If your config file sets `toggle_guard` under `[keymap]`, delete that line, because agent-filetree no longer starts with it there.
- You can delete `~/.local/state/agent-filetree/guards/`, which held your guards.

### Fixed

- Marks the right files when a Claude Code command changes folder first, as in `cd crates && rm a.rs`. The tree used to look for them in `crates/crates`.
- Follows an OpenCode shell command into the folder its `workdir` names when that path is relative, such as `crates/core`. The tree used to stay in the session's folder.
- Shows a shell command in the feed as a shell reads it. A redirect written without a space, as in `echo hi>out.txt`, no longer shows, a `\` that continues a line is gone, and a narrow pane no longer cuts a `$(…)` in half. A commit's subject keeps its backslashes, as in `match \d+`, and a call's page shows a heredoc's closing tag.

**Full Changelog**: https://github.com/macintacos/agent-filetree/compare/v0.0.2...v0.1.0

## 0.0.2

agent-filetree 0.0.2 fixes the Claude Code plugin's hooks, so you can keep them working when the `agent-filetree` on your `PATH` can't run.

### Fixed

- The Claude Code plugin's hooks now run the program its `command` option names, as `/filetree` does. Set the option to the binary's absolute path if the `agent-filetree` on your `PATH` can't run, such as a mise shim that fails, which blocks every tool call.

**Full Changelog**: https://github.com/macintacos/agent-filetree/compare/v0.0.1...v0.0.2

## 0.0.1

agent-filetree 0.0.1 adds a live file tree that sits beside OpenCode or Claude Code, in a split of the [Rex](https://www.superlogical.com/rex/docs) terminal multiplexer, and follows what the agent reads, edits and runs. It is the first release.

### Added

- Follows the agent from file to file until you use the tree yourself, and moves to the new folder when you switch sessions or the agent changes directory.
- Lights up the files the agent is working on, then turns each one's icon into what it did, such as read, edited or deleted.
- Says in the bottom corner what is running, what went wrong, and how many files the last turn changed. `A` opens a feed of the agent's calls, where you can inspect each one and see what has changed in its file since the last commit.
- Steps through every change the agent made when you press `]` then `c`.
- Opens a file the way a folder opens, a step at a time with `l`: a peek under its row, then the whole pane, then the whole window.
- Shows the branch, the lines added and deleted in each file, inline images, and diffs, which your own git pager draws where there is room.
- Works with the mouse throughout, and every row has a menu of what you can do with it.
- Searches file names and contents, and jumps to recent folders and to files edited outside the project.
- Goes to a file you name with `@` in a prompt, and lists each `file:line` the agent named in its replies when you press `gr`.
- Marks files to copy their paths, add them to your prompt, give them to the agent as context, or guard them from its edit tools.
- Opens a file in your editor, in a pane floating over the window, or a shell in a split below the tree.
- Hides dotfiles with `H`, any file or folder names you list, and the kinds of agent activity you don't want to see.
- Lists every key when you press `?`, where you can filter them and run one. A config file remaps them, and sets the icons, the colours and what each row shows.

### Install

agent-filetree needs Rex, and runs on macOS and Linux, on arm64 and x86_64. Linux needs glibc 2.39 or later, as in Ubuntu 24.04.

Install it with [mise](https://mise.jdx.dev), then let it register its plugins with OpenCode and Claude Code. For the first 24 hours after the release, add `@0.0.1` to the end of the first command, because mise skips a release that new unless you name its version:

```bash
mise use -g github:macintacos/agent-filetree
agent-filetree setup
```

Start with the [user guide](https://github.com/macintacos/agent-filetree/blob/v0.0.1/docs/guide.md): it has a recommended setup and a walkthrough of each common task. The [install page](https://github.com/macintacos/agent-filetree/blob/v0.0.1/docs/install.md) covers installing without mise, upgrading and troubleshooting, and the [reference](https://github.com/macintacos/agent-filetree/blob/v0.0.1/docs/reference.md) lists every key.

**Full Changelog**: https://github.com/macintacos/agent-filetree/commits/v0.0.1
