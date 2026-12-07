# End-to-end check

A hand check of the whole companion against a real OpenCode session on a scratch repo. Run
it before merging a stack of changes, and after a change to the adapter, the plugins or
the event loop. Each section says what to do, then what to look for.

It runs against your own OpenCode service, so only a person runs it: `AGENTS.md` forbids
coding agents from touching the shared service.

## Before you start

- Install the companion and register both plugins, as the README's Install and Register
  the plugins sections say. Restart your OpenCode service so it loads the guards plugin.
- Set the reporter's `autoOpen` option to `true`, as the README shows.
- Work in a Rex pane, because the companion opens in a Rex split. Outside Rex, `/filetree`
  only shows the toast "The file tree needs Rex for now: run OpenCode in a Rex pane."
- Use a model that can call tools. The patch step also needs a model whose tool set
  includes `patch`; skip that step if yours doesn't.

## Set up a scratch repo

Run this in the Rex pane you will run OpenCode from, because later steps use `$scratch`.
Note the path it prints, so you can remove it by hand if you lose the shell.

```bash
scratch="$(mktemp -d)"
echo "$scratch"
git init --bare "$scratch/remote.git"
git init "$scratch/repo"
cd "$scratch/repo"
mkdir src
printf '# Scratch\n' > README.md
printf 'fn main() {\n    println!("hello");\n}\n' > src/main.rs
printf 'first draft\n' > notes.txt
git add .
git commit -m "Seed the scratch repo"
git remote add origin "$scratch/remote.git"
git push -u origin HEAD
```

## Open: auto-open, /filetree and the keybind

1. Run `opencode` in `$scratch/repo`. Look for: the companion opens one split, to the
   right about 30% wide, without focus, rooted at the repo. Its header shows the session's
   short id, the connection to OpenCode and OpenCode's version.
2. Type `/filetree`. Look for: the split closes. Type it again, and it opens.
3. Press `<leader>d` (`ctrl+x`, then `d`). Look for: the split closes. Press it again, and
   it opens.
4. Run "Toggle file tree" from OpenCode's command palette. Look for: the split closes, and
   opens on the next run.

## A subagent run

Ask: "Use a subagent to read README.md and src/main.rs and summarise them." Look for:

- the subagent's feed lines tagged with its type, or `subagent`;
- the feed's title rule showing `1 active` and the subagent's call count;
- the files it reads shimmering.

## Edit, write and patch

The `edit` and `write` tools show as `edited`, even for a new file. A `created` line comes
from a patch that adds a file, and a `deleted` line from a patch or a shell `rm` that
removes one.

1. Ask the agent to change notes.txt and to create src/lib.rs with its write tool. Look
   for: an `edited` line for each, and a badge on both files.
2. Ask: "Delete notes.txt with rm." Look for: a `deleted` line, and notes.txt left as a
   dimmed ghost row with the deleted badge.
3. With a model whose tools include `patch`, ask for one patch that changes README.md and
   adds src/util.rs. Look for: one feed line per file, `edited` for README.md and
   `created` for src/util.rs, both badged.

## A shell commit and push

Ask: "Commit everything with the message 'Scratch changes' and push." Look for:

- `committed` and `pushed` feed lines;
- the footer showing the agent's last git command and its result;
- the branch row's ahead count back to zero after the push;
- the git status letters clearing.

## A guard denial

1. Expand `src`, move the cursor to src/main.rs and press `x`. Look for: the row's lock,
   and `1 guarded` in the footer.
2. Ask the agent to add a comment to the top of src/main.rs. Look for: the edit denied,
   the row flashing, and a `denied` feed line with the guards plugin's reason.
3. Press `x` again to unguard it.

## Send to the agent

1. Mark README.md and src/lib.rs with `v`, then press `a`. Look for: `context: 2 files` in
   the footer, after about a second.
2. Ask: "Which files did I attach?" Look for: the agent naming both.
3. Press `A`. Look for: the context count leaving the footer.

## Name and content search

1. Press `/`, type `main`, then press Enter. Look for: the cursor on src/main.rs. `n` and
   `N` move between matches, and `<C-r>` switches the prompt to a regex.
2. Press `g/`, type `println`, then press Enter. Look for: the hits list. `l` on a hit
   reveals its file and opens the preview at that line.

## Preview and diff

1. On README.md, press `l`. Look for: the preview. Press `P` to hide it, and again to show
   it.
2. Ask the agent to add a line to README.md without committing it, then press `d` on
   README.md. Look for: its git diff. `d` again returns to the file.
3. Ask the agent to add a line to src/lib.rs without committing it, then press `d` on
   `src`. Look for: the folder's diff.
4. Press `<Tab>`. Look for: the keys moving between the tree and the preview.

## Open in nvim

1. On src/main.rs, press `e`. Look for: nvim opening the file in a Rex split below the
   companion.
2. Quit nvim. Press `l` to show the preview, `<Tab>` to enter it, move to line 2, and
   press `e`. Look for: nvim opening at line 2.
3. Back in the tree on src/main.rs, press `t`. Look for: a shell in a split below, in the
   file's folder.

## Clean up

Quit OpenCode, set `autoOpen` back if you changed it, and remove the scratch directory:

```bash
rm -rf "$scratch"
```
