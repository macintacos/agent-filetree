# End-to-end hand check

A hand check of the whole companion against a real OpenCode session on a scratch repo. Run
it before merging a stack of changes, and after a change to the adapter, the plugins or
the event loop. Each section says what to do, then what to look for.

It runs against your own OpenCode service, so only a person runs it: the reporter starts
the companion without `--service-file`, so it always follows your own service, and
`AGENTS.md` forbids coding agents from touching that.

## Before you start

- From a checkout of the branch you're checking, run `mise run build`, and point the
  reporter's entry in `cli.json` at that checkout's `plugins/opencode/reporter` directory,
  as [From a clone](install.md#from-a-clone) shows.
- Set the reporter's `autoOpen` option to `true`, as
  [Plugin options](config.md#plugin-options) shows.
- Leave `[editor] command` at its default, `nvim`.
- Work in a Rex pane, because the companion opens in a Rex split. Outside Rex, `/filetree`
  only shows the toast "The file tree needs Rex for now: run OpenCode in a Rex pane."
- Use a model that can call tools. The patch steps also need a model whose tool set
  includes `patch`; skip them if yours doesn't.

## Set up a scratch repo

Run this in the Rex pane you will run OpenCode from; it works in bash, zsh and fish. Note
the path `pwd` prints, because the clean-up removes it.

```bash
cd "$(mktemp -d)" && pwd
git init --bare remote.git
git init repo
cd repo
mkdir src
printf '# Scratch\n' > README.md
printf 'fn main() {\n    println!("hello");\n}\n' > src/main.rs
printf 'first draft\n' > notes.txt
printf 'root = true\n' > .editorconfig
git add .
git commit -m "Seed the scratch repo"
git remote add origin ../remote.git
git push -u origin HEAD
```

## Open: auto-open, /filetree and the keybind

1. Run `opencode` in the `repo` folder the setup made. Look for: the companion opens one
   split, to the right about 35% wide, without focus, rooted at the repo. Its top row
   shows the repo's name and the branch, and the bottom right corner says
   `OpenCode ready`, or `OpenCode`, the version and `untested` when it isn't 2.6.7. No
   activity shows.
2. Type `/filetree`. Look for: focus moves to the companion. Press `q` in the tree. Look
   for: the split closes and focus lands on OpenCode. Type `/filetree` again, and it
   opens, focused.
3. Move focus back to OpenCode with Rex's pane-focus keys, then press `<leader>d`
   (`ctrl+x`, then `d`). Look for: focus moves to the companion, and no second split
   opens. Press `ctrl+x`, then `d`, in the tree. Look for: the split closes and focus
   lands on OpenCode. Press `<leader>d` again, and it opens, focused.
4. Move focus back to OpenCode and run "Toggle file tree" from the command palette. Look
   for: focus moves to the companion. Close it with `q`, run the entry again, and it
   opens, focused.
5. In the tree, press `t` to open a shell split below it, move focus back to the tree, and
   press `q`. Look for: the tree's split closes and focus lands on OpenCode, not on the
   shell. Close the shell split before going on.

## The corner and the activity

1. Ask: "Run `sleep 8` with your shell tool." Look for: `sleep 8` coming up in the bottom
   right corner beside a cyan icon, its running time after about two seconds, and both
   gone soon after the command ends. The seconds should count without anything else
   moving. Then ask: "Run `cat missing.txt` with your shell tool, then read README.md."
   Look for: `cat missing.txt · exit 1`, its end in red, in the corner for five seconds.
   Then ask for a one-line edit to two files and touch no key. Look for:
   `2 files changed  w` in the corner once the turn ends, and a click on it taking the
   cursor to one of them.
2. In the companion, press `A`. Look for: the activity open below the tree, in no more
   than a third of the pane, with a line for the command. Press `A` again, and it closes.
   Click the icon in the corner, and it opens. Leave it open for the steps below.

## A subagent run

Ask: "Use a subagent to read README.md and src/main.rs and summarise them." Look for:

- the subagent's feed lines on one rail, the one for src/main.rs with its folder;
- the rule above the feed showing the subagent's type;
- the files it reads shimmering.

## An agent search

1. Ask: "Use your grep tool to search the src folder for println." Look for: the `src` row
   shimmering cyan while the search runs, then src/main.rs shimmering, with `src` opening
   to it if it was closed; and a feed line reading `src +1` after the search glyph.
2. Ask: "Use your glob tool to find every Markdown file in the repo." Look for: no row
   shimmering until the search ends, a `glob` feed line while it runs, then README.md
   shimmering and the feed line reading `README.md`; `<CR>` on it reveals README.md.

## Edit, write and patch

The `edit` and `write` tools show the edited glyph, a pencil, even for a new file. A patch
that only adds a file shows the created glyph, and a patch or shell `rm` that only removes
one shows the deleted glyph. A patch that touches several files draws one feed line,
naming one of them.

1. Ask the agent to change notes.txt and to create src/lib.rs, 60 lines long, with its
   write tool. Look for: a feed line with a yellow pencil for each, the same pencil at the
   right edge of both files' rows after the lines added and deleted, and both names and
   type icons resting yellow. Look for the name src/lib.rs being written in from its first
   letter, and its count running up to 60. If the agent read notes.txt first, look for two
   lights on it, blue and then yellow, and a faint eye before its pencil.
2. In the companion, press `<C-w>j`, move to the line for src/lib.rs with `j` and `k`, and
   press `<Space>`. Look for: a page over the tree with the call's details, the feed still
   below it, no cursor on them, then `changes since` and your default branch's name above
   the file's current git diff.
3. Press `j`. Look for: the cursor on the diff's first row. Press `<C-d>` until the diff
   ends, then scroll back up with the wheel. Look for: the details and the diff scrolling
   together, and the footer naming the line the cursor is on. Press `<Esc>`. Look for: the
   feed again, its cursor where it was. Press `<Esc>` again to return to the tree.
4. Ask: "Delete notes.txt with rm." Look for: a feed line with the deleted glyph, and
   notes.txt left as a ghost row, its name struck through from the last letter to the
   first and then red, with the deleted sign at the right edge and its fainter pencil
   before it. Look for src/lib.rs from step 1 too: its name and icon no longer yellow,
   though its pencil still is.
5. With a model whose tools include `patch`, ask for a patch that only adds src/util.rs.
   Look for: a feed line with the created glyph, in green, and the same sign on
   src/util.rs, with the tree's cursor where you left it.
6. Ask for one patch that changes both README.md and src/lib.rs. Look for: one feed line
   naming one of them with `+1`, and a pencil on both files' rows.
7. In the same OpenCode session, press `ctrl+x`, then `b`, if the sidebar is hidden. Look
   for: a muted `4 files touched` line in the sidebar, or `2 files touched` if you skipped
   the patch steps.
8. Ask the agent to create src/extra.rs with its write tool. Look for: the sidebar's count
   going up by one.
9. Ask: "Move src/extra.rs to extra.rs with mv." Look for: the name flying from its old
   row to a new one below, with a green trail that fades, and the old row struck through
   and dim, with the icon of a Rust file.

## A shell commit and push

Ask: "Commit everything with the message 'Scratch changes', then push in a separate
command." Look for:

- a feed line reading `Scratch changes` after the commit glyph, then one for the push;
- the committed files' names shimmering one after another from the top of the tree down;
- in the companion, `<C-w>j`, `k` up to the commit's line, then `<Space>` on it, opening a
  page with the commit's SHA, when it started on your clock and how long it took, `<Esc>`
  closing it, and a second `<Esc>` handing the keys back to the tree;
- with the pointer resting on the project's name, the row under the header ending with the
  agent's last git call and its age, such as `pushed now`;
- the ahead count, such as `⇡1`, leaving the header after the push;
- the line counts and the header's `changed` count clearing.

## An edit outside the project

1. Ask: "Use your write tool to create ../outside.txt, one line long." Allow it if
   OpenCode asks. Look for: a feed line with an external-link icon before `outside.txt`,
   and `wrote outside the tree` in the footer.
2. Press `<C-w>j`. Look for: `1 outside` in place of the message in the footer. Press `O`.
   Look for: the line gone, and `1 outside edit hidden` in the rule above the feed. Press
   `O` again. Look for: the line back. Press `<Esc>` to return to the tree.
3. Press `go`. Look for: a palette listing outside.txt with its folder's absolute path.
   Press Enter. Look for: the tree rooted at the folder above the repo, with the cursor on
   outside.txt.
4. Press `q`, then type `/filetree` in OpenCode to root the tree at the repo again. Expand
   `src` for the next steps.

## The agent's directory

1. Leave the companion's keys and mouse alone for five seconds, with no peek or page open.
   Ask, with the repo's own absolute path in place of `/path/to/repo`: "Run `ls` with your
   shell tool, with its workdir set to /path/to/repo/src." Watch the tree as the call
   runs, because its rows fade in only once, in a third of a second. Look for:
   - the tree rooted at `src`
   - its rows fading in from the top down
   - the repo's name still in the top row
   - `src` in the row below
2. Ask: "Run `ls` with your shell tool, without a workdir." Look for: the tree rooted at
   the repo again, and no `src` under the top row.
3. Move focus to the companion and press `-`. Look for: the tree rooted at the folder
   above the repo, and `not following the agent` in the footer. Press `_`. Look for: the
   tree rooted at the repo again, and `following the agent` in the footer. Expand `src`
   for the next steps.

## What the tree and the feed show

1. Look for: no `.git` row. In the tree, press `H`. Look for: the `.editorconfig` row
   gone, `src` still open, and `dotfiles hidden` in the footer. Press `H` again. Look for:
   `.editorconfig` back, and `dotfiles shown` in the footer.
2. Press `q`. In `${XDG_CONFIG_HOME:-~/.config}/agent-filetree/config.toml`, set
   `kinds = ["write"]` under `[activity]`, then type `/filetree` in OpenCode and press `A`
   in the companion. Ask the agent to read README.md, then to add a line to it. Look for:
   no feed line, read badge or shimmer for the read, then a feed line, an edited badge and
   a shimmer for the edit.
3. Press `q` in the tree, put `kinds` back as it was, type `/filetree` again and press
   `A`. Look for: the read's line in the feed. Press `A` to close it, and expand `src` for
   the next steps.

## Send to the agent

1. Mark README.md and src/lib.rs with `v`, then press `a`. Look for: `2 in context` in the
   footer, after about a second.
2. Ask: "Which files did I attach?" Look for: the agent naming both.
3. Press `gc`. Look for: the context count leaving the footer.
4. Type `can you simplify` in OpenCode's prompt without sending it, and move focus back to
   the tree. Press `<Esc>` to clear the marks, then press `@` on src/main.rs. Look for:
   the prompt reading `can you simplify @src/main.rs`, not sent, and `j` still moving the
   tree's cursor. Clear the prompt before going on.
5. Collapse `src`, move the cursor to README.md, and move focus back to OpenCode. Leave
   the companion's keys and mouse alone for five seconds, then send
   `What does @src/main.rs do?` Look for: `src` open as soon as you send it, and the
   cursor still on README.md.

## A line the agent names

1. Ask: "Where is the main function? Answer with its file and line, written as file:line."
   Then press `gr` in the companion. Look for: a palette whose filter line ends in
   `named in replies`, listing src/main.rs with the line the agent gave.
2. Press Enter. Look for: the palette closed, and src/main.rs open as a page at that line.
   Press `h`. Look for: the tree, with the cursor on src/main.rs.

## Name and content search

1. Press `/`, then `<C-r>`, and type `\.rs$`. Look for: the cursor going to a `.rs` file
   as you type, and the number of matches at the right end of the line. Press Enter. `n`
   and `N` move between the `.rs` files. Press `/`, type `x`, then `<Esc>`. Look for: the
   cursor back where it was.
2. Press `g/`, type `println`, then press Enter. Look for: the tree staying under the
   query line until the hits cover it, under the name of their file. Move to a hit with
   `j` and press Enter. Look for: the palette closed, and the hit's file open as a page at
   that line. Press `h` to return to the tree.

## Peek and page

1. Ask the agent to add a line to README.md without committing it, then press `l` on
   README.md. Look for: a peek under its row, with the glyph and age of each call on the
   file, the new line on a green ground, `1 change`, and a last row that names the keys
   `↵ page`, `e edit`, `space fullscreen` and `h close`. `j` moves to the next file, past
   the peek. Look for: the row above the footer naming other keys on a folder than on a
   file. On a closed folder, click `open` there, then `close`. Look for: the folder doing
   each.
2. On README.md, with its peek open, press `l` again. Look for: the file over the whole
   pane but the footer, with its name, its line counts and its folder at the top. Press
   `d`. Look for: the whole file. Press `d` again for the diff. Press `m`, then `<Esc>`.
   Look for: a menu under the page's header, then the page on the same line. Press `h`
   twice. Look for: the peek, then the tree where you left it.
3. Press `<CR>` on README.md, move down a few lines and press `A`. Look for: the activity
   below the page, which stays on its line, as the footer's left end says. Press `<C-w>j`,
   then `<Space>`. Look for: the call's page in its place. Press `h` twice. Look for:
   README.md's page again, then the keys back on it. Press `A`, then ask the agent for an
   edit to another file. Look for: that file's name in the footer's corner while it runs.
   Press `h`.
4. Ask the agent to add a line to src/lib.rs without committing it, then press `]c` a few
   times. Look for: a peek at each change in turn, in one file and then the next, and back
   at the first after the last.
5. Press `h` until only the tree shows. Press `P`, then `j` and `k` over a few files. Look
   for: a peek that follows the cursor. Rest the pointer on the header. Look for: five
   toggles in place of the branch. Rest it on the fourth. Look for: what a click does and
   `P`, in the row below. Click it. Look for: the peek folding.
6. Press `d` on `src`. Look for: a page of the folder's diff. Press `h`. Press `T`. Look
   for: only the files the agent touched, with `touched` lit under the header. Click `all`
   there, or `touched` when it stands alone. Look for: every file again, with the folders
   as they were.
7. Widen the pane to 110 columns and press `<CR>` on README.md. Look for: the page in a
   frame beside the tree, with a number beside each line. Press `<Tab>`, then `j`. Look
   for: the frame's accent leaving with the keys, and the page following the tree's
   cursor. Press `<Tab>`. Look for: the keys back on the page. Press `<Esc>` and make the
   pane narrow again.

## A review

1. In the scratch repo, run `git switch -c try-review`. Ask the agent to change two files
   and commit one of them. In the companion, press `r`. Look for: the whole window showing
   a list of both files beside one diff, `since` and your default branch's name above the
   list, and code in the colours of your editor.
2. Press `]c` until the cursor is in the second file. Press `v`, then `j` twice, then `c`.
   Look for: three lines marked as one block, and a box under them with a caret. Type two
   lines, press `<Tab>` until `Question` is bold, and press `<C-s>`. Look for: a card
   under the lines that starts `Question on lines`, with your text, and a row under
   `Comments` in the list.
3. Press `s` on another line. Look for: a box that holds the line's code. Change it and
   press `<Esc>`. Look for: `draft` on that card and on its row, and your code on a green
   ground.
4. Press `x`. Look for: the file closing, a check before its name in the list, and the
   cursor on the other file.
5. Press `q`, then quit the companion and open it again. Press `r`. Look for: the comment,
   the draft and the check, all still there.
6. Press `S`. Look for: the keyboard in the agent's prompt, which holds the saved comment
   with its path, its lines and `Question:`, not sent yet. Clear the prompt, go back to
   the companion and press `r`. Look for: only the draft. Press `u`. Look for: the comment
   back on its lines.
7. Press `q`, then `T`. Open the file the agent committed with `<CR>`. Look for: its diff,
   with `diff since` and your default branch's name on the frame of a wide page. Move to a
   changed line, press `c` and type at once. Look for: the review, with what you typed in
   a box under that same line.
8. On a phone, tap the type in that box, then `save`, then each of the words above the
   footer, such as `next change`. Look for: each doing what it says. Press `q`, then run
   `git switch -` in the scratch repo.

## Open in nvim

1. On src/main.rs, press `e`. Look for: nvim opening the file in a pane that floats over
   the window.
2. Quit nvim. On src/main.rs, press `<CR>` to open its page, and `d` if the page shows a
   diff. Press `j` to move to line 2, then press `e`. Look for: nvim opening at line 2.
3. Quit nvim. Press `h` to return to the tree, then on src/main.rs press `t`. Look for: a
   shell in a split below, in the file's folder.
4. In a review, put the cursor on a comment on line 2 and press `e`. Look for: nvim
   opening at line 2. Quit nvim, then press `e` on a deleted file's row in the tree. Look
   for: `this file is gone` in the footer, and no nvim.

## The mouse

1. Rest the pointer on a row. Look for: the row lit, more faintly than the cursor's, and
   its age at the right when nothing else is there. Click `src`. Look for: it opening, or
   closing. Drag over three rows. Look for: all three marked. Click the empty space below
   the rows. Look for: the marks gone.
2. Press `I`, then ask the agent for an edit it needs your permission for, and wait ten
   seconds before you allow it. Look for: the file's row counting those seconds in cyan
   where its age was, then `now`.
3. Rest the pointer on `src`. Look for: a `⋮` at the row's right end, and its age two
   cells further left. Click the `⋮`. Look for: a menu that names each action's key
   growing out of the row, and `right-click or m opens it` in the footer. Click the `⋮`
   again. Look for: the menu gone.
4. Right-click README.md. Look for: its menu. Press `<Esc>`, then click the `⋮` of
   README.md. Look for: its menu again, and nothing in the footer about other ways to open
   it. Press `<Esc>`.
5. Rest the pointer on the top row. Look for: five toggles in the branch's place. Rest it
   on the first. Look for: `sort: name → git og` in the row below. Move the pointer off.
   Look for: the branch back.

## A jump

1. Run `seq -f 'file-%02g.txt' 80 | xargs touch` in the scratch repo, so its tree is
   longer than the screen.
2. In the companion, press `G`, then `gg`. Look for: the rows and the cursor gliding
   there, fast and then slower. Press `j`. Look for: the cursor moving at once.
3. Run `rm file-*.txt` in the scratch repo.

## The agent's files off screen

1. Run `seq -f 'file-%02g.txt' 80 | xargs touch` in the scratch repo. In the companion,
   press `gg`, then move the focus to OpenCode's pane and keep the pointer off the tree.
2. Ask the agent to read file-70.txt. Look for: the tree gliding down to it, quickly but
   slowly enough to follow, and staying there once its light is out.
3. Move the focus back to the companion and press `j`. Look for: the tree gliding back up,
   with the cursor on the tree's second row, now the first on screen.
4. Ask the agent to wait 10 seconds and then read file-60.txt. Before it does, move the
   focus to the companion and press `j`. Look for: the tree staying where it is during the
   read. Within eight seconds of the read, move the focus to OpenCode's pane. Look for:
   the tree gliding to file-60.txt.
5. Run `rm file-*.txt` in the scratch repo.

## A phone

Skip this section if you have no iPhone or iPad with Rex on it.

1. Run `seq -f 'file-%02g.txt' 80 | xargs touch` in the scratch repo. In Rex's app on the
   iPhone or iPad, open the Mac's session, then the window with the companion. Tap the
   tree once, because the first touch after a Mac counts as a mouse's.
2. Put your thumb anywhere on the tree and move it slowly down. Look for: the highlight
   going down one row for each row you cross, and rows still showing below it at the
   bottom of the screen. Flick. Look for: the highlight running on, then slowing to a
   stop.
3. Swipe the highlight back to the top, then tap the icon in the bottom corner to open the
   feed. If the feed's lines all fit, ask the agent to read a few files. Move your thumb
   slowly from the tree down into the feed, stop there for a second, then go on. Look for:
   the highlight moving all the way, and the feed staying still.
4. Lift your thumb and wait three seconds, then swipe up and down in the middle of the
   feed. Look for: the feed scrolling, and the highlight staying on its row.
5. Swipe the highlight down to the last files, then flick up the tree. While the highlight
   still runs on, swipe in the feed. Look for: the highlight stopping, and the feed
   scrolling. Tap the icon again to close the feed.
6. With a file highlighted, tap another row. Look for: the highlighted row lighting up at
   once, then its peek, and the highlight where it was. Tap the peek. Look for: the file's
   page. Tap the page's top row. Look for: the tree.
7. Tap twice, quickly. Look for: the highlighted row's menu, with the peek or the folder
   never opening or closing, and `tap to run, tap twice to close` in the footer. Swipe to
   `copy path`. Look for: the menu's highlight moving, and the tree's staying. Tap a
   different item. Look for: `copy path` running, not the item you tapped, with the menu
   closing and `copied 1 path` in the footer. Open the menu again and tap twice beside it.
   Look for: the menu closing, and nothing else.
8. Open a folder, then tap `fold` under the top row. Look for: every folder closing, the
   button saying `open`, and `expand every folder zR` under the buttons. Tap just above
   the `?` at the bottom. Look for: the list of keys, over the buttons. Tap the `?` at the
   bottom again. Look for: the tree and the buttons. Open the companion in a new pane with
   `/filetree`. Look for: the buttons before you touch that pane.
9. Back on the Mac, click a row. Look for: that row opening. Scroll slowly on the
   trackpad. Look for: the rows staying under your fingers, and the highlight staying on
   its row. Flick. Look for: the rows running on, then slowing to a stop. Look for: no
   buttons under the top row. Rest the pointer on the top row. Look for: the five icons in
   the branch's place.
10. If you have an iPad with a mouse or a trackpad, click a row on the Mac, then open the
    window on the iPad. Before you do anything else there, click a row that isn't
    highlighted. Look for: that row opening. Scroll. Look for: the rows moving, and the
    highlight staying on its row. Right-click another row. Look for: that row's menu.
    Press `<Esc>`, then hold the button on a row and drag down. Look for: the rows you
    cross marked. Press `<Esc>`, then swipe and tap with a finger. Look for: the highlight
    moving, and its row opening wherever you tap.
11. Run `rm file-*.txt` in the scratch repo.

## The look and the agent's pane

1. On src/main.rs, press `<Space>`. Look for: the companion filling the window, the tree
   where it was, and src/main.rs beside it. Move the cursor. Look for: the other file.
   Press `<Space>`. Look for: every pane back as it was, and the file in view until then.
2. Ask the agent to wait 20 seconds and then edit src/lib.rs. Meanwhile, on README.md,
   press `<Space>`, then `<CR>`. Look for: the frame's accent coming on, and the keys
   under it changing. Wait for the edit. Look for: the row of src/lib.rs lighting up
   beside the page. Press `w` until src/lib.rs shows. Look for: the tree's cursor on it
   too. Press `<Tab>` twice. Look for: the keys going to the tree and back. Press `d`.
   Look for: the whole file in place of its diff, on the same line. Press `q`. Look for:
   every pane back.
3. On README.md, press `<CR>`. Look for: a sign like a full-screen button at the end of
   the page's header. Move down a few lines and press `l`. Look for: the companion filling
   the window, the page on the same line, and a matching sign at the end of the frame's
   title. Click that sign. Look for: every pane back, and the page. Press `h`, then `l`,
   and click `fullscreen` on the peek's last row. Look for: the whole window again. Press
   `<Space>`. Look for: every pane back.
4. Zoom the companion's pane in Rex yourself, then press `<Space>` twice. Look for: the
   file beside the tree, then the tree alone with the pane still zoomed. Zoom out again.
5. Press `ga`. Look for: the focus in OpenCode's pane.
6. Move the focus back to the tree, then press `?`. Look for: a sheet of keys in groups,
   under the version that `agent-filetree --version` prints. Click the version. Look for:
   its commit on GitHub, on the device you clicked from, and the sheet closed. Press `?`,
   then `G`. Look for: the sheet scrolling to its last row. Press `H`. Look for: the sheet
   closed, and `dotfiles hidden` in the footer. Press `H` again.

## Files a command or an MCP tool names

Do these steps in OpenCode. Then, if you have the Claude Code plugin from this checkout,
as [From a clone](install.md#from-a-clone) shows, run `claude` in the scratch repo, type
`/filetree`, and do them again there.

Before each step:

- Collapse `src`, and press `A` if the feed is closed.
- Move focus back to the agent, and leave the companion's keys and mouse alone for five
  seconds.

1. Ask: "Run `cat src/main.rs` with your shell tool, and use no other tool." Look for:
   `src` lighting up blue as src/main.rs slides out from under it, src/main.rs shimmering
   blue with an eye at its right edge, the cursor staying where it was, and a feed line
   reading `cat src/main.rs` after a terminal sign, which is blue once the command ends.
2. Ask: "Run `grep -rn println src` with your shell tool, and use no other tool." Look
   for: `src` opening to the files that match, which shimmer cyan with a magnifier at
   their right edge that goes with the glow, and a feed line naming the command.
3. Ask: "Run `perl -pi -e 's/println/print/' src/main.rs` with your shell tool, and use no
   other tool." Look for: `src` opening, src/main.rs shimmering yellow with a yellow `.*`
   at its right edge, which becomes a pencil once the glow has gone, and the same `.*` in
   the feed. In Claude Code, ask for `s/print/println/` instead, because the first run
   already changed the file.
4. Skip this step if the agent has no MCP tool that takes a file's path. Ask it to call
   that tool on src/main.rs, and to use no other tool. Look for: `src` opening to
   src/main.rs, which shimmers cyan and keeps no sign once the glow has gone, and a feed
   line naming the tool, which in OpenCode is usually `execute`.
5. Skip this step in OpenCode. Ask Claude Code: "Write a 200-line poem to src/poem.txt
   with your write tool." Look for: `src` opening, and src/poem.txt's name being written
   in once the file is there. Then ask it to rewrite the whole file with the same tool.
   Look for: src/poem.txt shimmering yellow while Claude is still writing, before the
   agent's pane shows the call's result.
6. In a repository whose `.gitignore` names `build/`, and which has no `build` folder yet,
   ask: "Write the date to build/a/stamp.txt with your shell tool." Look for: `build`
   coming up grey, staying closed and shimmering faintly, with a faint pencil at its right
   end, beside a plus if the agent ran `mkdir`, and nothing else lighting. Press `zg` and
   ask again. Look for: `build` opening to stamp.txt, at full strength.

## The installer

Skip this section until the number `agent-filetree --version` prints, before any `-`, is
released, because `setup` stops at a number with no tag. It needs a machine with both
OpenCode and Claude Code. It changes your own config, and moves any plugin entry that
points at a checkout to the release.

1. In a Rex pane, run `agent-filetree setup`. Answer `y` to each question about a plugin,
   and `n` to "Open the file tree when an agent starts?" if it asks. Look for: `rex`,
   `opencode` and `claude` each listed with a path, each question saying what it would add
   or replace, and a `Next:` list at the end.
2. Do what the `Next:` list says. If the companion opens by itself, because `autoOpen` was
   already on, close it with `q`. Type `/filetree` in OpenCode. Look for: the companion
   opening beside it. Close it, and do the same in Claude Code.
3. Run `agent-filetree setup` again. Look for: every plugin reported as already at this
   version, no questions, and `Nothing changed.`

## Clean up

1. Quit OpenCode and nvim, and close the shell split.

2. Set `autoOpen` back if you changed it.

3. If you ran the installer, point the reporter's entry back at your checkout if you want
   it there. To remove the Claude Code plugin, run
   `claude plugin marketplace remove agent-filetree`.

4. Remove the directory the setup's `pwd` printed:

   ```bash
   rm -rf /path/that/pwd/printed
   ```
