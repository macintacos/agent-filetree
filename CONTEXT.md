# agent-filetree

agent-filetree is a terminal file tree that follows a coding agent's session live and
shows what the agent reads, edits and runs. These are the terms its code and docs use.

## Language

### Events

**Activity**: A normalized event saying an agent touched files or ran a command, such as a
read, write, search or commit, with its paths and phase. _Avoid_: Tool event, action

**Activity kind**: Which of six sorts of call an Activity reports: `read`, `write`,
`search`, `shell`, `git` or `other`. `[activity] kinds` lists the ones the feed and the
tree show. _Avoid_: Activity type, category

**Focus**: A normalized event saying which session an agent's UI pane shows, with that
session's root. _Avoid_: Selection, current session

**Gap**: A signal that the tree can't trust its activity and must rescan git: events
between two times were lost, such as during a reconnect, or a commit's files could not be
read. _Avoid_: Disconnect, missed events

**Turn end**: A signal that a root session's turn ended. A call Claude Code still ran then
is taken to have ended. _Avoid_: Turn boundary, stop

**Mention**: A file the user named with `@` in a prompt to the root session, which the
tree reveals. _Avoid_: Attachment, reference

**Reference**: A line of an existing file that the agent named as `file:line` in a reply
in the root session, which `gr` lists. _Avoid_: Link, citation, mention

**Adapter**: The per-agent code that turns one agent's events into Activity, Gap and Turn
end for the core, its prompts into Mentions, and its replies into References. Focus comes
from the agent's Reporter instead. _Avoid_: Driver, integration, connector

**Backfill**: A session family's earlier tool calls and its root session's earlier
References and Turn ends, loaded when the companion focuses the family. The calls are
folded before its live Activity. _Avoid_: History, replay

### Sessions

**Root session**: The top-level session a user started, which every subagent session
descends from. _Avoid_: Parent session, main session

**Session family**: A root session together with every subagent session descended from it.
_Avoid_: Session tree, thread

**Agent's directory**: Where the root session works now, as its calls show it, and where
the tree goes. The session's directory is the one its Focus names, which stays the same
when the agent moves. _Avoid_: Working directory, cwd

### Processes

**Companion**: The agent-filetree process that draws the tree in its own terminal split
beside the agent's UI. _Avoid_: Panel, sidebar, app

**Reporter**: The OpenCode TUI plugin that publishes its pane's Focus to the companion. It
also opens the companion and shows the session's touched-file count in OpenCode's sidebar.
_Avoid_: TUI plugin, bridge

**Pane**: One terminal split running an agent's UI, identified by the id its terminal
multiplexer (such as Rex or tmux) gives it. A companion started with `--pane` follows
exactly one pane. _Avoid_: Window, block, tab

**Manual run**: A companion started without `--pane`; it follows the most recently active
OpenCode root session whose directory is under its root, switching when another such root
starts working. _Avoid_: standalone mode

**Service file**: The JSON file a running OpenCode service writes about itself, with its
URL, version and password, which the companion reads to find it. _Avoid_: Registration
file, config file

**Session file**: The JSONL file of one Claude Code session's Activity, turn ends,
Mentions and References, at `<state>/agent-filetree/claude/<session_id>.jsonl`, which the
hook appends to and the Claude Code follower reads. _Avoid_: Session log, activity file

**Connection state**: Whether the companion hears the agent: for OpenCode, connected,
reconnecting or no service; for Claude Code, following the session file, or waiting while
no session is open or its file doesn't exist yet. _Avoid_: Status, online

### Display

**Badge**: The persistent per-file mark that records what the session family did to that
file: read, edited, created, deleted, committed or pushed. A file keeps one for each of
these that was done to it. _Avoid_: Tag, status icon

**Sign**: The icon that stands for a call or a badge at the right end of a row, in the
feed and in the corner: the tool's while its call's light or glow is on the row, then the
badge's. A row shows up to three, the newest at the edge, and a closed folder shows those
of everything inside it. _Avoid_: Action icon, gutter icon

**Ghost row**: A row whose name is struck through, standing in for a file or folder the
session family deleted, with its signs, or for a file it moved elsewhere in the tree, with
none, until something is back at that path. _Avoid_: Tombstone, phantom row

**This turn**: Everything since the agent's latest turn began, until its next one does.
Only a file changed this turn keeps its badge's colour in its name. _Avoid_: Current turn,
recent

**Resting colour**: The colour a row's icon and name keep while no shimmer lights them:
the badge's when the file was changed this turn, else a file type's for an icon, the
terminal's text colour, or a grey for what recedes: the icon and name of what git ignores,
of a moved file's old row, or of a file deleted in an earlier turn. The row's counts and
age rest in that grey too. _Avoid_: Idle colour, base colour

