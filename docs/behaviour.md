# How it behaves

What each part of agent-filetree does, exactly. Come here when it does something you
didn't expect, or before you change it. The [user guide](guide.md) is the place to start,
and the [reference](reference.md) lists the keys, the clicks and what each sign means.

The program that draws the tree is called the companion here. A part of the companion "has
the keys" when it gets what you type. A key in code style, such as `<C-w>j`, is written in
[key notation](config.md#key-notation), and every one is the default, which you can
[remap](config.md#remapping-keys).

## Following the agent

The companion follows the session its pane shows, and roots the tree at that session's
folder. It changes root when you switch sessions, and when the agent moves to
[another directory](#following-the-agents-directory).

### Following the agent's files

The tree opens closed folders to the files the agent works on, lights them, and
[scrolls to them](#scrolling-to-the-agents-files) when none of the newest is on screen. It
never moves your cursor. The cursor stays on the row where you left it. As folders open,
one row stays on the same line of the screen: a file there that the agent is working on,
or else the cursor's row. Once you
[press a key, click or scroll](#scrolling-to-the-agents-files), the cursor's row comes
first.

- **What opens a folder:** a call that reads, changes or commits a file opens the folders
  above it, even when the call fails. So does a file that
  [changes on disk while a command runs](#shimmer). Any other call that names or finds
  files, such as a search, opens them for its first ten files. A shell command counts by
  what it does: `cat` reads, and `sed -i` edits. [How a folder opens](#how-a-folder-opens)
  says what you see.
- **What an opened folder shows:** only the files the agent touched there, then a dim row
  that counts the rest, as in `12 more`. Click that row, or press `l` on it, to show them
  all. A folder you open yourself always shows everything.
- **Folders that lead to one place** share a row, as in `crates/core/src`. They split up
  when the agent touches something else in one of them, or when you show all of one.
  Closing the row closes every folder on it, so `crates/core/src` becomes `crates`, and
  opening that shows all of `crates`. The row that counts the rest counts only what the
  last folder leaves out, not the ones before it.
- **When a folder waits to open:** while a list or a search prompt has the keys, while a
  mouse button is down, and for two seconds after your last key, click or wheel turn, or
  the pointer's last move over the tree.

`f` takes the cursor to the file the agent is on, or to the last one it touched. When that
file has no row, because it is gone or hidden, `f` goes to the newest one that has. When
none has, `f` says `no agent file here`.

While the agent works on a file off screen and the feed is closed,
[the footer's corner](reference.md#the-corner) points at it, as in `↑ ✎ session.rs  f`.
Click it, or press `f`, to go there.

When the tree jumps to a file, its folder's row shows too, whenever the pane is tall
enough for both. `f`, `w`, `b`, `n`, `N`, a name search, a hit in `g/` or `gr` and a line
in the feed all jump. `j` and `k` scroll a row at a time.

`w` and `b` step through the files the agent changed, in the tree's order and round again
from the last to the first, opening the folders above each. They step through the files it
read when it has changed none. An open page follows along.

`]c` and `[c` go through the changes in those files instead of the files. With neither a
peek nor a page open, `]c` starts at the cursor's file when it has changes, and opens its
peek there.

### Scrolling to the agent's files

When none of the files the agent is working on now, or else the last ones it worked on, is
on screen, the tree scrolls to them in 0.24 seconds. The newest file comes into view with
its folder, and with the agent's other files off screen that fit around it.

The tree then stays while a call runs on a file there, and for a full second after the
last [light](#shimmer) on screen goes out. The glow that a light leaves doesn't count.
Work elsewhere doesn't move the tree sooner. If the agent's newest work is off screen by
then, the tree scrolls to it. It doesn't go back to files it missed in between, which keep
their signs and their lines in the feed.

- **Once you press a key, click or turn the wheel,** the tree stays where you took it. It
  scrolls to the agent's files again under the same conditions as it
  [moves to another directory](#following-the-agents-directory), such as when you leave
  the pane or press `f`.
- **After you press `f`,** the tree stays on that file for at least a second. It doesn't
  go to work that had ended before you pressed it.
- **While a review is open,** the tree behind it doesn't scroll.
- **While the pointer moves over the tree,** and for two seconds after, it doesn't scroll.
- **Your cursor can end up off screen.** The next key that moves it scrolls back to it.
- **Files that git ignores** neither make the tree scroll nor keep it where it is, unless
  you [show activity on them](config.md#config-keys).
- **With `[shimmer] enabled = false`,** the tree goes there in one step, and stays until
  four seconds after the last call on a file on screen ends. No setting stops the
  scrolling itself.
- **In a root you picked yourself,** the tree still scrolls to the agent's files there.

### Following the agent's directory

The tree starts at the session's folder, then roots itself at each directory the agent
moves to. Only the session's own agent moves it, never a subagent.

- With Claude Code, the tree follows the working directory: a `cd`, or entering or leaving
  a worktree, moves it.
- With OpenCode, the tree follows the working directory of each shell call.

Once you press a key, click or turn the wheel, the tree stays in its directory. It moves
again when you press `f` or leave the pane, unless a peek, a page, the feed, a list, marks
or a search is still up. In a terminal that doesn't report when a pane loses focus, it
moves again after 30 seconds without input. When the agent moves several times meanwhile,
the tree goes only to the last directory. A move keeps the folders you had open.

A move puts the cursor on the file or folder where you last left it, or on the nearest
folder above that. When the tree shows none of these, the cursor goes to the first row.
When the tree comes back to the directory where you left the cursor, the cursor returns to
its file, and the folders above that file open again. If you move the cursor in the
meantime, it keeps your newer choice instead. The companion forgets the place when you
pick a root or the session changes.

While the tree shows a folder inside [its project](#the-header), the row under the header
names that folder by its path from the project's top, such as `crates/core`. Each time the
tree goes to another folder, whether the agent or you took it there, its rows fade in from
the top down in about a third of a second. They show at full strength at once when your
terminal doesn't report its colours, when `NO_COLOR` is set, and with
`[shimmer] enabled = false`.

When you pick a root yourself, with `-`, `zi`, `go`, or `gr` on a file outside the root,
the tree stops following the agent and stays at your root. Press `_` to take the tree to
the agent's directory at once and follow the agent again. While the tree follows the
agent, `_` stops it and leaves the tree where it is. The footer says
`not following the agent` when you stop it, and `following the agent` when `_` resumes it.
Switching to another session, other than one of its subagents', also makes the tree follow
again, without a footer message.

While no session shows, on OpenCode's home screen or after a session ends, the tree stays
where it is and `_` does nothing. When a session shows again, even the same one, the tree
goes to its folder and follows the agent, also if you had picked a root.

Moving the tree doesn't change which edits count as
[outside the project](#edits-outside-the-project), except that another worktree of the
same repository joins the project once the agent works there.

OpenCode has no working directory that a `cd` changes. The tree follows the `workdir` the
agent gives a shell call, and returns to the session's folder on a shell call without one.

### Naming a file in a prompt

Name a file with `@` in a prompt you send to the agent, such as `fix @src/main.rs`, and
the tree opens the folders above it to show it. The cursor stays where it is.

- It works with paths you type, paths the `@` key adds, and OpenCode's own `@` completion.
- A relative path starts from the session's directory. In Claude Code it starts from the
  agent's current directory, then the project's.
- Put double quotes around a path with a space, as in `@"my notes.md"`. The `@` key does
  this for you.
- A line range after the path, such as `#12-20`, is ignored.

The tree stays where it is when:

- The file doesn't exist, or is outside the tree's root.
- The tree [hides the file by its name](config.md#config-keys). The footer says nothing.
- Git ignores the file, unless [`zg`](#shimmer) or `activity.gitignored` is on.
- You pressed a key or used the mouse in the companion in the last 5 seconds.
- A palette or the search prompt is open, or the feed or a page has the keys.
- You sent the prompt more than 10 seconds ago, as when the companion opens later.
- A subagent got the prompt, because the agent wrote it.

## The tree

### Moving and folding

- `<C-d>` and `<C-u>` scroll the view and the cursor by half the view. `<C-e>` and `<C-y>`
  scroll the view by a row, and the cursor moves only to stay on screen.
- When a jump moves the cursor or the view more than a row, such as `G`, `<C-d>` or a
  click, both glide there in 0.15 seconds. Keys and clicks act at once, without waiting
  for the glide.
- Your terminal sends one or more turns of the wheel as you scroll, and each scrolls one
  row. Rex sends a turn for each row your fingers cross on a trackpad. How many another
  terminal sends, or one click of a mouse's wheel, is up to the terminal.
- A fast scroll of the tree or a page trails the turns by a few rows. It slows to a stop
  about 0.2 seconds after the last turn, which on a Mac's trackpad can come after you lift
  your fingers. A slow scroll shows each row at once, and the feed and the lists always
  do. With `[shimmer] enabled = false`, every scroll shows each row at once, and nothing
  glides.
- `}` goes to the next row that is no deeper than this one, past what is in this folder.
  `{` goes back the same way, which from the first row in a folder is the folder's own
  row.
- `h` collapses the folder under the cursor, or moves to its parent folder. `l` expands
  the folder. On a file, both work [a step at a time](#a-files-peek-and-page).
- `-` roots the tree one folder up, and does nothing at `/`.
- `zc` collapses the folder under the cursor, or its parent folder, and moves there. `za`
  does the same on a file.
- `zR` expands the folders the tree shows, three levels deep and up to 150 at a time. It
  skips `.git`.

### What a tree row shows

At rest, a coloured name means the agent changed the file in its latest turn. While a call
runs on a file, the file's icon and name take [the call's colour](#shimmer). Red also
marks a merge conflict and a broken link.

- **The icon** always shows what the row is: a folder, or the file's type. The agent's
  work changes only its colour. At rest, a folder is blue, and a file has
  [its type's colour](config.md#palette-overrides) or your text colour. When the agent
  edited, created or deleted one in its latest turn, it takes the colour of its badge, the
  mark of what was done: yellow, green or red. With
  [`theme.glyphs`](config.md#config-keys) set to `plain` or `text`, every file shares one
  mark in your text colour, except symlinks and instruction files, and a folder shows `▸`
  or `▾`, or `+` or `-`.
- **The name** takes the badge's colour when the icon does. A deleted file keeps a row,
  struck through, which dims once that turn is over. A file the agent moved keeps its old
  row too, struck through and dim from the start, with no signs. A file git ignores has a
  slanted name, dimmer than the rest, and a dimmer icon.
- **The signs** at the right end say what the agent did to the file this session, one for
  each kind of thing, such as an eye and a pencil for a file it read and then edited. The
  newest stands at the edge. Up to two older ones stand before it, and the older a sign
  is, the fainter it is. A closed folder's signs cover everything inside it.
- **The rest of the right end** shows the first of these that applies: the lines added and
  deleted, `conflict`, or git's letter. On a marked row, a check takes the edge, and the
  signs stand just before it. Beside a dimmed name, the line counts, the age and git's
  letter are as dim as the name, until you point at the row.
- **The row you point at**, with the cursor or the mouse, says one more thing when it
  shows none of those: `ignored`, `untracked` or an age.

[Signs and colours](reference.md#signs-and-colours) says what each of these means.

`I` adds the age of every row, its lines from 44 columns and its size from 52, until you
press it again or quit. [`tree.columns`](config.md#config-keys) picks which it may add.
While a call runs on a file, or inside a closed folder, the row that would show an age
shows how long the call has run instead, as in `14s`, in cyan. A closed folder that git
doesn't ignore says nothing of a call on an ignored file inside it, unless
[`zg`](#shimmer) or `activity.gitignored` is on. A name too long for the pane loses its
middle. What doesn't fit beside a whole name goes: the older signs first, then the counts,
then the newest sign.

`H` shows or hides the files and folders whose names start with a dot, until you quit, and
the footer says which. [`tree.show_dotfiles`](config.md#config-keys) sets how they start.

A project without a row to show says `empty folder`, or `only hidden files`.

### Shimmer

While the focused session family's agent reads, writes, searches, runs a command or
commits, each row it touches shimmers: a soft light crosses the icon and name, lifting the
ground under them, and starts again until the call ends. It moves at one speed, so it
crosses a three-letter name in just under a second and a ten-letter one in 1.3 seconds.
The first crossing always finishes, however quick the call, unless
[a new, deleted or moved file's row](#how-a-changed-files-row-moves) does something else
in its place. After the first crossing, the light fades where it is within 0.3 seconds of
the call's end, and the name settles into its resting colour. While the call runs, the
name is bold, and the icon and name are in the colour of the light.

Each call has a light of its own:

- **Calls on one file in quick succession** light it one after another, 0.45 seconds
  apart, so a read and the edit right after it show as a blue light and then a yellow one.
  A light waits 0.9 seconds at most. When calls come faster than that, their lights run
  into each other.
- **Two calls at once** both light the row, the newer one's light on top.
- **A row that shows later** is lit from when it shows, such as when its folder opens or
  the pane comes back on screen, up to three seconds after the call ends.

In Claude Code, the light starts while Claude is still writing a call that reads, edits or
writes a file, as soon as it has named the file. So a long edit lights its file for the
seconds Claude takes to write it. A shell command, a search or any other tool lights its
files once the call is written and starts. OpenCode reports a call only then, whatever the
tool.

The light takes the colour of the badge the call leaves: blue read, yellow edited, green
created, red deleted, your text colour committed or pushed. A call that leaves no badge,
such as a search, or one that failed, shimmers in
[its tool's own colour](reference.md#the-tools), or in cyan when the tool has none or has
your text colour. When OpenCode's permission rules deny a call, its light goes out at
once, even during its first crossing. Claude Code doesn't report a call it refused, so
that light runs until the turn ends or two minutes pass. The end of a turn that you
interrupt, or that fails, puts out its lights too.

A search lights the folder it searches while it runs, then the files it found. A search of
the root, or of a folder above it, lights nothing until then. The feed line of the agent's
own search tool names the folder, or the tool when it searches the root.

Until the light and the glow after it are gone,
[the sign of the tool](reference.md#the-tools) stands at the row's right end in place of
the call's badge.

Shell commands and tools the companion doesn't know light the files they name too, when
those exist. Some badges below need the exit status to prove the step that earns them,
which means that the whole command could end with status 0 only if that step succeeded.
The status proves nothing about a step in a loop, or before a `;`, a `|` or a `||`.

- **A command that reads files**, such as `cat`, `sed -n` or `jq`, lights them as the
  agent's read tool does, and leaves the read badge. `cp` does this with the files it
  copies from.
- **A command that edits files in place**, `sed -i`, `perl -i` or `yq -i`, lights them as
  the agent's edit tool does, and leaves the edited badge.
- **A command that searches**, such as `rg`, `grep` or `find`, lights what it looks
  through, then the files its output lists. `ls` and `tree` light only the folder they
  list.
- **A command that deletes files**, `rm` or `git rm`, lights them in red when it starts,
  while they still exist. They get the deleted badge once the command ends with status 0.
  A recursive delete, such as `rm -r src`, marks each folder it is given, as one row. One
  command can hold several deletes. When its exit status leaves any of them unproven, the
  companion also checks that everything the command deletes is gone. If something is still
  there, or there again, a file gets the badge only when the status proves its delete and
  the command names it without a wildcard.
- **A command that moves files**, `mv` or `git mv`, lights them in their badge's colour
  once it ends, when the exit status proves the move. The companion looks at the disk to
  see whether the last path is the file's new name or the folder it went into. When a file
  is in neither place, or still at its old path, its move lights nothing.
- **A `git commit`** lights the files it commits in their badge's colour once it ends.
- **A command that writes files**, `touch`, `mkdir`, `cp` or a `>`, lights what it writes
  in the badge's colour once it ends, when the exit status proves the write. Otherwise
  what it writes gets no badge. A file then lights only as a change on disk, as a script's
  files do, and a new folder stays dark. These get no badge either:
  - what `touch`, `mkdir` or `cp` writes with an option the companion doesn't know, such
    as `touch -t`, or through a wildcard
  - the copies that `cp` makes with `-r`, or onto a last path that may be a file, as in
    `cp a.rs b.rs`; one that ends in a `/`, or that takes several files, is a folder
- **Any other program** lights the files its command names, as `sh check.sh` does
  `check.sh`. `codegraph` also lights what its output names.
- **A tool the companion doesn't know**, such as one from an MCP server, lights the files
  and folders its input names, then those its output names.

Starting a subagent or reading its report, messaging another agent, writing a to-do list,
reading a background command's output, asking you a question, and presenting a plan light
nothing, because their text names files the agent isn't touching.

The companion reads a command without running it. It finds a file that the command names
when all of these are true:

- It can parse the whole command.
- It can tell that this part of the command runs, unless something before it fails.
- It can tell which folder this part runs in, or the path is absolute.
- The name is in a place where it looks, and written in a way it can read.

It looks in four places:

- **An argument of a program** whose name it can read, as in `cat a.rs` or `[ -f a.rs ]`,
  but not in `$(which cat) a.rs`. Of a program it knows, such as those in the list above,
  it leaves out the pattern or script, such as `needle` in `rg needle a.rs`, and the
  values of the options it knows. Of any other program, and of `git` but for `git grep`,
  it also reads the value in `--option=value`, but not after a `--`, as in
  `cargo run -- --config=a.rs`.
- **The file of a redirect**, after `<`, `>`, `>>`, `>|`, `<>`, `&>` or `&>>`. It skips
  one given to a program whose name it can't read, and a `<` given to `rm`, `mkdir`,
  `touch`, `mv`, `git mv`, `cd`, `pushd` or `popd`.
- **An operand of `[[ ]]`**, as in `[[ -f a.rs ]]`.
- **A program it doesn't know**, when it is a relative path with a `/`, like `./check.sh`.

It can read a name written in these ways:

- **As text**, plain, in quotes, or with a `\` before a character.
- **Through a variable** that the command itself sets to a name it can read, without a
  wildcard, as in `f=a.rs; cat $f`.
- **Through one `{a,b}`** in a word without quotes, but not in the program itself.
- **Through the variable of a `for` loop** over names it can read, so
  `for f in a.rs b.rs; do wc -l $f; done` lights both files. It can't when the variable
  names the program and the loop gives it several names.
- **Through a `*` or a `?`** outside quotes, in an argument or in an operand of `[[ ]]`,
  typed there or in a `for` loop's list. It lights the files that match on disk, or none
  when more than 200 do. A read, an edit in place or a delete, such as `cat src/*.rs`,
  `sed -i … src/*.rs` or `rm src/*.rs`, marks every file and opens the folder of each. A
  search lights the folder that the wildcard is in, for `**` and `[ab]` too.

It misses a name that fails any of these conditions. These are the common cases:

- **A name written in a way it can't read**:
  - through `**`, `~`, `[ab]`, `!(a)` or `{1..3}`, or through a `*` or a `?` in a word
    that also holds a `~`, `#`, `^` or `|`
  - through two `{a,b}` in one word, or a `{a,b}` in a word with quotes or a `\`, or after
    a `${d}`
  - through a wildcard in a redirect, in `--option=value` or in the program itself, or a
    quoted one that `git rm` matches itself
  - inside `$(…)`, `<(…)` or `$'…'`
  - through a variable the command doesn't set, an array, a value added with `+=`, part of
    a variable, as in `${f%.rs}`, or a value that holds a space or a wildcard and is used
    without quotes
  - through a loop's variable that is copied, as in `g=$f`, or shares a word with another
    loop's, as in `$dir/$f`, when each loop is over several names
  - through the variable of a loop over a wildcard, when it is copied or the word holds
    more than the variable, as in `$f.bak` or `./$f`
- **A name in a place it doesn't look**:
  - inside other text, as in `bash -c 'cat a.rs'`, `dd if=a.rs`, `git show HEAD:a.rs`, a
    heredoc, or `make -fa.rs`; it does read `make -f a.rs`
  - in a variable set for one program, as in `CONFIG=a.rs sh check.sh`
  - in an option of a program it knows, as in `sed -f rules.sed` or `grep -f words.txt`,
    or after an option of `find` other than `-H`, `-L` or `-P`, as in `find -E src`
  - after `rm`, `mkdir`, `touch` or `mv` run by its path, as in `/bin/rm a.rs`
  - only in what one program gives another, as with `xargs` or `find … -exec`
- **Every file of a long list.** When one loop's list or one word gives more than 64
  names, or over 16 KB of them, none of them light, and nor does anything in that loop.
  Names typed out one by one outside a loop's list, or matched by a `*`, don't count
  toward this.
- **A file named through a variable it no longer knows**:
  - a loop's, once the loop ends, one set after `&&`, once that list of commands ends, as
    in `cd src && f=a.rs; cat $f`, or one set where it may never have run
  - any set before an `eval`, `source`, `read`, `mapfile`, `getopts`, `printf`, `unset`,
    `let` or `((…))`, a pipeline whose last command sets one, a call to a function the
    command defines, or a program named by a variable it can't read
  - one longer than 4,096 bytes, or that brings the total for all variables over 16 KB
- **What may never have run**: the whole pipeline after `||`, the body of an `if`, a
  `case`, a function or any loop but a `for` over names it can read, a call to a function
  the command defines, and anything after such a call, after an `exec` of another program,
  or after an `exit` or `return` that may have ended the command with status 0. After a
  `continue` or `break`, even one that runs only if a test passes, it is the rest of the
  loop's body.
- **A relative path where it can't tell the folder**:
  - after a `cd` it can't follow, such as `cd "$dir"`, `cd -- src` or `command cd src`, or
    after `pushd`, `popd`, `source`, `eval`, a call to a function the command defines, or
    a program named by a variable it can't read
  - after a `cd` in an `if`, a `case`, a loop or a pipeline, or after `||`, and anywhere
    in a loop that has one
  - after an option of `git` itself that it doesn't know, as in `git -p diff a.rs`, or
    another program's own option for its folder, as in `make -C src app.rs`
- **The file of a redirect on a group or a loop** whose body may change folder or end the
  command, as in `{ cd src; sort; } < names.txt`, even when its path is absolute.
- **Everything in a command it can't parse**:
  - one with a mistake, such as an unclosed quote, or with syntax it doesn't know
  - one longer than 48 KB, such as one that writes a very large file with a heredoc
  - one with more than 4,096 words and operators, such as `|` and `&&`
  - one with very many loops, `if`s, `case`s or brackets, above all inside each other, or
    with brackets inside an array's index, as in `a[b[1]]=x`
- **A file that a script or a `find … -delete` deletes** when the command doesn't name it.
- **The old place of what `mv` moves**, when that is a folder, when `mv` has an option the
  companion doesn't know, such as `--no-clobber`, a wildcard or a path it can't read, or
  when the exit status doesn't prove the move. A file then lights at its new place, as a
  change on disk.

Limits on time, on the number of files and on where they are, and files that git ignores,
come next.

A script can write files that its command doesn't name. So a file in the tree that changes
on disk while the agent's newest command runs, or within a second of its end, lights as
that command's. It gets no badge, because you or another program may have changed it. A
command lights at most 200 files this way. A burst that would pass that, or that changes
more than 200 folders at once, as a checkout can, lights none of its files.

What a wildcard matches, what a search or `codegraph` prints in the shell, and what an
unknown tool's input or output names, lights only inside
[the project](#edits-outside-the-project), and within two limits: 250 ms to look the names
up, and 200 files. Past either one, a shell command lights only what the command itself
names, and an unknown tool lights nothing. The same two limits hold for the files a
command deletes, and those it names without a wildcard may lie outside the project. Past
either limit, none of them light when the command starts. Once it ends, only a file that
it names without a wildcard, and whose delete the exit status proves, lights and gets the
badge. When the agent's own search tool finds more than 200 files, the folder it searched
lights instead.

A call on something inside a folder that stays closed lights the folder's row, unless git
ignores the file and not the folder.

A file that git ignores opens no folder, so a build doesn't fill the tree. A call on one
lights the file's own row when that already shows, or else the closest ignored folder
above it that does. That light is half as strong as others, and so is its glow. The signs
on an ignored row are fainter too, and its name keeps no colour.

- **A folder a tool has just made**, such as `.venv`, stays closed from the start when git
  ignores it.
- **A folder whose own `.gitignore` ignores everything in it**, such as `.ruff_cache`,
  counts as ignored.
- **A file that git tracks** opens its folder even when a line in `.gitignore` matches it,
  except in a repository below the tree's root.
- **When neither row shows**, nothing lights: a closed folder that git doesn't ignore
  doesn't light for the ignored files in it.
- **When one command's changes to ignored files would light more than 200 rows**, they
  light the topmost ignored folder above each file instead. They light nothing more where
  no folder above is ignored, or when there are more than 200 such folders.

`zg` treats these files like any other until you quit: they open folders and light at full
strength. [`activity.gitignored`](config.md#config-keys) sets how it starts. The feed
lists their calls either way.

Once its light has gone, a touched name keeps a soft glow in the call's colour that fades
over eight seconds, and the icon's colour fades with it. So the files of the agent's last
few calls stay lit together.

The files of one commit light from the top of the tree down, each 120 ms after the one
above, or sooner when that would take the last past 1.2 s. A call whose end never arrives
stops after two minutes. A subagent's touches shimmer too.

When your terminal doesn't report its colours, or `NO_COLOR` is set, nothing can glow. The
name turns bold instead, and an underline three letters wide moves along it.

How often the companion draws depends on what is lit or moving:

- **About 60 a second** while
  [a changed file's row moves](#how-a-changed-files-row-moves),
  [a folder opens](#how-a-folder-opens), the tree or a page
  [glides or slows to a stop](#moving-and-folding), or [the corner](#the-corner) changes.
- **About 30** while a row is lit, [a row's menu](#the-menu-for-a-row) opens, or the
  tree's rows fade in [in another folder](#following-the-agents-directory).
- **Four** while names only glow.
- **None** otherwise, until something changes.

`[shimmer] enabled = false` stops all of these, and shows a menu and a folder's rows whole
at once. A touched row then gets its signs and its resting colour at once, with no light,
glow or tool's sign. A row's running seconds still count.

### How a changed file's row moves

A call that changes a file does more to its row than light it:

- **A new file's name is written in.** The light goes along the row once, in under a
  quarter of a second, and leaves the icon and the letters behind it. It starts when the
  row appears, or when you see it as its closed folder opens.
- **A deleted file's name is struck out**, from its last letter to its first, in 0.15
  seconds.
- **A moved file flies** from its old row to its new one, in 0.28 seconds at most. The
  rows it has passed keep a trail that fades, and its name waits faintly in the new row
  until it lands. When several files move at once, each name is written in at its new row
  instead. A file that moved out of the tree is struck out as a deleted one is.
- **An edited file's name glows** once the light has crossed it and the edit's line count
  has arrived, stronger the more lines changed and always for the same time. Two kinds of
  edit get only [the usual light](#shimmer): one that leaves git's added and deleted
  counts as they were, such as a second change to the same line, and one that another
  call's light has already followed. A closed folder's name glows in the same way when an
  edited or created file inside it changes the folder's count.
- **The line counts** of a created or edited file, or of the closed folder it is in, run
  up to their new numbers in 0.28 seconds, in the call's colour. They do so only on a row
  on screen, while the Git column shows. A count that goes down is right at once. After
  the tree goes to another folder, a change that git first counts there shows at once too.

Rows that are written in or struck out together take turns down the tree. Each starts 60
ms after the one above, or sooner when that would take the last past 0.6 seconds. A file
whose row was there before the companion heard of the call keeps its name throughout.

None of this plays with `NO_COLOR`, or when your terminal doesn't report its colours. The
row then gets what any touched row gets there, the bold and the moving underline for the
call's usual pass. Its name is whole and its count final from the first frame. With
`[shimmer] enabled = false`, not even the bold and the underline show.

### How a folder opens

When a folder opens, its rows come out from under it, the first at once and the last
within 0.28 seconds. The rows below make way, or the rows above when the folder opens
above your cursor. Each row comes up faint in line with the folder's icon and slides to
its place. This happens whether you open the folder or the agent's work does.

- **When the agent's call opens the folder**, the folder's icon and name light up in the
  call's colour as its files come out. The file's own light starts as its row appears.
- **Several folders that open together** each do this at the same time. When rows appear
  in more than six places at once, as when you end a filter, they come up where they stand
  and nothing moves.
- **Your keys don't wait for it.** When you scroll, or move the cursor to a row that has
  yet to come out, the rows below stop moving and stand where they end up.

A folder closes at once. With `[shimmer] enabled = false`, it opens at once too. With
`NO_COLOR`, or when your terminal doesn't report its colours, the rows still come out one
by one, but none of them is faint.

### Auto-collapse

With `[auto_collapse] enabled = true`, or once `zA` turns it on, a folder that activity
opened closes `delay_seconds` after the last call below it ends, so it stays open while a
call inside it runs; a call whose end never arrives counts as ending when its Claude Code
turn ends, or two minutes after it started, whichever comes first. A folder you opened,
closed or toggled with a fold key or a click is never closed for you, and neither is one
holding your cursor when its time comes. `zA` turns auto-collapse on or off until the
companion quits, as the footer says, and forgets the folders that activity opened so far.

### Only the touched files

`T` cuts the tree down to the files the agent touched this session and the folders that
lead to them. `T` again brings every file back, with the folders open as they were before.

The right end of [the row under the header](#the-row-under-the-header) says which of the
two shows, as in `all  touched 5  T`. A click on the other side, or on the key, switches.
When the row has no room for both, it shows only the one that is on, and a click on that
switches too. The switch appears once the agent has touched a file. In a pane under 16
rows it shows only while the tree is cut.

- A file counts when the agent read, changed or committed it, and while a call reads or
  changes it. A call that failed doesn't count, and neither does one that
  [`activity.kinds`](config.md#activity-kinds) or
  [`activity.gitignored`](config.md#config-keys) leaves out, or a file the tree doesn't
  show. [OpenCode's sidebar](#the-count-in-opencodes-sidebar) counts changed files alone,
  so its number can be lower.
- Files join as the agent touches them, and their folders open.
  [Auto-collapse](#auto-collapse) waits until every file shows again.
- `/` finds names among the touched files alone.
- Going to a file the agent hasn't touched, such as a `g/` hit, brings every file back.
- With nothing touched yet, `T` only says `no agent file here`.

### The menu for a row

`m` opens a menu for the cursor's row, and a right-click opens it for the row under the
pointer. So does a click on the `⋮` that row shows at its right end; a second click on it
closes the menu. On a phone, [tap twice](#a-finger) to open it for the cursor's row, and
twice again to close it. That row shows the `⋮` after a tap or a swipe, because a finger
doesn't rest on a row as a pointer does.

The menu lists what else you can do there, each with its key: open or close, edit, show a
file across the whole window, Quick Look on macOS, give it to the agent, name it in the
prompt, copy its path, or open a shell there. While rows are marked, the three that take
marks say how many they act on.

The menu opens out of its row, downward or, near the bottom of the pane, upward. It takes
keys and clicks from its first frame. Its row lies on a faint ground, the menu a step
above that, and the strongest patch marks the item `<CR>` runs. A peek under the row folds
until the menu closes.

The row's facts, such as its line counts, move two cells left to make room for the `⋮`.
Where the name needs that room, the facts go first, then two more cells from the name's
middle, never from its end. While a menu it opened is up, the footer says
`right-click or m opens it`, until you have opened one either way. While one that you
opened with a finger is up, it says `tap to run, tap twice to close`.

On [a page](#the-page), `m` opens the menu under the page's header, for its file, and the
first item closes the page. Closing the menu leaves you on the same line.

Press an item's key, click it, or press `<CR>` on it to run it. `<Esc>`, `q`, `m` or a
click elsewhere closes the menu.

### Colours

The companion takes every colour from your terminal's theme, light or dark, unless your
config [replaces one](config.md#palette-overrides). It works out its greys from the
terminal's background and text colours. It reads those when it starts, when its pane gains
the focus, and every 5 seconds while it is on screen and you are in another pane. On a
terminal that doesn't report its colours, or with `NO_COLOR` set, the cursor's row shows
in reverse video.

## Marks and what they do

A mark is a path, not a row, so it stays through folds, sorts and `-`, even while its row
is hidden. At most 100 paths can be marked at once. The companion refuses a mark past
that, and the footer says `at most 100 marks`.

- `v` or a Ctrl-click marks or unmarks a row, and makes it the range's anchor.
- `V` starts a new range at the cursor's row, keeping the marks already made.
- `J` and `K` move the cursor and mark every row from the anchor to it. Moving back toward
  the anchor shrinks the range again.
- `<Esc>` clears every mark. With nothing marked, it ends a kept name search.

The keys below act on the marked paths, or on the cursor's row when nothing is marked. On
[a row that counts the rest](#following-the-agents-files), such as `12 more`, they then do
nothing, and its menu leaves them out.

### Copying paths

`y` copies the paths relative to the root, one per line, and `Y` copies them as absolute
paths. The copy goes through OSC 52, so your terminal must allow OSC 52 clipboard writes.

### Giving files to the agent

`a` gives the paths to the session as context: the agent sees which files you picked on
each turn, without your naming them. `gc` takes them back. They are relative to the
session's directory.

- OpenCode gets them after a second's pause.
- For Claude Code, the companion writes them to the session's context file, and the plugin
  adds that to every turn's system prompt, from the next turn on, while this companion
  runs. When the pane moves to a new session on `/clear` or `/resume`, the context moves
  with it.

While the session holds context sent from this companion, the footer shows `N in context`.
When sending or clearing fails, the footer says why: `no session for context` on the home
screen, otherwise `OpenCode isn't running`, `can't reach OpenCode`, `OpenCode answered`
and the status code, or `can't save the context`.

### Adding paths to the prompt

`@` adds the paths to the prompt in the agent's pane, each as `@<path>` with a space on
either side. It submits nothing, and the keys stay in the tree. A path is relative to the
session's directory, or absolute when it is outside that directory or no session is open.
One that contains whitespace is quoted, as `@"a b.txt"`.

It needs Rex and a companion opened from the agent's pane. When adding fails, the footer
says why: `no agent pane attached`, `@ needs Rex`, `name isn't safe to send` or
`Rex couldn't send it`. A name is unsafe when it holds a control character or a double
quote, or isn't UTF-8, and one such path keeps every marked path from being added.
OpenCode shows a path longer than about 150 characters as `[Pasted ~1 lines]`.

## A file's peek and page

A file opens the way a folder does, a step at a time. `l` unfolds a peek under its row,
`l` again gives the file the whole pane, and a third `l` [the whole window](#the-look).
`h` goes back a step each time. A symlink opens the same way.

`<Space>` goes straight to the whole window, as does a click on the `⤢` at the end of a
page's header, or of a peek's last row when that names no keys. That is a different sign
in a Nerd Font, and `<>` with [`theme.glyphs`](config.md#config-keys) set to `text`. It
shows only where the window has more room than the pane, as [the look](#the-look) says. A
peek and a page [name these keys](#the-keys-on-screen) themselves, and call the whole
window `fullscreen`.

### The peek

The peek takes a third of the tree's height, 4 to 12 rows, and fewer when it has less to
show. It lies on the terminal's own background, and a line down its left side joins it to
the file's row. The cursor passes over it. Its rows are, from the top:

- The calls the agent made on the file, oldest first, each as its badge and how long ago.
  The oldest leave when the pane is narrow, and the whole row in a pane of few rows. When
  the last call was denied or failed, the next row says why in red, as in
  `Permission denied: edit`.
- The lines around a change, starting with the first, or the start of a file with no
  changes. A long line is cut. An empty file says `empty file`, and one that isn't text
  says so with its size, as in `binary · 10 KB`.
- Where that is, as in `line 41 · 1 of 2 changes`, or how many lines follow.
- The keys for this file: `↵ page`, `space fullscreen` where the window has the room, and
  `h close`. A peek under 6 rows leaves them out, and so does
  [`footer.key_hint`](config.md#config-keys) set to `false`. The row above then ends with
  the `↵` and the `⤢`.

One peek is open at a time, so opening another closes the first. `]c` and `[c` step it
through the file's changes. `P` keeps one open under the cursor as it moves, and `P` again
stops that. When the agent edits its file again, the kept peek goes to the new change, but
not while you are using the tree, so it never jumps as you read. Once you press a key,
click or turn the wheel, it stays on its change until you press `f` or leave the pane.

### The page

The page covers everything but the footer and, while it's open, [the feed](#the-feed). Its
header takes the place of the project's: the file's name, the lines added and deleted, and
the file's place among those `w` visits. Its folder and the calls on it come next. A pane
of 16 rows or fewer shows only the header.

- The Move keys move the page's cursor and scroll it, and `j` and `k` take a wrapped line
  as one. The footer gives the line it is on, as in `line 8`, and `e` edits the file
  there.
- `42gg` and `42G` go to line 42 of the file, or in a diff without that line to the
  nearest one it shows. A folder's diff goes by the file the cursor is in.
- `]c` and `[c` go to the next and previous change, then on to the next and previous
  changed file.
- `w` and `b` go to the next and previous changed file. The page's last row names the next
  one, and a click on it goes there.
- The page on screen stays until the next one is ready. When that takes over 200 ms, the
  next one's header shows over `loading…`.
- `l`, `<Space>` or a click on the `⤢` shows the file across the window.
- `h`, `<Esc>`, `q` or `<Tab>` goes back to the tree, which has kept its scroll, or to the
  peek the page came from. A changed file's peek then shows its diff, at the change
  nearest the line you were on.
- `m`, `?`, `g/`, `gr`, `zi` and `go` open over the page, and closing one leaves you on
  the same line. `/` searches the names in the tree, not the page's text, and `<Esc>` from
  it returns to the page.
- `A`, or a click on [the corner's](#the-corner) icon, opens the feed below the page,
  which keeps its line. `<C-w>j` moves the keys to the feed, and again back to the page.
  `<Space>` on a line there opens [the call's page](#a-calls-page), and going back from
  that shows the file's page again.

From 100 columns the page sits in a frame beside the tree, or below it when
[`preview.position`](config.md#config-keys) is `"below"`. The frame's title says what the
header of a page over the pane does, then `diff since main` when the page shows one, or
only `diff` when there is no branch to compare with. `<Tab>` hands the keys to the tree
and leaves the page there, where it shows the file under the cursor. `<Tab>` or `<CR>`
goes back in, and so does a click on the page. `<Esc>` closes the page, from the tree too,
and `h` does from the page.

`<CR>` on a folder opens and closes it; `d` on a folder opens the page of its whole diff.
A page beside the tree shows that diff too when the cursor is on a folder. A folder
without changes says so, as in `unchanged since main`, and one git ignores says
`ignored by git`.

A PNG or a JPEG shows as a picture in the page, scaled down to fit. One over 50 MiB or 50
megapixels isn't drawn, and the page says so.

### The diff and the file

A file that the branch changed, or the agent did, opens on its diff, and any other file on
its own lines. `d` switches the one on screen, and a page stays on its line. The next file
the cursor lands on picks its own view again.

With neither a peek nor a page open, `d` opens the page of the diff.

The diff compares the file as it is now with the commit the branch started from, which the
companion picks as [the review does](#what-the-review-compares). So it holds what the
agent has committed on the branch, what nobody has committed yet, and files git doesn't
track. On a folder it holds every changed file inside. When there is no such commit, the
diff is what changed since the last commit.

A file in another work tree under the root, such as a linked worktree, a submodule or a
nested repo, is compared with the start of that work tree's own branch. The frame names
the branch it compares with.

The counts on the tree's rows are of uncommitted lines only, so a file with commits on the
branch can show fewer there than over its diff.

The companion draws the diff itself, and doesn't use a pager your git config names, such
as delta:

- Added and deleted lines lie on a green and a red ground, which the cursor's band keeps.
  Where the terminal doesn't report its colours, the lines' text is green and red instead.
- A grey line above each group of changes says where it is, as in
  `line 48 · impl Sessions`. The second part is the function or type around it, when git
  finds one, without words such as `pub` and `async`.
- On a page of 60 columns or more, each line has its number beside it, except a deleted
  one, which has no line in the file now. The grey line then gives only the function or
  type.

When nothing in the file is uncommitted, and the last thing the agent did to change it was
to commit or push it, the page says when above the diff, as in `committed 2m ago`.

A page wraps a long line at a space, or beside its punctuation when no space fits, and
starts the rest two columns further in. In a peek, and on a page narrower than 60 columns,
each level of indentation takes two columns, however many the file uses, and a group of
changes leaves out the indentation that all its lines share. The file itself doesn't
change.

A folder's diff lists its changed files in path order. Set
[`preview.diff_groups`](config.md#config-keys) to `"kind"` to put tests, builds and
generated files last. The page shows the first 1 MiB of a diff, so with `"kind"` a longer
one loses those files first. Names match exactly, so `Tests` doesn't count. The files that
go last are:

- Any file under a folder named `test`, `tests`, `__tests__`, `__snapshots__`, `dist`,
  `build` or `out`, at any depth in the repo.
- Files ending in `.lock` or `.snap`.
- `package-lock.json`, `npm-shrinkwrap.json`, `pnpm-lock.yaml`, `bun.lockb` and `go.sum`.
- Files with `.min.`, `.test.` or `_test.` in their name, such as `app.min.js`,
  `app.test.ts` and `store_test.go`.

## The keys on screen

The companion names the most useful keys where they work, each with what it does there:

- **Above the footer**, for whatever has the keys: the row under the cursor, the page or
  the feed. On a file in Rex, for example, `l peek  ↵ page  e edit  space fullscreen`.
  With a page beside the tree, `fullscreen` is there from both, while the window has the
  room.
- **On a peek's last row**, for its file, even while the feed or another row has the keys.
  A click on one first gives the keys to the peek's file. When the peek is too short for
  them, the row above the footer names `page`, `edit` and `fullscreen`.
- **Under a look**, at the right. With the keys on the file: `comment`, `edit`,
  `next change`, `next file`, `whole file` or `diff`, and `back`. With them in the tree:
  `edit`, `review`, `whole file` or `diff`, and `back`. While the agent waits for you,
  `answer` joins them.
- **In a [review](#the-review)**, under the diff, or above the footer in a narrow pane:
  `comment`, `submit` once a comment is saved, `edit`, `back`, `next change`, `next file`,
  `suggest code`, `viewed` and `select`. With the keys on the list, `go in` comes first,
  then `edit` and `back`. While you select lines or stand on a comment, the keys for that.
  With a comment saved, a pane of 34 columns has no room for `back`. The `‹` at its top
  goes to the list, which names it.

In Rex, `edit` is there wherever the keys are on a file, and
[opens it in your editor](#opening-a-file-elsewhere). It isn't named for a folder, a file
that is gone, or a comment in a review, where `edit` means the comment.

`comment` on a page, and `review` in the tree, open the review, and show only for a file
with changes.

A click on one runs it. They follow your [`[keymap]`](config.md#remapping-keys).

A key that would do nothing isn't named, such as `w` when the agent changed no other file.
A page names `]c next change` only while a change starts below its cursor, and a peek only
while the file has a change after the one it shows. After that, `]c` goes to the next
file, as `w` does. While a list, a menu or the `/` prompt has the keys, the row above the
footer is blank, but for `edit` on a hit of a [content search](#content-search).

A narrow pane shortens the words, as in `space full`, then leaves out the least useful
keys. Under a look, the key that goes back always stays. A pane under 16 rows has no row
above the footer. In Rex on an iPhone or an iPad, the words stand alone as buttons,
because there is no key to press.

With [`footer.key_hint`](config.md#config-keys) set to `false`, the row above the footer
and a peek's keys go, and so do the `?` in the footer and the key of the switch under the
header. The keys under a look stay, because they say how to leave it.

## The look

The look, which the screen calls `fullscreen`, gives a file the whole Rex window, because
a line of code doesn't fit in a narrow pane. The tree keeps its width, its side and its
scroll, and the file fills the rest. The tree goes on following the agent there.

There are two ways in:

- `l` on the file's page, or a click on the `⤢` of its page or its peek. The page has the
  keys, on the line you were on, and `h` goes back to what you came from.
- `<Space>`, or a click on the word `fullscreen`, from anywhere. In the tree the keys stay
  there, so moving the cursor changes the file you see. `l` or `<CR>` moves them to the
  page, and `h` moves them back to the tree. On a page, `<Space>` does what `l` does.

Either way, `<Tab>` moves the keys between the page and the tree.

Going back always puts the panes back as they were. A pane you had zoomed yourself stays
zoomed. These end the look:

- `<Space>`, `<Esc>`, `q` or a click on the `⤡` in the frame's title.
- `h` on the page, when you came in from the file's page or by a click on a peek's `⤢`.
- `ga`, which goes to the agent's pane.
- `P`, which then keeps a peek open or stops.
- Something deleting the file you are looking at.
- Anything that makes the pane narrow again, such as zooming out in Rex.

The line under the file says what the agent in the covered pane is doing, or what it needs
from you, and names [the most useful keys](#the-keys-on-screen).

There is no `⤢`, `l` does nothing on a page, and `<Space>` opens the file's page in the
pane instead, when:

- The companion isn't running in Rex, or its pane floats.
- The pane is the only one in its window.
- The window would leave the file fewer than 60 columns.

In a pane you zoomed yourself there is no `⤢` either, and `<Space>` shows the file beside
the tree.

## The review

The review shows everything the branch changed as one diff, beside a list of the files.
You go through it a line at a time, comment on what you read, and hand all the comments to
the agent at once.

- `r` opens the review on the file under the tree's cursor, or on the line you are on in
  its page. It opens where you left it instead when that file has no changes, or when you
  haven't moved since you last opened it from there. When the diff doesn't show that line,
  the review goes to the nearest one it shows.
- `c` on a file with changes, in the tree or on its page, opens the review with
  [a box for a comment](#comments) on the same line. You can start typing at once. When
  the diff doesn't show that line, the box is for a comment on the whole file, and the
  footer says `line not in the diff`. On anything without changes, `c` opens nothing, and
  the footer says `no changed file here`. When the file turns out to have no changes once
  the review has read them, what you typed is kept in a box on the whole file.
- `r` or `q` goes back to the tree, or to the file's page.

In Rex, the review takes the whole window wherever [the look](#the-look) can. `<Space>`
gives the window back and keeps the review in the pane, or takes the window again. In the
pane, the list and the diff show side by side from 100 columns. A narrower pane shows one
at a time: the diff when you open the review on a changed file, the part you left when it
opens where you left it, and otherwise the list. `l` goes to the diff, and `h` to the
list.

[Reference](reference.md#review) lists the keys.

### What the review compares

The review compares your files as they are now with the commit the branch started from. So
it shows the branch's commits, what you haven't committed, and new files that git doesn't
track yet. A file that git ignores doesn't show.

The branch it compares with is the first of these that there is:

1. The branch you created this one from, when that isn't the default branch. Git remembers
   that only in the clone where you created the branch. It no longer counts once that
   branch has merged and you have rebased yours onto a default branch with newer commits.
2. The default branch: the one `origin` names, else `main`, `master` or `trunk`. When the
   default branch is the one you are on, the review compares with `origin`'s copy of it.

With neither, the review shows what changed since the last commit.

The row above the list names the branch, as in `since main`. When your copy of that branch
is behind `origin`'s, the review goes by `origin`'s.

The review reads the changes again each time it opens, and as files change while it is
open. The cursor, the selection and the comments stay on their lines. When a later read
fails, the review keeps the changes it has and the footer says `can't read the changes`.

### The review's list

The list groups the files under `Code`, `Tests`, `Docs`, `Config` and `Generated`, and the
diff shows them in the same order. A file goes in the first of these that its name or
folder fits:

1. `Generated`: lockfiles, snapshots, minified files, and what is under `dist/`, `build/`
   or `out/`.
2. `Tests`: names such as `app.test.ts` and `test_app.py`, and what is under `tests/` or a
   similar folder.
3. `Docs`: Markdown, READMEs and changelogs.
4. `Config`: TOML, YAML and JSON files, names that start with a dot, and most of
   `.github/`.
5. `Code`: everything else.

`Generated` starts closed, and so do its files in the diff. Your comments have a group of
their own, `Comments`, above the files.

- Moving the list's cursor takes the diff to that file or comment.
- `h` goes to the group's name, and `h` again closes the group.
- A file's row ends with its number of comments, then the lines the branch added and
  removed, or `deleted`, `moved` or `new`. A check before the name says that you marked it
  viewed.

`x` marks the file viewed. The file closes, and the cursor goes to the next one you
haven't viewed. `x` on a viewed file takes the mark off. When a file you viewed changes
again, it no longer counts as viewed, and says `updated` in the list. It opens again too,
unless it is in `Generated` or you closed it yourself.

### The review's diff

The files follow one another, each under its name and drawn like
[a page's diff](#the-diff-and-the-file). The cursor is always on a whole line, and `j` and
`k` go from one file into the next.

- `v`, `V`, `J` or `K` starts selecting lines. A selection stays within one file.
- `42G` goes to line 42 of the file the cursor is in, or to the nearest line the diff
  shows.
- `/` searches the lines, the files' paths and the comments. It doesn't search the lines
  of a closed file. `n` and `N` start again at the other end. `<C-r>` switches to a regex,
  as in [name search](#name-search). `<Esc>` in the prompt goes back to where you were.
- `y` copies the place, as in `src/app.rs:L4-L9`.

### Comments

`c` opens a box under the line, or under the last of the selected lines. On a comment, or
on exactly the lines one is about, it opens that comment, and its file if that is closed.
`C` comments on the file as a whole.

- **Types.** A comment is `Feedback`, an `Issue`, a `Question` or a `Nit`, and the agent
  reads which. It starts as `Feedback`. `<Tab>` in the box goes to the next type and
  `<S-Tab>` to the previous one, or click the type. In suggested code `<Tab>` indents, so
  only `<S-Tab>` and a click change the type there. A box too narrow for all four shows
  the one the comment has, and a click on that goes to the next.
- **Suggested code.** `<C-g>` in the box adds the lines the comment is about, for you to
  change into what they should be. `s` on a line or a selection opens the box with them.
  - The code stands below your words, under `suggests`. The arrow keys go from one to the
    other, and so does a click. `<C-g>` also goes to the code when there is some already.
  - `<Tab>` indents with a tab when a line being replaced starts with one, and otherwise
    with spaces.
  - Code you leave empty suggests one blank line. `<BS>` in it suggests deleting the
    lines, and the row above then says `suggests no lines here`. `<BS>` once more takes
    the suggestion away.
  - A suggestion that changes nothing is left out.
  - Some places have no lines to replace: a file's name, lines the branch removed, and a
    selection in which the diff leaves out lines. `s` there says `no lines to replace`,
    and the box doesn't offer `suggest code`.
- **Saved or a draft.** `<C-s>` saves the comment. `<Esc>` closes the box and keeps the
  comment as a draft, which isn't handed over. A click on another line, leaving the review
  and closing the companion also keep what you typed as a draft.
- **Changed or empty.** A saved comment that you change and leave with `<Esc>` is a draft
  again. It stays saved when you change nothing. A comment left with neither words nor a
  suggestion is deleted.
- **Lines that move.** A comment stays on its lines as the file changes. When those lines
  are gone, it stays close to where they were and says `these lines have changed`. In the
  list, a saved one's row says `outdated`.
- **Files that change back.** A file with comments stays in the diff when nothing in it
  differs any more, and says `no longer changed`. The list then shows only its comments.
- **Deleted by mistake.** `u` brings back what you deleted or handed over last. Press it
  again to go further back, up to ten times.

Comments and viewed marks are still there after you close the companion. Each branch has
its own in each folder it is checked out in, in [a file](reference.md#files) that only you
can read. When two companions review one branch, that file keeps what was changed last.

### Handing the comments over

`S` pastes every saved comment into the agent's prompt, takes them out of the review,
closes it and goes to the agent's pane. It doesn't press Enter, so you can still add to
the prompt. Drafts stay in the review, for when you open it again.

The agent gets one block for each comment, by file and line, with the comment's type:

````text
`src/app.rs:L52`
Nit: This name says how, not what.

`src/session.rs:L17-L19`
Issue: This panics when the load fails.
```suggestion
    let session = self.load(id)?;
```
````

- A path is relative to the session's directory, or absolute when it is outside that
  directory or no session is open.
- A comment on a whole file has only its path.
- A comment on lines that the file no longer has quotes them, after
  `on lines that have changed since:`, or `on lines removed before it:` when the branch
  removed them.
- A suggestion to delete lines says `Delete these lines.`
- [`review.header`](config.md#config-keys) and `review.footer` put your own text above and
  below the comments.
- `Y` copies the same text to the clipboard, and leaves the comments in the review.

When `S` hands nothing over, the comments stay and the footer says why:

- `no comments to submit` or `only drafts, none saved`: no comment is saved.
- `answer the agent first`: the agent waits for your answer, which the paste could give by
  accident. The companion sees that only while the review takes the whole window.
- `no agent pane attached`: the companion wasn't opened from an agent's pane, as when you
  start it yourself.
- `submitting needs Rex`: it was given an agent's pane, but isn't running in Rex.
- `Rex couldn't send it`: Rex refused or failed.

## Opening a file elsewhere

- `e` opens the file the keys are on in [your editor](config.md#config-keys), in a pane
  that floats over the Rex window:
  - **In the tree:** the cursor's file, at the change its peek shows.
  - **On a page:** its file, at the cursor's line.
  - **In the feed, or on a call's page:** the first file the call names, or the one it
    moved a file to. On the page, it opens at the cursor's line in the diff.
  - **On a hit of a [content search](#content-search):** the hit's file, at its line. The
    hits stay open.
  - **In a review:** the cursor's file, at its line. On a comment, that is the first line
    the comment is about, and a comment on the whole file has none.

  On a folder, it opens the folder. On a file that is gone, it opens nothing, and the
  footer says `this file is gone`. Outside Rex, or when Rex can't open the pane or takes
  over 5 seconds, the footer says `Rex couldn't open it`.

- `t` opens a shell in a Rex split below the companion, in the folder under the cursor, or
  in the folder that holds the file or link there. Outside Rex it does nothing and logs
  why.

- `gx` opens the file or folder with the system's default app, through `open` on macOS and
  `xdg-open` on Linux.

- `gq` shows it in Quick Look, on macOS only.

- `ga` goes to the pane the companion was opened from. With none, or outside Rex, the
  footer says so.

- `q` leaves the companion and goes to that pane too. On a page, in the feed, during
  [the look](#the-look) and in [a review](#the-review) it only goes back.

## Name search

`/` opens a prompt in the footer. Typing searches every file and folder name under the
root, folders you haven't opened included, and underlines what matches on screen on a
lighter patch. The cursor goes to the first match at or below where it was when you
pressed `/`, opening the folders above it. A query with no capital letter ignores case. In
a regex, a letter after a backslash, as in `\S`, doesn't count as a capital.

In the prompt:

- `<C-r>` switches between literal text and a regex.
- `<C-f>` limits the search to the folder the cursor was in when you pressed `/`, or lifts
  the limit.
- `<BS>` deletes a character, and on an empty query closes the prompt.
- `<CR>` keeps the search and the cursor on its match. The footer's left end then shows
  the search and how many names match, as in `/ses 4`, until `<Esc>` in the tree ends it.
- `<Esc>` or `<C-c>` clears the search and puts the cursor, the scroll and the folders
  back as they were. When you pressed `/` on a page, it returns to that page.

The right end of the line shows both options, then how many names match. While you type, a
grey `.*` stands for the regex and a grey folder for the folder limit. An option that is
on shows as `regex` or `in src/`, in colour. Click either to turn it on or off. In a
narrow pane the grey ones go first, and the count stays longest. A click on a row or a
feed line, or a drag, keeps the search and does what it always does.

`n` and `N` go to the next and previous match below or above the cursor, opening the
folders on the way and going round at the ends. They move the tree's cursor even while a
page is open, and the page follows it.

Some names never match:

- Names the tree hides, as dotfiles or through [`tree.ignore`](config.md#config-keys), and
  anything inside a hidden folder.
- Names in `.git`, `node_modules`, `target` and the folders `.gitignore` names, until you
  open the folder. Every matching name with a row in the tree counts, an ignored file's
  too.
- A file the tree can't show, such as one created after its folder was opened. `n` skips
  it, and it drops out of the count.

## Content search

`g/` opens a query line under the header. The tree stays on screen below it until a search
finds something, then the hits cover it, under the name of each file. The files the agent
changed this session come first, then the rest in the tree's order. A hit shows its line
number and the line, with what matched underlined. When the match is too far right to fit,
the line starts later, after a `…`. The query line's right end shows the same two options
as [the `/` prompt](#name-search), then the count, such as `7 in 3 files`.

The keys start in the query line. There:

- Typing edits the query, and only checks it, so an invalid regex shows at once. It
  doesn't filter the hits of an earlier search. `q` and `?` are text here, and case works
  as it does in `/`.
- `<C-r>` switches between literal text and a regex.
- `<C-f>` limits the search to the folder under the tree's cursor, or lifts the limit.
- `<CR>` runs the search and moves the keys to its hits. On an invalid regex it does
  nothing, and on an empty query it closes the palette.
- `<BS>` deletes a character, and on an empty query closes the palette. Deleting the last
  one also drops the hits, so the tree shows again.
- `<Esc>` or `<C-c>` clears the query and any hits, and turns the regex and the folder
  limit off. On an empty query it closes the palette.

As soon as a search starts, its hits have the keys, even while more arrive. A file that
arrives late takes its place in the order, and the cursor stays on its hit:

- The Move keys move between hits, passing over the file names. `<Down>` and `<Up>`, or
  `<C-n>` and `<C-p>`, also move a row, unless you bind them to an action.
- `<CR>` closes the palette, reveals the hit's file in the tree and opens its page at the
  line, so `e` then edits the file there. On a hit the tree can't show, such as a file
  deleted since the search, the palette stays open and the cursor stays where it is,
  though the folders above the file may open. When the tree
  [hides the file by its name](config.md#config-keys), the footer says
  `hidden by its name`.
- `e` opens the hit's file in your editor at the line, and keeps the hits.
- `/` returns to the query line, keeping the query and the hits.
- `g/` starts over with an empty query.
- `?`, `q`, `<C-c>`, `<C-x>d` or `<Esc>` closes the palette. After typed keys or a count,
  `<Esc>` only cancels them.
- Every other key does nothing.

The search runs the first of these tools that is installed:

- `rg`, which honours `.gitignore` and searches hidden files. A regex uses Rust's syntax.
- `git grep`, inside a git repository, which searches tracked and untracked files but not
  ignored ones. A regex is an extended regex.
- `grep`, which searches every file. A regex is an extended regex.

The palette checks a regex as Rust syntax. Under `git grep` and `grep`, escapes such as
`\d` are not supported. Each tool skips binary files and never enters `.git`,
`node_modules` or `target`. The query is always passed as a pattern, never run by a shell
or read as a flag. The palette keeps the first 200 hits and says so when there were more.
`rg` and `git grep` search by path, so the same search keeps the same hits.

## The jump picker

The jump picker is a palette over everything between the header and the footer: a filter
line, then one row per place to jump to. A row shows the place's name, then the folder it
is in, which loses its start when the pane is narrow. Three keys open it:

- `zi` lists up to 10 [recent folders](#recent-folders), with `~` for your home folder.
- `go` lists the files the agent's edits wrote
  [outside the project](#edits-outside-the-project), newest first, in their absolute
  folders with symlinks resolved.
- `gr` lists the lines the agent named in its replies as `file:line`, such as
  `src/main.rs:12`. The newest reply comes first, and each reply keeps its own order.
  [Lines named in replies](#lines-named-in-replies) says which ones it leaves out.

A key with nothing to list opens no picker, and the footer says `no recent folders`,
`no edits outside` or `no lines mentioned yet`. `zi` first ranks the folders, and what you
type meanwhile goes into the filter line.

The filter line always has the keys:

- Type to keep only the rows whose path contains what you typed, which is underlined.
  Every letter is text, `j`, `k` and `q` included. The filter ignores case unless you type
  a capital letter, and each change puts the cursor back on the first match.
- `<Down>` and `<Up>`, or `<C-n>` and `<C-p>`, move the cursor a row. A Move action's
  single key works too when it types no character, such as `<C-d>`.
- `<CR>` closes the picker and goes to the row under the cursor:
  - Under `zi`, it roots the tree at the folder.
  - Under `go`, it roots the tree at the file's folder, with the tree's cursor on the
    file. When the tree hides the file by its name, the cursor goes to the first row and
    the footer says why.
  - Under `gr`, it puts the tree's cursor on the file and opens its page at the line. For
    a file outside the tree's root, it first roots the tree at the file's folder, and the
    tree [stops following the agent](#following-the-agents-directory). When the file has
    since been deleted, `<CR>` under the root leaves the cursor where it is, though the
    folders above the file may open. Outside the root, it still roots the tree at the
    folder. When the tree hides the file by its name, the footer says so and no page
    opens. Under the root, the cursor stays where it is. Outside the root, the tree still
    roots at the folder, with the cursor on the first row.
- `<BS>` deletes a character, and on an empty filter closes the picker.
- `<Esc>` or `<C-c>` clears the filter. On an empty filter it closes the picker without
  jumping.

Every other key does nothing.

### Recent folders

When zoxide is installed, it ranks the folders. Otherwise, or when zoxide lists none, the
companion ranks its root history, most recent first. The history holds the root the
companion started at and each folder picked in the picker, and `-` doesn't add to it. The
list leaves out the root shown now.

A jump clears a name search, whose matches belong to the old root. It moves only the tree,
never the agent, and switching sessions resets the root to that session's folder.

### Lines named in replies

`gr` lists the newest 200 lines the shown session's replies named, each once. A row shows
the file's name and line, then its folder from the tree's root, or its absolute folder
when it is outside the root.

- A relative path starts from the session's directory. In Claude Code it starts from the
  agent's current directory, then the project's.
- Of `src/main.rs:12:5` and `src/main.rs:12-20`, it lists line 12.
- It leaves out a file that didn't exist when the companion or the Claude Code plugin read
  the reply, a folder, a path with a space in it, and a subagent's replies.
- It looks for at most 100 paths per reply, so a very long reply can lose its last ones.
- With OpenCode, it covers the whole of each turn, and the session's earlier replies when
  the companion opens later. In a session with more than 2,000 tool calls, the oldest
  replies can be missing.
- With Claude Code, it covers only the final message of each turn, not what the agent
  wrote between tool calls. A turn you interrupt adds nothing.

## The feed

The feed is the list of the agent's recent activity below the tree. It starts closed: `A`
or a click on the icon in [the footer's corner](#the-corner) opens and closes it, and
[`feed.shown`](config.md#config-keys) starts it open. It takes a third of the rows it
shares with the tree, 12 at most, until you resize it with `<C-w>+` and `<C-w>-`, which
always leave the tree and the feed a row each. It holds the newest 500 calls, the newest
at the bottom.

Each line is one call. From left to right it shows:

- **What happened**, as a glyph: a commit, a push, a failure or a denial. Any other call
  shows [the sign of its tool](reference.md#the-tools), or, when the tool has none, an
  edit, a new file, a deletion, a read, a search or a command.
- **What it happened to**: the file's name, the command, a commit's subject, or the name
  of a tool the companion doesn't know. A command is its program and arguments as the
  agent wrote them, without the variables set before it, the program's folder, or anything
  from its first redirect on. A long name or command loses its middle, a subject its end.
  `+2` after a name means the call named two more files.
- **What went wrong**, in red, such as `exit 101` or `denied`. When nothing did, the
  file's folder, cut from the left to fit, or on a subagent's first line on screen, the
  subagent's type. In OpenCode, a command shows its exit code only when it reads, searches
  or edits files, because OpenCode reports every finished command as a success. An exit
  code of 1 from `grep`, `rg`, `diff` or `cmp` doesn't count there, because it can mean
  that nothing matched or that the files differ.
- **When it started**, such as `16m` ago, or `<1m` for under a minute. While it runs, how
  long it has run so far, in the working colour.

While a subagent's line is on screen, a rail to the left of the lines joins the calls of
each subagent. A pane under 42 columns has room for one rail, and one under 62 for two, so
subagents working at the same time share the last one.

The rule above the lines is bare until it has something to say: which subagents are at
work, how many edits `O` hides, and, once you scroll to the oldest line,
`older activity not loaded` when the session made more calls than the feed holds or the
companion didn't load them all. With one subagent at work the rule gives its type, such as
`general-purpose`, and that subagent's lines all show their folders. With more, it counts
them, as in `3 subagents`.

`<C-w>j` moves the keys to the feed, opening it first when it is closed. While it holds
them:

- The Move keys move its cursor.
- `<Space>` or `<CR>` opens [the call's page](#a-calls-page). Outside the feed, `<Space>`
  opens [the look](#the-look).
- `e` opens the call's file [in your editor](#opening-a-file-elsewhere).
- `O` hides the lines of edits that name only files outside the project, or shows them
  again.
- `l` reveals the line's first file or folder in the tree. When the tree
  [hides it by its name](config.md#config-keys), the footer says so instead.
- `h`, `<Esc>`, `<Tab>`, `<C-w>w`, `<C-w>j`, `q`, `<C-c>` or `<C-x>d` hands the keys back
  to the tree or the page above, rather than quitting.

Every other key works as usual. From the tree, `<Tab>` moves the keys to an open feed too.

An outside edit is an edit to a file [outside the project](#edits-outside-the-project).
Its line shows a glyph before the name, whether the edit succeeded, failed, was denied or
still runs. The glyph depends on [`theme.glyphs`](config.md#config-keys): a Nerd Font's
external-link icon with `nerd`, `↗` with `plain`, or `!` with `text`. `auto` picks `nerd`
or `text`. A shell command's line never shows it.

While `O` hides lines, the rule above the feed counts them, such as
`2 outside edits hidden`. An edit that also names a file in the project stays on screen.
The hiding applies to every session until you press `O` again or quit the companion.

[`activity.kinds`](config.md#activity-kinds) picks which kinds of call the feed lists. The
rule's count of outside edits leaves out calls of an unlisted kind.

### A call's page

`<Space>` or `<CR>` on a line opens the page of its call, laid out as
[a file's](#the-page). Its first row names the call as its line in the feed does, after
what it is doing while it runs, as in `editing session.rs`. The rows below give:

- How it ended, with the reason when it was denied or failed. A failed shell command gives
  its exit code, without what it printed.
- Its commands, its first four paths and its commit.
- When it started, in your system's time zone, and how long it took. That is missing when
  the companion didn't see the call start or end.
- The agent that made it, and its tool.

A value too long for its row goes on in the next one. It breaks at a space, or beside its
punctuation when no space fits, so a path breaks after a `/`.

The current git diff of the call's first file or folder, or of the one it moved a file to,
comes under `changes since main`. That names
[the branch yours started from](#what-the-review-compares), or says `the last commit` when
there is none. The diff holds every change to that path since the branch started, not only
what the call changed. A path without one says `unchanged since main`. A diff that takes
over 200 ms says `loading…` until it is there. When the call was denied, or named no file,
or only the tree's root or a folder above it, there is no diff. `outside the tree` means
the path isn't under the tree's root, or is behind a symlinked folder.

The cursor shows only on the diff. `j` scrolls the call's rows until the diff is in view,
then puts the cursor on it, `]c` and `[c` go between the changes, and `42G` goes to line
42 of the diff's file. The feed stays below the page, and a click on another of its lines
shows that call instead. `h`, `<Esc>`, `q`, `<Space>` or `<C-w>j` goes back to the feed,
and `l` to the file in the tree. Hiding or leaving the feed closes the page, and so does
switching sessions. `P` and `d` close it too, then do what they always do.

### Edits outside the project

The project is the git worktree that holds the session's directory, or that directory
itself when it isn't in a git repository. When the agent moves to another worktree of the
same repository, that worktree joins the project, and earlier edits there stop counting as
outside. The project stays the same when you root the tree elsewhere, and when the agent
moves to another repository.

The footer shows "N outside" once the agent's edit tools, such as edit and write, have
written files outside the project: N is how many files, a subagent's included. An edit
that failed, was denied or still runs doesn't count, and neither does a file a shell
command wrote. The agent's own files outside the project, such as Claude Code's plans and
memory, do count.

The first write that counts also shows "wrote outside the tree" in the footer until your
next key press, click or wheel turn. Each session shows it once while the companion runs,
even when the write happened before the companion opened.

`go` lists the files in [the jump picker](#the-jump-picker), and `O` in
[the feed](#the-feed) hides the edits.

## The keys sheet

`?` opens the keys sheet over everything between the header and the footer. It lists every
key action in groups, the ones you need most first. In [a review](#the-review), it lists
the review's keys instead. Keys that belong together share a row, such as `j k` for down
and up. The sheet writes `<C-d>` as `^d`, `<Space>` as `space` and `<CR>` as `↵`.

The top row is the version of the companion that is running: `0.1.0` when it was built
from that release's own commit, or `0.1.0-4f2a91c` when it was built from another, which
ends with the start of the commit's id. Click the row, or press `k` and then `<CR>`, to
open the commit on GitHub. In Rex the page opens on the device you are using. A commit you
haven't pushed has no page. The row is grey, and opens nothing, when the build couldn't
tell its commit, as when it was built from a copy of the source without git's data.

After an upgrade, a companion that was already open still runs the version it started
with. `agent-filetree --version` prints the version that is installed.

Press a key on the sheet to close it and do what the key does, count included. A few keys
work on the sheet itself:

- The Move keys `j`, `k`, `gg`, `G`, `<C-d>`, `<C-u>`, `<C-e>` and `<C-y>` move the cursor
  over the rows and scroll. So do `<Down>` and `<Up>`, or `<C-n>` and `<C-p>`, unless you
  bind them to an action.
- `/` starts typing in the filter line.
- `<CR>` runs the first key of the row under the cursor. It takes no count: it always
  drops any digits or keys typed before it.
- `?`, `q`, `<C-c>`, `<C-x>d` or `<Esc>` closes the sheet. After typed keys or a count,
  `<Esc>` only cancels them.

A click on a key runs that key, and a click elsewhere on a row runs its first. The wheel
scrolls the sheet.

In the filter line:

- Type to find an action by its keys, what it does or its name in the config file. Each
  action then has a row of its own with all its keys. `q` and `?` are text here too. The
  filter ignores case unless you type a capital letter.
- `<Down>` and `<Up>`, or `<C-n>` and `<C-p>`, move the cursor a row. A Move action's
  single key works too when it types no character, such as `<C-d>`.
- `<CR>` runs the action under the cursor. Each change to the filter puts the cursor back
  on the first match.
- `<BS>` deletes a character. On an empty filter, it returns to the list.
- `<Esc>` or `<C-c>` clears the filter and returns to the list. Press `<Esc>` again to
  close the sheet.

Running `quit` from its row quits, even where `q` only leaves the feed. In a review it
leaves the review, as `q` does. An action you unbound shows `unbound` in place of its
keys, and still runs.

A row that is grey throughout can't run now, so `<CR>` and a click do nothing on it:

- `<C-r>` and `<C-f>` work only while you type a `/` or `g/` query.
- The feed's `<Space>`, which opens a call's page, and `O`, which hides outside edits, run
  only when you open the sheet while the feed holds the keys.

## The mouse

[Reference](reference.md#the-mouse) lists what each click, drag and turn of the wheel
does.

- On a page beside the tree, a click only moves the keys: one on the page gives it them,
  and one on the tree takes them back.
- A double-click on a folder's name counts as one click.
- While another pane has the focus, a click in Rex focuses the companion and does what it
  would do there already, as soon as you press. It counts as a plain click, even with Ctrl
  or Shift held. Rex tells the companion only that it gained the focus, so the companion
  works out whether you clicked:
  - On the Mac it runs on, it asks macOS whether you just pressed the button.
  - From another machine, it takes a focus within 10 seconds of the pointer moving over
    the pane for a click, even when a key gave it. A click only focuses the pane once the
    pointer has rested for longer, or when it hasn't moved since the pane lost the focus.
  - In Rex's iPhone and iPad app, it never takes a focus for a click, because that app
    sends the click itself.
- A peek's last row turns bold under the pointer, to say a click opens the page. The line
  above the feed brightens, to say it can be dragged.
- Over a peek, the wheel scrolls the tree. In the tree the cursor stays on its row, even
  off screen, and the next key that moves it scrolls back to it. A feed you scrolled back
  stays there as new calls arrive, until you scroll to its newest line again or close it.
- What you press stays lit until you let go.

What the pointer rests on has a faint background, and on the cursor's brighter band while
you press it. A dimmed name, such as an ignored file's, brightens, and a control is bold.
It stays lit until the pointer moves, you press a key, you swipe or the pane loses the
focus.

The first and the last column of the pane stay free of text. A row's background runs three
quarters of a column into each, so it never ends right at a letter, and all the way in
with [`theme.glyphs`](config.md#config-keys) set to `text`, or when the terminal doesn't
report its colours. A click there counts as one on the row beside it.

In a terminal that shows pictures through the Kitty graphics protocol, as Rex does, the
corners of these backgrounds are slightly round. Marked rows that touch are one shape, and
so are a row and the menu or the peek it opened. The menu's marked item is round too.

In such a terminal, each background also reaches a tenth of a row past its own rows, above
and below, behind the text of the rows beside it. It stops at its own rows where the next
row has a background too. A peek has no room above it once the cursor has left its file's
row, and the menu's marked item never reaches past its own row.

In tmux, and wherever the backgrounds end at a whole column, the corners are square and no
background reaches past its rows.

When you change the rows without moving the cursor, the row under the pointer keeps its
line of the screen. When the agent, git or the disk changes them,
[the agent's file or the cursor's row](#following-the-agents-files) keeps its line
instead, so other rows can move under the pointer. The row under the pointer keeps its
line then only while neither of those is on screen. When something moves the rows under
the pointer, or a new call moves the feed's lines, the highlight goes until you move the
pointer, and a press within 200 ms still goes to the row or line that was there.

### A finger

[Reference](reference.md#on-a-phone) lists what each tap and swipe does in Rex's iPhone
app.

- **The cursor goes the way your finger goes**, in the tree and in a row's menu. A few
  rows past it stay on screen, so you see what comes next. A page, the feed and a list
  scroll the other way round: what they show moves with your finger.
- **A swipe moves only what it started on**, unless a row's menu is open. When your finger
  crosses from the tree onto a page or the feed, the cursor keeps moving in the tree and
  the other stays still. A flick runs on in what it started on too. A swipe that starts
  where nothing scrolls, such as on the footer, moves the first thing it reaches that
  does.
- **You can stop for up to 2 seconds in the middle of a swipe.** Your next swipe counts as
  a new one when its first scroll comes more than three cells to the side of the last one,
  or more than a row above or below. Any closer, it counts as a new one 2 seconds after
  the last scroll, a flick's included, or after a tap. The companion goes by this because
  Rex doesn't say when your finger lands or lifts.
- **A tap acts on the cursor's row even when it is off screen**, and scrolls back to it.
- **While `P` keeps a peek open**, a tap on the tree opens the page of the cursor's file,
  because that peek doesn't fold.
- **A tap on the tree waits a quarter of a second for a second one**, and only then opens
  or closes the row. A tap on the highlighted row's `⋮` or its peek waits too. The row
  lights up at once, so you see that the tap arrived. A second tap in that time opens the
  menu instead. A swipe or a key makes the waiting tap act at once.
- **While a menu is open, you can tap anywhere**, on the menu or beside it. One tap does
  what the highlighted item says, after the same wait. The highlight goes out until then,
  so you see that the tap arrived. Two taps close the menu and do nothing else.
- **With no menu open, a tap anywhere else acts at once**: on a `⤢`, a page's header, a
  list, the feed, a button or the footer.
- **You don't have to hit a small control exactly.** A tap up to three cells beside `?`,
  the icon in the bottom corner, a page's header, a `⤢`, a named key or the switch under
  the header, or on the row above or below one, presses it, even when it lands on the tree
  or a peek. Near the `⤢` in a page's header, the `⤢` wins. A tap on a line of the feed or
  on a button does what that says.
- **Only Rex's iOS app gets this**, on an iPhone or an iPad. The companion asks Rex which
  device you last used its pane from. If you have used it from none yet, it asks which one
  showed it last. It asks when it starts, when the pane changes size or gains the focus,
  and when a press or a scroll comes with no move of the pointer before it. In any other
  terminal, and in Rex on a computer, everything is a mouse's.
- **Your first touch acts as a click or a turn of the wheel** when you last used the pane
  from a Mac, because until you touch it Rex still names the Mac. The
  [buttons](#the-buttons-on-a-touchscreen) come up with that touch too.

### A mouse on an iPad

In Rex's iPad app, a mouse or a trackpad does what it does
[on a computer](reference.md#the-mouse): a click goes to what is under the pointer, and a
scroll moves the rows and leaves the highlight on its row.

- **Nothing lights as you point at it**, because Rex's app reports no moves of the pointer
  while no button is held. The row you last clicked or scrolled over stays lit and has the
  `⋮`. A right-click opens any row's menu. The [buttons](#the-buttons-on-a-touchscreen)
  stay under the header, because nothing would bring the toggles up there.
- **The companion tells a mouse from a finger by what each sends.** Rex sends a tap's
  press and release together, while a mouse holds the button for longer, so a press still
  held after 25 ms is a mouse's. A right-click and a drag are always a mouse's.
- **A scroll counts as whichever you pressed with last.** Until your first click on the
  iPad, that is a finger, so scrolling moves the highlight. That first click already goes
  to what is under the pointer, even when you last used the pane on a computer. Scrolling
  moves the highlight again after the pane changes size, which may mean that you went to
  your iPhone. The size the pane takes from your iPad at that first click doesn't count,
  nor does a [look](#the-look) that opens or closes. After a click, a swipe scrolls two
  rows before the companion sees that it is a finger's: it takes three scrolls in a row
  that go on from row to row, with no more than 300 ms between them. A slow swipe or a
  short flick can stay a scroll. Tap once, and the next swipe is a finger's.

## The header

The header is the companion's top row. It shows the project's name, the branch, and at the
right how the branch stands: `⇡1 ⇣2` for the commits ahead of and behind its upstream, and
`5 changed` for the files git reports changed. The header's project is the git worktree
that holds the tree's root, or the root itself outside git. It can differ from the project
that [outside edits](#edits-outside-the-project) are judged by, which follows the session.
Its name is its folder's, or in a worktree added with `git worktree add` the main
checkout's, and it stays the same when the tree moves to a folder inside the project. A
narrow pane shortens `5 changed` to `±5`, then leaves out what is left at the right, then
cuts the branch.

The counts follow any program's change to a file that git doesn't ignore, in a closed
folder too. On Linux that takes one inotify watch for each folder git doesn't ignore, from
a limit that all your programs share. When too few are left, the companion watches only
the open folders. It then finds other changes by asking git every 5 seconds while its pane
has the focus, and less and less often without it, down to every 5 minutes. It tries to
watch every folder again every 5 minutes. To raise the limit, see
[Troubleshooting](install.md#troubleshooting).

On a Mac, the counts depend on `fseventsd`, the part of macOS that reports file changes,
which can stop doing so when the Mac has been on for days. The companion also lists the
open folders again every 10 seconds. When that finds a file or folder that came or went,
and macOS then reports nothing at all for another 10 seconds, the footer says
`no file events`. Until the next event, the companion asks git every 5 seconds while its
pane has the focus, so the counts still follow. An edit alone doesn't bring this on,
because macOS reports one only when the program closes the file.

Rest the pointer on the header to see [five toggles](reference.md#the-headers-toggles) in
the branch's place. The blank cell on either side of a toggle counts as part of it.

The row under the header then says what a click on the toggle under the pointer does, and
its key, such as `sort: name → git og`. Elsewhere on the header it shows what the toggles
cover: the branch's whole name, how it stands, and the agent's last git command, such as
`committed 16m ago`.

The toggles leave when the pointer moves off the header, on any key, when the pane loses
focus, and after 3 seconds without a mouse event, because a pointer that leaves the pane
says nothing. They also work while the `/` prompt is open, and a click leaves it open.
While a palette, the keys sheet or a row's menu is open, the header stays as it is.

### The buttons on a touchscreen

In Rex on an iPhone or an iPad, the five toggles are
[a row of buttons](reference.md#the-headers-toggles) under the header, and the header
keeps the branch. They are there with [a mouse](#a-mouse-on-an-ipad) too. The row under
the buttons, blank or with a path, belongs to them: a tap on it presses the button above.
For 3 seconds after a tap, that row says what the next tap does. The buttons work while
the `/` prompt is open.

A list or a page covers the buttons. Under 26 columns they show their icons without the
words. A pane under 12 rows leaves them out, and a tap on the header there shows the
toggles in it for 3 seconds.

### The row under the header

While the pointer is off the header, the row under it, or under the buttons, holds
[the switch](#only-the-touched-files) between all files and the touched ones at its right
end. The rest of it says where the tree is in the project:

- **At the project's top**, it is blank until the row of the cursor's folder scrolls off
  the top. Then it shows that folder's path. A pane under 24 rows has this row only while
  the switch shows.
- **In a folder inside the project**, it shows the path of the tree's root, such as
  `crates/core`, in a pane of any height. Once the row of the cursor's folder scrolls off,
  the path goes on to that folder in a quieter colour.

Paths start at the project's top and are cut from the left to fit. When not even the last
name fits, the path is cut from the right instead. A click on the path does nothing,
except under a button.

## The footer

The footer is the companion's last row, under [the row of keys](#the-keys-on-screen). From
left to right:

- `?`, which opens [the keys sheet](#the-keys-sheet) on a click, or in its place a
  [search you kept](#name-search).
- Over a page, the line its cursor is on, then what the page is short of, such as
  `first 1 MiB of 1.0M`.
- `no file events`, in yellow, while [macOS reports no changes](#the-header) though files
  change.
- How many files are `marked`, `in context` and written `outside` the project, each only
  when there are any. A narrow pane drops whole counts from the right.
- The corner, which says the same over a page as over the tree. When its words leave the
  page's line no room, the line goes.

A message about the key you pressed takes the row up to the corner's icon until your next
key press, click or wheel turn. It is red when the key could not do what you asked, as in
`Rex couldn't open it` when `e` can't open its pane. The `/` prompt takes the whole row
while you type in it.

### The corner

The icon in the bottom right corner opens and closes the feed, as `A` does. Under the
pointer it says so. While the feed is closed, the icon and the words before it say what
the agent is doing. [Reference](reference.md#the-corner) lists the words, in the order
that decides which show.

- A click on the words for a failure or a command opens the feed, gives it the keys and
  puts its cursor on that call.
- The signs of the turn's last four calls stand before the words, the newest last and the
  older ones fainter. They stay while the agent waits, and go when the turn ends.
- A new call's sign, new words and a new colour come up in 0.15 seconds, while the older
  signs slide over to make room. The seconds count without any animation, and with
  `[shimmer] enabled = false` every change shows at once.
- A narrow pane shortens the words, then leaves out the signs, then the words.
- A command or an MCP tool that starts after a failure replaces it. The words for a
  command or a failure stay for at least 1.5 seconds.
- While the keys sheet is open, the words say how to run a key instead.
- Once you open the feed, the corner stops showing that failure, even after you close the
  feed.
- A call that OpenCode's permission rules denied has no words here. The feed marks it
  `denied`. Claude Code doesn't report a call it refused, so the feed can't mark that one:
  its line only stops running when the turn ends.

## While the pane is off screen

In Rex, the companion stops drawing and animating while its pane is off screen. It keeps
following the agent, the project's files and git, so when the pane shows again, the first
frame has everything that happened, and a call that is still running shimmers. Rex tells
it when the pane is off screen:

- another tab of the session shows
- another pane is zoomed, so it covers this one
- the pane floats in a layer you minimized

A pane beside the one you type in is on screen, so it keeps animating. Rex doesn't say
which session its app shows, or whether you can see the app, so the companion also keeps
animating in the front tab of a session you aren't looking at.

Outside Rex, or when Rex doesn't answer, the companion draws as if its pane were always on
screen.

## Rebuilding the companion

`R` is for developing agent-filetree itself. While the agent works in a checkout of
agent-filetree, a worktree included, `R` builds the companion from that checkout, installs
it with cargo and starts it again in the same pane, following the same session. The footer
says `building agent-filetree`, and the tree works as usual until the build is done.
Pressing `R` again meanwhile starts no second build.

- If the build fails, the companion keeps running. The footer says
  `build failed, see log`, and [the log](reference.md#files) holds what cargo printed.
- Anywhere else, `R` only says `not in agent-filetree`.
- The new companion starts afresh: open folders, marks and the feed go back to how a
  companion opens.
- It starts from the same path as the old one, so it is the new build only if cargo
  installed the old one too. A companion installed another way, such as a released copy,
  comes back unchanged, with the new build in cargo's bin directory.

## The count in OpenCode's sidebar

The reporter adds a line such as `3 files touched` to OpenCode's own sidebar, inside or
outside Rex. It counts each file that changed while the agent worked, in the session and
its subagents' sessions, and updates after each of the agent's steps. The line is absent
until a file changes.

- Changes made by shell commands count, and so does a file you change yourself while the
  agent is working.
- Files git ignores don't count. Nothing counts outside a git repository, or with
  OpenCode's snapshots, its record of what each step changed, turned off.
- When the reporter can't read a session's earlier steps, a toast says the count may be
  low. It shows once, and the reporter tries again after the agent's next step.

OpenCode hides its sidebar when its pane is 120 columns wide or narrower, which is common
with the companion beside it. Press `ctrl+x`, then `b`, in OpenCode to show it. If the
reporter can't add the line, a toast says why when OpenCode starts, and `/filetree` still
works.
