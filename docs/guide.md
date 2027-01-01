# User guide

agent-filetree is a file tree that sits beside your coding agent and shows what the agent
reads, edits and runs, as it happens. This guide sets it up, then walks through what
people do with it most. Open the tree and try each step as you read.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="images/live-dark.gif">
    <img src="images/live-light.gif" width="300" alt="The file tree during one turn. Folders open to the files the agent works on, which light up as it finds, reads, creates and edits them, each with signs at the end of its row for what was done. The bottom right corner shows an icon for each of its last calls and a failed test run, and at the end it says 3 files changed. The row above it names the most useful keys.">
  </picture>
  <br>
  <em>One turn, seen from the tree: a search, two reads, two edits, a new file, a test run that fails, another edit, and a run that passes.</em>
</p>

| You want to | Go to |
| --- | --- |
| get it running, with settings that work well | [Set it up](#set-it-up) |
| know what the icons and colours mean | [Read the tree](#read-the-tree) |
| see what the agent is doing right now | [Watch the agent work](#watch-the-agent-work) |
| check its changes before you accept them | [Review what it changed](#review-what-it-changed) |
| read everything a branch changed, and comment on it | [Comment on a branch's changes](#comment-on-a-branchs-changes) |
| know why a call failed or was denied | [Find out what went wrong](#find-out-what-went-wrong) |
| point the agent at a file, or see the one it means | [Talk about a file](#talk-about-a-file) |
| find a file, or text in one | [Find something](#find-something) |
| change a file yourself | [Edit a file yourself](#edit-a-file-yourself) |
| get the tree back to the agent | [When the tree is somewhere else](#when-the-tree-is-somewhere-else) |

## Set it up

You run your agent, OpenCode or Claude Code, in a pane of
[Rex](https://www.superlogical.com/rex/docs), a terminal multiplexer. The tree opens in a
split to the right of that pane.

1. Install agent-filetree with the three steps in the [README](../README.md#install).
   Answer `y` to each question `agent-filetree setup` asks. One of them opens the tree by
   itself whenever an agent starts, so it is there from the first call.
2. Restart what `setup` lists, then start your agent in Rex. The tree opens beside it.

If you answered `n` to opening it by itself, type `/filetree` in the agent when you want
the tree. The [`autoOpen`](config.md#plugin-options) option changes your answer later.

This setup works well:

- **A wide window.** The tree takes 35% of the agent's pane and is made for a narrow one:
  34 columns are enough, which is about 100 columns shared between the two. To give it a
  different share, set the plugin's [`ratio`](config.md#plugin-options).
- **A Nerd Font**, so the icons draw. If you see boxes instead, set `glyphs` as below.
- **Your own editor**, for when you open a file from the tree. The companion uses
  `$EDITOR`, or `nvim` without one.
- **Two optional tools**, which the tree uses when it finds them:
  - [ripgrep](https://github.com/BurntSushi/ripgrep) searches file contents.
  - [zoxide](https://github.com/ajeetdsouza/zoxide) ranks the folders you can jump to.

Settings live in `~/.config/agent-filetree/config.toml`. You can start without the file.
Most people need these two at most:

```toml
[editor]
command = "vim" # only for another than $EDITOR

[theme]
glyphs = "plain" # only for a terminal without a Nerd Font
```

## Read the tree

The icon before a name shows what the row is: a folder, or the file's type. The signs at
the end of the row show what the agent did there: a blue eye for read, a yellow pencil for
edited, a green plus for created, a red bin for deleted. A file it read and then edited
has both, the newest at the edge.

A light moving across a name means a call is working on that file now, in the colour of
what the call does. Each call has its own light, so a read and then an edit show as a blue
one and a yellow one. A soft glow stays for eight seconds after the call. While the glow
lasts, the sign says [which tool](reference.md#the-tools) the agent used, if that tool has
one. When a call has changed a file,
[its row moves once](behaviour.md#how-a-changed-files-row-moves) to show how. To turn all
of this motion off, set [`[shimmer] enabled = false`](config.md#config-keys).

Once a call ends, a coloured name means the agent changed that file in its latest turn.
The colours are your terminal theme's own, so their shades may differ from the pictures
here.

Five other places are worth a look:

- **The highlighted row** is the cursor. Only you move it. Folders open around it as the
  agent works.
- **The numbers near the end of a row** count the lines added and deleted since the last
  commit.
- **The bottom right corner** shows the tools the agent last used, and says what it is
  running, what went wrong, or how many files its last turn changed.
- **The top row** names the project, its branch and how many files git reports changed, as
  in `±5`.
- **The row under it**, once the agent has touched a file, says whether the tree shows all
  files or only the touched ones, as in `all  touched 5  T`. Click the other one to
  switch.

[Signs and colours](reference.md#signs-and-colours) lists the rest.

These keys are enough to start with:

- <kbd>j</kbd> and <kbd>k</kbd> move down and up.
- <kbd>l</kbd> opens what is under the cursor, a step further each time, and <kbd>h</kbd>
  goes back a step.
- <kbd>w</kbd> goes to the next file the agent changed.
- <kbd>f</kbd> goes to the file the agent is on.
- <kbd>T</kbd> shows only the files the agent touched, and again shows them all.
- <kbd>?</kbd> lists every key. Press one there to run it, or <kbd>/</kbd> to filter.

You don't have to remember them. The row above the bottom one names the most useful keys
for where you are, such as `l peek  ↵ page  e edit  space fullscreen` on a file, and it
changes as you move. You can click them too.

When a key here has two characters, such as <kbd>]c</kbd>, press one after the other. A
capital letter, such as <kbd>A</kbd>, is Shift and that letter.

The mouse works too. Click a folder or a file to open it, and right-click a row for a menu
of what you can do with it. <kbd>m</kbd> opens the same menu for the cursor's row. In
Rex's iPhone and iPad app, swipe up or down to move the highlight, tap to open the
highlighted row, and tap twice for its menu. You can tap anywhere on the tree. In the
menu, swipe to an item and tap anywhere to run it. To close the menu, tap twice; a single
tap beside it runs the item too. The buttons under the top row sort the tree, close or
open every folder, and more. See [On a phone](reference.md#on-a-phone). With a mouse or a
trackpad on an iPad, click as you would on a computer.

## Watch the agent work

1. Ask the agent for something. Each file it reads, changes or finds lights up, whether it
   uses its own tools or a shell command such as `cat`. A closed folder
   [opens to those files alone](behaviour.md#following-the-agents-files), and a dim row,
   as in `12 more`, counts the rest. Click that row to show them all.
2. Keep watching as the agent moves on. When its newest files are all off screen, the tree
   [scrolls to them](behaviour.md#scrolling-to-the-agents-files).
3. For a command, look at the bottom right corner. It names the command, and after two
   seconds it says how long the command has run, as in `cargo nextest run · 14s`.
4. Press <kbd>j</kbd>, or click a row. The tree and its cursor now stay where you put them
   while the agent carries on. When the agent works on a file off screen, the corner
   points there, as in `↑ ✎ session.rs  f`.
5. Press <kbd>f</kbd> to go to that file. The tree scrolls with the agent again after
   that, or once you go back to the agent's pane.
6. When the turn ends, the corner says how many files it changed, as in
   `5 files changed  w`.

For a running list of everything the agent does, press <kbd>A</kbd>. The activity, which
the settings and the other pages call the feed, opens below the tree, newest call last.
Press it again to close it.

## Review what it changed

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="images/peek-dark.png">
    <img src="images/peek-light.png" width="300" alt="A peek open under middleware.rs, whose row ends with an eye and a pencil. The peek shows when the agent read and edited the file, three lines of code with an added one on a green background, and line 8, 1 of 2 changes. Its last row names the keys for the page and for closing it.">
  </picture>
  <br>
  <em>A peek: the first change in a file, without leaving the tree.</em>
</p>

1. Press <kbd>w</kbd>. The cursor goes to the next file the agent changed this session, in
   the tree's order, and from the last one round to the first. <kbd>b</kbd> goes the other
   way.
2. Press <kbd>l</kbd>. A peek unfolds under the file, with the lines around its first
   change.
3. Press <kbd>]c</kbd> for the next change. After a file's last change it goes to the next
   file, so this one key walks through everything the agent changed. <kbd>[c</kbd> goes
   back.
4. Press <kbd>l</kbd> again for the file's page, which fills the tree's pane. <kbd>d</kbd>
   switches between the diff and the whole file, on the same line. The diff holds all that
   the branch changed in the file, including what the agent has already committed.
5. Press <kbd>Space</kbd> for `fullscreen`: the file takes the whole Rex window, with the
   tree still beside it. Press <kbd>Space</kbd> again to put everything back.

<kbd>h</kbd> goes back a step from a peek or a page, and from fullscreen when you opened
it from the page. The screen names these keys as you go: on a peek's last row, above the
bottom row while a page is open, and under the file in fullscreen.

## Comment on a branch's changes

Do this when the agent has finished something and you want to read all of it, then send
back what should change.

1. Press <kbd>r</kbd>. Beside an agent in Rex, the review takes the whole window: a list
   of the changed files, and next to it one diff that holds them all. It starts at the
   file your cursor was on. In a narrow pane where you see the list first, press
   <kbd>l</kbd> for the diff.
2. Press <kbd>]c</kbd> to go from change to change. After a file's last change it goes on
   to the next file.
3. Press <kbd>c</kbd> on a line to comment on it. A box opens under the line. Type what
   you want changed. `Tab` picks what kind of comment it is: `Feedback`, `Issue`,
   `Question` or `Nit`. Then press `Ctrl-s` to save it. `Esc` keeps it as a draft instead,
   which step 7 leaves out.
4. To comment on several lines, press <kbd>v</kbd> on the first, <kbd>j</kbd> down to the
   last, then <kbd>c</kbd>. <kbd>C</kbd> comments on the whole file.
5. To show the agent the code you want, press <kbd>s</kbd> instead of <kbd>c</kbd>. The
   box opens with the line, or the lines you selected, for you to edit. In a box that is
   open already, `Ctrl-g` adds them. Press the up arrow to go from the code to your words
   above it. In the code `Tab` indents, so use `Shift-Tab` there to change the type.
6. Press <kbd>x</kbd> when you are done with a file. It closes, and the cursor goes to the
   next file you haven't viewed.
7. Press <kbd>S</kbd>. Your saved comments appear in the agent's prompt, each with its
   file, lines and type, and the keyboard goes there too. Add anything you like, then send
   it.

You don't have to open the review first. Press <kbd>T</kbd> in the tree to list only the
files the agent touched, and open one with <kbd>Enter</kbd>. To comment on a line that
changed, or one near it, press <kbd>c</kbd> there: the review opens with the box ready.

You can stop halfway: <kbd>q</kbd> goes back to where you were, and pressing <kbd>r</kbd>
again from there returns to the line you left. Your comments are still there after you
close the tree. In a review, <kbd>?</kbd> lists every key, and <kbd>/</kbd> finds text in
the diff. [The review](behaviour.md#the-review) says how it picks what to compare with,
and what happens to a comment whose lines change.

## Find out what went wrong

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="images/activity-dark.png">
    <img src="images/activity-light.png" width="300" alt="The activity open below the tree, listing a new file, two edits and a commit. The cursor is on the last line, which reads cargo test, then exit 101 in red. A row under it names three keys.">
  </picture>
  <br>
  <em>The activity after a failed command.</em>
</p>

1. Look at the corner. A failed command shows its exit code, as in
   `cargo test · exit 101`. In OpenCode, only a command that reads, searches or edits
   files does.
2. Click those words. The activity opens with its cursor on that call. From the keyboard,
   press <kbd>A</kbd> to open the activity, <kbd>Ctrl-w j</kbd> to move into it, and
   <kbd>k</kbd> to reach the line. The corner doesn't mention a call that OpenCode's
   permission rules denied, so use the keys to reach that one too.
3. Press <kbd>Space</kbd>. The call's page shows its whole command, why it failed, how
   long it took and which agent made it, then what has changed in its file since the last
   commit.
4. Press <kbd>h</kbd> to go back to the activity, and again to return to the tree.

## Talk about a file

To name a file in the prompt you are writing:

1. Put the cursor on it and press <kbd>@</kbd>. Its path lands in the agent's prompt. For
   several files, mark each with <kbd>v</kbd> first, or drag over them.
2. Press <kbd>ga</kbd> to go to the agent's pane and finish the prompt.

To have the agent know about files on every turn without naming them, press <kbd>a</kbd>
instead. The bottom row then counts them, as in `2 in context`. <kbd>gc</kbd> takes them
back.

It works the other way round too:

- Write a file's name with `@` in a prompt, as in `fix @src/main.rs`, and the tree goes to
  that file when you send it.
- When the agent answers with lines such as `src/main.rs:12`, press <kbd>gr</kbd> to list
  them and <kbd>Enter</kbd> to open the file there.

## Find something

- **A file or folder by name:** press <kbd>/</kbd> and type part of it. The cursor goes to
  the first match. <kbd>Enter</kbd> keeps the search, <kbd>n</kbd> goes to the next match,
  and <kbd>Esc</kbd> ends it.
- **Text in files:** press <kbd>g/</kbd>, type the text, and press <kbd>Enter</kbd>. Files
  the agent changed come first. Move to a hit and press <kbd>Enter</kbd> to open the file
  at that line.
- **Another project:** press <kbd>zi</kbd> for your recent folders, type to filter, and
  press <kbd>Enter</kbd>. Only the tree moves, not the agent.

## Edit a file yourself

- <kbd>e</kbd> opens the file you are on in your editor, in a pane that floats over the
  window. It works in the tree, on a page, in the review, in the activity and on a match
  of a search for text, and opens at the line you were looking at. Quit the editor to come
  back.
- <kbd>t</kbd> opens a shell below the tree, in the file's folder.
- <kbd>y</kbd> copies the file's path.

## When the tree is somewhere else

- **The cursor isn't on the agent's file.** Press <kbd>f</kbd>.
- **The tree shows another folder.** The top row names the project the tree is in. In a
  folder inside it, the row below gives the path, such as `crates/core`. Press
  <kbd>_</kbd> to go to the agent's directory and follow it from there. The bottom row
  says `following the agent`. If it says `not following the agent`, press the key again.
- **A file is missing.** <kbd>H</kbd> shows or hides names that start with a dot. The
  [`tree.ignore`](config.md#config-keys) setting hides others.
- **Nothing moves.** Read the corner. It says when there is no agent to follow, as in
  `waiting for Claude Code`. [Troubleshooting](install.md#troubleshooting) covers those
  messages.
- **You want it gone.** <kbd>q</kbd> closes the tree, and `/filetree` opens it again.

## Where to go next

- [Reference](reference.md): every key, click, sign and command-line flag.
- [Config file](config.md): every setting, the colours, and how to change a key.
- [How it behaves](behaviour.md): exactly what each part does, for when it surprises you.
- [Installing in detail](install.md): other ways to install, upgrading, each plugin, and
  troubleshooting.