**Shimmer**: The transient animation on a row while activity on it is live, coloured by
the badge its call leaves, else by its tool's own colour, else cyan: a light that crosses
the row's icon and name, pass after pass, and lifts the ground under them. Each call has
its own, and calls on one row in quick succession have theirs one after another. Once a
call has changed the file, the same light writes the name in, strikes it out, carries it
to its new row or presses on it, once. It stops at once when the call is denied. _Avoid_:
Ripple, highlight, glow (the glow is what stays for eight seconds after it)

**Unfolding**: The rows of a folder that opens coming out from under it, one after
another, while the rows below, or those above, make way. _Avoid_: Expanding (that is the
fold itself), reveal

**Feed**: The list of the agent's recent tool calls, one line each, updated in place as
each call finishes, at the bottom of the companion. _Avoid_: Log, history, timeline

**Outside write**: An edit tool's write, by the root session or a subagent, to a path
outside the session's project, which is the git worktree holding the session's directory,
plus any other worktree of the same repository the agent moves to, or that directory when
it is in no git repository. An outside edit is the call itself, whatever its outcome.
_Avoid_: External edit, outside change (Outside change is already a term)

**Rail**: The line through the feed that one subagent's calls sit on, from its first call
to its last, or on to the newest line while the subagent looks active, labelled once with
the subagent's type. _Avoid_: Thread, track

**Lane**: One of up to three places side by side in the feed's gutter, at the left of the
line, where a rail is drawn. Rails share the third when more subagents work at once.
_Avoid_: Column, swimlane

**Slot**: One of the terminal's 16 ANSI colours, numbered 0 to 15. Views name a slot
rather than a hex value, and `[theme.palette]` can override it. _Avoid_: Palette (Palette
is already a term), palette index

**Cursor band**: The background a cursor row and a pressed control draw on, a tenth of the
way from the terminal's background to its text colour, worked out from the colours the
terminal last reported. Without them both draw in reverse video. _Avoid_: Highlight,
selection, cursor bar

**Inspect**: The page of the call under the feed's cursor: its details, then the current
git diff of its first file or folder, or of the one it moved a file to. _Avoid_: Details
pane (Pane is already a term), popup

**Peek**: The block that unfolds under a file's row: the calls on the file, the lines
around one change, or its first lines, and where they are. The tree cursor passes over it,
and one is open at a time. _Avoid_: Preview, tooltip, expansion

**Page**: The view that gives one file, or one call of the feed, everything but the
footer, or from 100 columns a frame beside the tree. It has its own header and holds the
keys. _Avoid_: Preview, viewer, detail view

**Look**: The page across the whole Rex window, beside the tree at its own width, until it
is dismissed. _Avoid_: Zoom, full screen, Quick Look (a macOS launch)

**Review**: The mode that shows everything a branch changed since its base as one diff,
beside a list of the files, for the user to comment on. Its comments go to the agent
together. _Avoid_: Diff mode, code review (what the user does in it)

**Base**: The commit a review and a diff view compare the work tree with: where the branch
left the one it was created from, or the default branch, else the last commit. _Avoid_:
Target, merge base (one of the ways to find it)

**Comment**: What the user wrote in a review about a line, a range of lines or a whole
file. It is a **draft** until saved, and a submission takes only the saved ones. _Avoid_:
Note, annotation

**Comment type**: What a comment asks of the agent: feedback, an issue, a question or a
nit. The user picks it, and the submission names it. _Avoid_: Label, severity

**Suggestion**: Code that a comment holds beside its words, for the agent to put in place
of the lines the comment is about. Empty code asks it to delete them. _Avoid_: Patch, edit

**Submission**: Pasting every saved comment, with its file and lines, into the agent's
prompt, which takes them out of the review. The user still sends the prompt. _Avoid_:
Send, publish

**Viewed**: A file the user marked as read in a review. It stays so only while its diff is
the same. _Avoid_: Reviewed, done

**Trail**: The calls the agent made on one file, oldest first, each as a glyph and an age,
on the first row of its peek and in its page's header. _Avoid_: History, log

**Diff view**: A peek or a page showing the git diff against the base of its node — a
file's, or every changed file's under a folder — in place of its contents. A node that
changed since the base opens in it, and any other node in the file view. `d` switches the
node on screen between the two. _Avoid_: Diff mode, diff pane (Pane is already a term),
git view

**Active region**: The tree, a page or the entered feed, whichever the Move keys act on.
_Avoid_: Focus (Focus is already a term), active pane, current window

**Header**: The companion's top row: the project's name, the branch or detached HEAD, its
commits ahead of and behind its upstream, and the count of changed entries. While the
pointer is on it, the toggles take the branch's place. _Avoid_: Title row, branch row
(though `[branch_row] upstream` keeps the name), title bar

**Project**: In the header, the git worktree holding the tree's root, or the root itself
outside git. Outside writes are judged by the session's project instead, which stays with
the session when the user roots the tree elsewhere. _Avoid_: Repo, workspace

**Toggle**: One of the five clickable glyphs in the header, which runs a key action and
shows its state. _Avoid_: Button

**Hint**: The text a control shows while the pointer is on it, saying what a click does
and its key: under the header for a toggle, in place for the corner. _Avoid_: Tooltip, tip

**Corner**: The icon at the footer's right end, which opens and closes the feed, the signs
of the turn's last four calls, and the words before it: what the agent is doing, or where
its file is while that is off screen. _Avoid_: Status line, badge (Badge is already a
term)

**Details**: The tree's Modified, Lines and Size columns, less any that `[tree] columns`
leaves out. `I` shows or hides them together. _Avoid_: Metadata

### Tree

**Git status**: A path's state in git as the Git column shows it; a folder shows its
strongest entry's. _Avoid_: VCS status

**Folder scan**: The background count of a folder's total bytes and lines. It skips
gitignored files, `.git/`, `node_modules/` and `target/`, and shows blank when the folder
can't be listed or after three timed-out tries. A visible file is scanned the same way,
for its own bytes and lines. _Avoid_: Folder walk, du

**Reveal**: Opening every folder above a path so its row shows, as activity, search and
Mentions do. For activity and Mentions, each closed folder opens to the touched or named
files alone. _Avoid_: Jump, focus (Focus is already a term)

**Hidden name**: A file or folder name the tree leaves out of its rows, with everything
below it. A name is hidden when `[tree] ignore` lists it, or when it starts with a dot and
`H` or `[tree] show_dotfiles` has turned dotfiles off. _Avoid_: Ignored file (that means
git-ignored, which the tree dims)

**Name search**: The `/` prompt's search over every file and folder name under the root,
folders not yet opened included and hidden names left out; `n` and `N` reveal its matches.
_Avoid_: Find, filter

**Outside change**: A change to a file or folder under the root that the companion learns
of from the filesystem rather than from an agent's activity, such as an edit in another
shell, a build's output or a git checkout. _Avoid_: External change, file event

**Shown folder**: The root, or an expanded folder whose ancestors are all expanded: a
folder whose listing shows as rows, unless its name or an ancestor's is hidden, and the
only folders the companion watches for outside changes. _Avoid_: Open folder, visible
folder, watched folder

**Mark**: A path the user picked in the tree with the mark keys or the mouse, kept until
cleared; yank copies the marked paths, and the context send and the prompt paste act on
them. _Avoid_: Selection, bookmark

**Recent folder**: A folder the jump picker offers under `zi` to root the tree at, ranked
by zoxide when it is installed, otherwise by the root history. _Avoid_: Bookmark

**Root history**: The companion's own file of the root it started at and the folders
picked under `zi`, most recent first, which ranks recent folders when zoxide lists none.
_Avoid_: Record, recents

**Context**: The paths `a` sent to the focused session: the marked paths, or else the
cursor row's. For OpenCode, the instructions entry under the key `agent-filetree`; for
Claude Code, the Context file the plugin's mod adds to each turn's system prompt. The
agent sees it from its next turn, and `gc` removes it. _Avoid_: Attachment, selection

**Context file**: The file holding a Claude Code session's Context and the companion's
pid, at `<state>/agent-filetree/claude/<session_id>.context`; the companion writes it and
the plugin's mod reads it. _Avoid_: selection file

### Keys

**Key action**: Something the companion does when its keys are pressed, such as quit. The
feature module that does it registers it with its default keys, and the config file can
remap it. _Avoid_: Command, shortcut

**Count**: Digits typed before a key action's keys, which repeat it or target a row, as in
`5j` or `10G`. _Avoid_: Repeat, prefix

**Palette**: A list under the header with a filter line and a cursor, which runs the row
it picks. The keys sheet, on `?`, lists every key action, or in a review the ones that
work there, the `g/` palette lists a content search's hits, and the jump picker lists
recent folders under `zi`, the files of outside writes under `go`, or References under
`gr`. _Avoid_: Help overlay, cheat sheet, help screen

**Launch**: Opening the node under the cursor outside the companion: in the editor, in a
pane floating over the window, in a shell in a Rex split below it, with the default app,
or in Quick Look. _Avoid_: Open (the `l` key action), external open
