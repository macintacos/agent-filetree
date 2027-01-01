# agent-filetree design patterns

*Audience: coding agents changing how agent-filetree looks, moves, or reads, and the
people who maintain its design direction.*

Each pattern names the module that builds it. Build a new element by extending that
module's pattern, so the companion keeps one way of doing each thing. Module paths are
relative to `crates/agent-filetree/src/`. [`docs/reference.md`](../docs/reference.md)
lists what each key and click does, and [`docs/behaviour.md`](../docs/behaviour.md) says
how each part behaves; this file says how the result looks and why it gives way as it
does.

From top to bottom, the pane holds the header, the row with the root's path and the
switch, a blank row, the tree, the activity feed while it is open, the row of hints, and
the footer. The blank row needs a pane of 24 rows, and the hints one of 16. On a
touchscreen the [buttons](#buttons-on-a-touchscreen) come right under the header. A page
covers the header, the buttons and the tree.

The widths in this file count the pane's columns. The code measures the text area, which
is two narrower, because the pane's first and last column hold no text.

## Tree rows

`ui/tree_view.rs` builds each row, left to right:

1. **Indent.** One cell a level in a pane under 44 columns, and two from 44.
2. **Icon.** A folder's, open or closed, in blue, or a file's type icon in its type's
   colour (`TreeView::type_icon`). It never gives way to another. The agent's work
   recolours it: the light's colour until the glow is gone, then the badge's while the
   change is of this turn. At rest, the icon is `Ink::Dim` for what git ignores, a moved
   file's old row, and a file deleted in an earlier turn.
3. **Name**, in the text colour unless the agent changed the file this turn. A name git
   ignores is slanted and `Ink::Dim`. A deleted file's name is struck through, and
   `Ink::Dim` once the turn that deleted it is over. A moved file's old name is struck
   through and `Ink::Dim` from the start.
4. **Right end.** Each row fills its own, with no columns. In order: the line counts
   (`+4 −9`), or a word in their place, such as `conflict` or the letter of git's status,
   then up to three signs of what the agent did (`TreeView::signs_of`), then a mark's
   check. Beside a name in `Ink::Dim` the counts, the age and the quiet words are
   `Ink::Dim` too, and they come forward to `Ink::Quiet` with it.

The signs have the newest at the edge, so it stands in one column down the tree, and the
older ones recede before it, as in the footer's corner. Each takes two cells, as an icon
at the row's start does, because the next sign or the row's rounded end would cut off an
icon drawn wider than its cell. There is one for each kind of thing done, so ten edits are
one pencil. While a call's light or glow is on the row, its tool's sign stands for what it
does. A closed folder's signs cover everything inside it.

`TreeView::facts` ranks what the right end says, and `ui/tree_view/right_end.rs` fits it:
a fact shows only while the name still fits beside it. The older signs give way first,
then the counts or the word, then the newest sign and the check. When the name alone is
too long, one glyph still shows, the last of them to give way. `ui/tree_view/name.rs` cuts
a name that is still too long in its middle, so its end and extension stay. From 58
columns the right end stops moving out, so the facts stay near their names.

The row under the cursor or the pointer says one more thing when it shows no counts or
word: `ignored`, `untracked` or its age. While a call runs on a row, or inside a closed
folder, the call's seconds take the place of the age, in cyan, unless the call is on an
ignored file and git doesn't ignore the folder.

`I` shows size, lines and age as columns, for the pane widths that hold them. They start
hidden. The count of a file over `[tree] long_file_lines` is bold, in `Ink::Quiet`.

When something other than `j`, `k` or a scroll moves the cursor, `App::show_folder` in
`app/navigate.rs` brings the row of the file's folder on screen too, when both fit. A file
name alone doesn't say which `mod.rs` it is.

## Row states

| State | Icon | Name | Ground |
| --- | --- | --- | --- |
| a call is running | its own, in the light's colour | bold, shimmering | none |
| a call ended in the last eight seconds | its own, the light's colour fading out of it | as its state | a glow that fades |
| counts what a folder opened for the agent leaves out | none | `Ink::Dim`, as `12 more` | none |
| changed this turn | its own, in the badge's colour | the badge's colour | none |
| read, committed or pushed, or changed in an earlier turn | its own, in its type's colour, or `Ink::Dim` if deleted | the text colour, or `Ink::Dim` if deleted | none |
| moved away | its own, `Ink::Dim`, and no signs | struck, `Ink::Dim` | none |
| cursor, while the tree has the keys | as its state | bold, in the text colour if it recedes | `Band` |
| its menu is open | as its state | bold, in the text colour if it recedes | `Open` |
| cursor, while a list, the feed or another pane has the keys | as its state | as its state | `Hover` |
| under the pointer | as its state | as its state, in the text colour if it recedes | `Hover` |
| pressed | as its state | as its state | `Band` |
| marked | as its state | as its state, with a check | `Hover`, and `Band` under the pointer |
| matches the search | as its state | the matched letters underlined | a lighter patch |

`ui/ground.rs` puts a `theme::Ground` under what a view has drawn. `ground::lay` makes the
band bold, and `ground::tint` leaves the weight of the text to the view, as the tree
needs. When the terminal reports no colours, the band is reverse video and a hover is an
underline.

`ground::draw_ends` runs each ground three quarters of a column into the pane's first and
last column, so that no text touches its edge. The header, the footer, the feed and the
lists line up with the rows.

A ground has slightly round corners where the terminal shows pictures (Kitty graphics),
and square ones elsewhere. `corners.rs` lays a small picture over the cell of each. To
round a new ground:

- **Whole rows in an area:** `ground::draw_ends` rounds each run of rows lit alike, so
  marked rows that touch are one shape.
- **A row with what opened from it:** `ground::round_card`, as for a menu and a peek.
- **Anything else:** `App::round`. Call `App::cover_rounded` first when it hides a round
  ground, but not when it lies inside one, as the menu's picked item does.

A diff's tinted lines, and the small controls in a header, a footer or a frame's title,
stay square. On a touchscreen, those in the footer and in the header of a page over the
tree lie on round grounds, as [Buttons on a touchscreen](#buttons-on-a-touchscreen) says.

Where its corners are round, a ground also has a little room above and below its text.
`ground::spread` draws each ground in `App::rounded` that has `Sides::Out` on into the
rows beside it, under their text. `ground::draw_ends` and `ground::round_card` set those
sides, and a ground you pass to `App::round` yourself sets its own. One with
`Sides::Flush`, such as a menu's picked item, stays in its own row. Two lit rows that
touch have no room between them. An edge whose own row is not lit has none either, such as
the top of a peek whose file the cursor has left.

## Touch motion

`ui/tree_view/light.rs` draws the light on a touched row last, over everything else in the
row. It changes the ground and the letters, never the layout. Only a moved file leaves its
row, for as long as it flies.

- **The shimmer** is a soft light, six cells to each side of its middle, that crosses the
  icon and name at one speed whatever the name's length. The row's letters take the call's
  colour, in bold, as it arrives. The first pass always finishes, unless the file is new,
  deleted or moved and its own motion, below, takes its place, so a quick call is still
  seen. After the first pass the light fades where it is when the call ends, and the name
  settles into the colour it rests in.
- **Every call has its own light.** On one row they start `NEXT_LIGHT` apart, so a read
  and the edit right after it are two lights and not one. None waits longer than
  `LIGHT_WAITS`: past that they run together, because a light that comes long after its
  call says something false. A light starts when its row can first be seen, not when the
  call was reported, so a folder that opens or a pane that comes back doesn't cost it.
- **The glow** stays on the ground where a light has been and fades over eight seconds, so
  the files of the last few calls are lit together. The icon keeps the light's colour as
  long. The row's last cell stays unlit, so a round end keeps its ground.
- **A new file** is written in: a narrower light goes along the row once, and the letters
  it has yet to reach aren't there. The glow stays for a moment and fades.
- **A deleted file** is struck out by the same light, from the last letter back to the
  first. Its row shows no strike ahead of the light.
- **A moved file** flies. `ui/tree_view/flight.rs` draws its type's icon and its name,
  whole and lit, over the row it passes, and lights the first two columns of the rows
  behind it as they cool. Its name waits in the new row, faint, and is lit whole as the
  file lands. The old row is struck and dim at once, with no signs, because the file isn't
  gone. The created colour carries it, because its new row rests in that colour.
- **An edited file** is pressed: once the light has crossed it and git's count is there,
  the whole name glows at once. The press never takes the crossing's place, because the
  crossing is what says that an edit happened. The glow is stronger for a bigger edit,
  never longer, so a run of edits keeps one rhythm. An edit that leaves git's added and
  deleted counts as they were, or whose light another call's has followed, gets only the
  shimmer. A closed folder is pressed in the same way when an edited or created file
  inside it changes the folder's count.
- **A count** runs up in the call's colour, in bold for a big edit, and each digit keeps
  its place. A side that counts nothing yet is blank.
- **Files that change together** take turns from the top down, so one light still runs
  down the tree. Moves don't fly together, because two names in flight can't both be
  followed.
- **Two calls at once on one row** both draw, the newer on top.
- **Cyan** marks a call that leaves no badge and whose tool has no colour of its own, or
  has the text colour: a search, a shell command that only runs the files it names, such
  as `sh check.sh`, a tool the companion doesn't know, or a call that failed. A shell
  read, in-place edit or delete takes its badge's colour, as the agent's own read and edit
  tools do.
- **A folder opens to the touched files alone.** `Tree::sift` lets them through, joins
  folders that lead to one place into one row, and counts the rest in a last row. A call
  that reads, changes or commits files opens the folder of each, even when it fails. Any
  other call opens those of its first ten. A folder that stays closed shimmers itself.
- **A shared row closes whole.** Closing it closes every folder on it, so `crates/core`
  becomes `crates`, which then opens to everything in it. The row that counts the rest
  counts only what the last folder on the shared row leaves out. Copying, giving to the
  agent and naming in the prompt skip that row, because it stands for no file.
- **A file that changes on disk** while a command runs is lit as that command's
  (`app/on_disk.rs`), opens its folder, and takes no badge.
- **A gitignored file** opens nothing. Its call lights the nearest ignored row that
  already shows, its own or a folder's above it, at `QUIET` of a light's strength, because
  the row itself recedes. The ignored row's signs recede too, and its name keeps no hue. A
  closed folder that git doesn't ignore stays dark for the file (`ShownTouches::on_row`).
  `zg` gives such files the same light as any other.
- **A commit of several files** starts each row a little after the row above
  (`app/cascade.rs`), so one light runs down the tree.
- **A denied call** loses its light at once, first pass included, so a refusal never looks
  like work.
- **Without the terminal's colours, or with `NO_COLOR`,** the name is bold and an
  underline three letters wide moves along it, for the call's usual pass. A changed file's
  row gets the same and no more: its name is whole and its count final from the first
  frame. With `[shimmer] enabled = false`, not even the bold and the underline show.

## A folder that opens

`app/unfold.rs` brings the rows of a folder that opens out from under it over 280 ms, fast
and then slower, whoever opened it. The rows below make way, and the first new row shows
in the first frame, so the user sees at once that the key worked. Each row starts faint in
its folder's icon column and slides to its indent, so it reads as coming out of that
folder.

- **When the agent's call opens it**, the folder's icon and name light whole in the call's
  colour, as strongly as the light on a file, and fade as the last row settles
  (`draw_opening` in `ui/tree_view/light.rs`). The file's own light starts as its row
  comes, so the eye goes from the folder to the file. A folder the user opens gets no
  light unless a call is at work inside it.
- **Several folders at once** each open in their own place. More than `FOLDS` runs of new
  rows, as when a filter ends, come up where they stand, because so much moving at once
  says nothing.
- **The row the view holds in place** stays, and the rows above it make way instead.
- **The user comes first.** A scroll, or the cursor on a row that has yet to come out,
  ends the moving at once.
- **A folder that closes** goes at once, because what it hid is no longer of interest.
- **A deleted file's row and a file in flight** are left out, because each has a motion of
  its own.
- **Without the terminal's colours, or with `NO_COLOR`,** the rows come out one by one at
  full strength. With `[shimmer] enabled = false`, they are all there at once.

## A tree on a new root

When the tree goes to another folder, `raise` in `ui.rs` brings its rows up. Every row
starts at a quarter of its strength and rises to its resting colours, each a little after
the row above, so the change runs down the tree. The names are faint but present from the
first frame, and pass below the 4.5:1 floor for part of the 360 ms
([`exceptions.md`](exceptions.md)). No row moves, and the grounds stay as they are. The
header and the root's path are at full strength at once, because they say what changed.
Without the terminal's colours, with `NO_COLOR` or with `[shimmer] enabled = false`, the
rows are at rest from the start, and only the header and the path say it.

## A jump

When the view or the cursor goes more than a row in one step, `app/glide.rs` draws both on
their way there over 150 ms, fast and then slower. The first frame is already part of the
way, so the user sees at once that the key worked. Another jump sets out from where the
tree is drawn.

- **A single step** of `j` or `k` shows at once, because it is pressed over and over.
- **A row held in place** as others come or go stays still, and a new height of the tree
  shows at once.
- **The wheel** has its own way to rest; see [A scroll](#a-scroll).
- **A finger on a phone** moves the cursor directly, one row for each it crosses, with
  three rows shown past the cursor.
- **A long jump** crosses one screen of rows at most.
- **A click** goes to the row drawn under the pointer, even during a glide.
- **With `[shimmer] enabled = false`,** nothing glides.

## Scrolling to the agent's work

When none of the agent's newest work is on screen, `app/agent_scroll.rs` scrolls the view
to it. `app/glide.rs` draws it on its way over 240 ms, on a jump's curve. The cursor stays
on its row, off screen if need be.

- **It stays with the files it shows** until their lights have been out for a second. The
  glow that is left doesn't keep it.
- **A file being worked on keeps its line** as folders open around it, before the cursor's
  row does, because the view is to stay with the files being worked on. Once the tree is
  the user's, the cursor's row goes first.
- **It goes to the newest work,** and never back to files it missed.
- **It puts the files in the middle,** under their folder's row, with at least two rows
  around them where they fit. Files it has already shown have no part in where it goes.
- **The user comes first.** Once they press a key, click or scroll in the tree, it waits
  until they leave the pane or press `f`, as a move to the agent's directory does. It also
  waits until two seconds after the pointer last moved over the tree.
- **The corner points the way** to work off screen in the meantime.
- **What git ignores** neither moves the view nor keeps it.
- **With `[shimmer] enabled = false`,** the view goes there in one step, and stays until
  four seconds after the last call on a file it shows.

## A scroll

A turn of the wheel scrolls one row, because Rex sends one for each row that a trackpad's
fingers cross. During a fast scroll of the tree or a page, `app/glide.rs` draws the view a
few rows short of where it rests. It closes that distance about 0.2 seconds after the last
turn, fast and then slower.

- **A fast scroll** is one whose turns come quickly enough to add up to a row or more
  still to show. No constant sets the speed.
- **A slow scroll** shows each row at once, because less than a row is left to show by the
  first frame.
- **The tree's cursor** stays on its row, and the row under the pointer lights up as it
  comes.
- **A page's cursor** stays on its row until the edge of what is drawn reaches it, then
  stays at that edge.
- **Rows that come or go** during a fast scroll don't cut it short.
- **Anything else that moves the view** shows at once, or glides from where the view is
  drawn.
- **The feed, a list and a finger's swipe** show each row at once.
- **With `[shimmer] enabled = false`,** every scroll shows each row at once.

The light on a row the agent touches, what it does to a changed file's row, a folder or a
menu opening, a tree on a new root, a jump's glide, a scroll to the agent's work, a fast
scroll's slowing and a change in the corner are the only animations. Nothing else moves
unless the user moves it, apart from counts of seconds.

## Header

`ui/header.rs` draws one row: the project, the branch, and at the right end `5 changed`,
or `±5` where the words don't fit, with `⇡1 ⇣2` when the branch and its upstream differ.
The project is in the default text colour, and the rest is `Ink::Quiet`. In a linked
worktree the project is the main checkout's folder name, because the worktree's own folder
mostly repeats the branch. The project keeps its name wherever the tree is in it.

`header::draw_place` draws the row under the header, which says where in the project the
tree is. A root inside the project shows its path there, such as `crates/core`, in the
default text colour, and keeps the blank row between it and the tree. It has no folder
icon, because with one it read as the tree's first row. A pane too short for the blank row
still shows the path. At the project's top the path takes the blank row, and only once the
row of the cursor's folder has scrolled off. The way from the root to that folder is
`Ink::Quiet`. A path too long is cut from the left. When not even its last name fits, the
whole path is cut from the right instead.

`ui/switch.rs` draws the switch at the right end of that row, once the agent has touched a
file: `all  touched 5  T`. The side in force is bold, the other `Ink::Quiet`, and the key
in the accent. `touched` takes the accent too while it is in force, because the tree then
hides files. The path keeps ten cells, so a narrow pane shows the side in force alone, and
a press on it switches. A pane under 16 rows gives the switch a row only while the tree is
cut.

What gives way in the header, in order: the words of the right end, the right end, the end
of the branch, the branch, and last the end of the project.

While the pointer is on the header, `ui/toggles.rs` draws five toggles in place of the
branch: sort, folds, auto-collapse, keeping a peek open, and details. Each is three cells
wide. The row below says what a click on the pointed one does and its key, such as
`collapse every folder zM`. With the pointer beside the toggles, that row says what the
header had to cut, then the last git call. The toggles leave with the pointer, on a key,
when the pane loses the focus, or three seconds after the last mouse event. Where a
touchscreen shows the buttons, the header keeps the branch. In a pane too short for them,
a tap on the header brings up the toggles in it.

## Buttons on a touchscreen

On an iPhone or an iPad (`App::is_on_touchscreen`), a finger can't rest on a control to
bring it up or to light it. So the controls show at all times, on the ground a mouse's
hover would give them (`Ground::Hover`).

`toggles::draw_bar` draws the five toggles as buttons under the header, two rows tall,
with a blank cell between them. They share the width of the text. Each has the toggle's
icon over one short word: `sort`, `fold` or `open`, `auto`, `peek` and `info`. The icon of
a switch that is off is faint, and its word is `Ink::Dim`. A pressed button steps up to
the menu's ground. After a tap, the row below the buttons says what the next tap does, as
it does for a pointer.

What gives way: under 26 columns the words don't fit, so the icons stand alone, and a pane
under 12 rows has no buttons. A list covers the buttons. A search with no results yet
draws under them.

`ground::raise_control` puts the same ground under `?`, the corner's icon, the switch,
each hint, and the chevron and `⤢` of a page over the tree, with a blank cell at each
side. A hint is its words alone there, such as `fullscreen`, with three cells between two,
because there is no key to press. These stay one row tall, so `App::nearest_control` lets
a tap up to three cells beside one, or one row above or below it, press it. One that lands
on the tree or a peek still presses the control. One on a line of the feed or on a button
does what that says. In a page's header the `⤢` wins over the way back.

## Hints

`ui/keys.rs` draws a row of hints, each a key in `HELP_KEY` and what it does in
`Ink::Quiet`, two cells apart: `h back  space fullscreen  w next file`. `app/key_hints.rs`
says which, the most useful first, for each place:

- **Above the footer**, for whatever has the keys. It is there in every pane of 16 rows or
  more, unless `[footer] key_hint` is off, and blank while a list, a menu or a prompt has
  the keys, so the tree never jumps.
- **On a peek's last row**, for its file.
- **Under a look**, at the right end of its line.

Name four or so, in one to three plain words that say where the key leads, not what it is
called: `next file`, `to the tree`. Leave out a key that would do nothing now. Leave out
`]c next change` once the page has no change below its cursor, or the peek shows the
file's last, because `]c` then goes to the next file, as `w` does. The words are the same
as the keys sheet's and the menu's for the same thing, so a look is `fullscreen` in all
three.

In Rex, wherever the keys are on a file, `e edit` is among the first four. In a review it
is right before `back`, which a 34-column pane drops from the diff once a comment is
saved. A peek's last row names the keys for its own file, whatever has the keys, and a
click there takes the keys to that file first.

What gives way: the hints after the fourth, then the long words for short ones, such as
`full`, then the last hints. Under the pointer a hint takes `Hover`, as every control
does, and a press runs its key.

## Footer

`ui/footer.rs` draws the help key, `?`, then the counts joined by middle dots, such as
`2 marked · 1 outside`. Over a page, the line the cursor is on comes before them, as in
`?  line 8`. `no file events` in `WARNING` comes before the counts while the file watcher
is silent. Whole facts drop from the right when they don't fit. Over the tree the corner's
words shorten before a fact drops, and over a page the facts go first. A notice takes the
place of both: `Ink::Quiet` for news and red for a key that could not act. Keep a notice
within 23 cells, so that it shows whole at 28 columns. While the user types a search, the
prompt has the whole row. A search kept with `<CR>` shrinks to its text and count, such as
`/ses 4`, in the help key's place.

## Corner

`ui/corner.rs` draws the right end of the footer: one icon in the last column, which opens
and closes the activity, and words beside it only for what the tree can't show. Before the
words stand the signs of the turn's last four calls, the newest last and each older one
fainter. They show while the turn lasts, unless the words are about trouble or a file off
screen. The first state that holds wins:

| State | Words |
| --- | --- |
| the keys sheet is open | `press one to run it` |
| the pointer is on the icon, or on words that have no click of their own | `show activity` or `hide activity`, and its key |
| the activity is open | none |
| no agent, or it has exited | `waiting for Claude Code`, `Claude Code has exited` |
| OpenCode's service is down, or being found again | `OpenCode isn't running`, `reconnecting to OpenCode` |
| a call failed in the last five seconds, or the last call did | `cargo test · exit 101` |
| a call runs on a file off screen | the arrow, badge and name of its file, and `f` |
| a command or an MCP tool runs | `cargo nextest run`, and from two seconds `· 14s`, then `· 1 subagent` |
| the agent is working | none, or `2 subagents`; the icon turns cyan |
| the turn ended, and the user has not acted since | `4 files changed  w` |
| the agent has made no call yet | `Claude Code ready`, or its version and `untested` |
| the agent is idle | none |

A failure gives way to a command or an MCP tool that starts after it. Words that name a
call stay for at least 1.5 s, so they can be read. A click on them opens the activity at
that call, and a click on the other words does what they say. Red is for the failure
alone. The words fall back to shorter forms, then the signs go, then the words; the icon
stays. The icon never moves, so a second click undoes the first.

`app/corner_motion.rs` takes the corner from one state to the next in 150 ms. What is new
comes up from the ground in place. A sign that stays slides over, by one slot at most,
from behind what is new, and turns to its new colour. The seconds, a resized pane and the
pointer's hint change at once.

An open page changes none of this, so the corner still says what the agent does. The file
the agent works on has no arrow there, because no row shows to point at, and no words when
the page is that file's own.

## Activity feed

`ui/feed.rs` draws a bare rule, then one line for each call, newest at the bottom: the
glyph, the name, the side text and the age. The glyph is the sign of the call's tool. It
says what happened instead when the tool has no sign, and for a commit, a push or trouble.
It takes the badge's colour, or the tool's own when the call leaves no badge. While the
call runs it is in the tool's own colour or cyan, and it is red when the call failed or
was denied. There is no verb.

- **Name:** the last part of the path, a command from its start, or a commit's subject. A
  path or a command too long loses its middle, as in the tree, and a subject its end,
  because it is a sentence. The running call's name is bold.
- **Side text:** the first that applies of the trouble in red (`denied`, `exit 101`), the
  subagent's type, and the parent folder, cut at a slash from the left. The type shows on
  the subagent's first line on screen with room for it, unless the rule already names it.
- **Age:** at most three cells, from `<1m`. A running call counts its seconds, in cyan.
- **Rule:** cyan while the feed holds the keys. It carries words only when they say
  something, such as `general-purpose` for a lone subagent, `2 subagents` or
  `2 outside edits hidden`.

With no line to draw, the body reads one quiet text: `No activity yet`,
`Only outside edits, hidden`, or `Only other kinds, hidden`.

`ui/lanes.rs` works out the gutter, which shows only while a subagent's line is on screen.
Each subagent has a rail: `╭` on its first call, `├` on the next, `│` past calls that
aren't its own, and `╰` on its last. The gutter holds one lane under 42 columns, two under
62 and three from there. A subagent that finds every lane taken shares the last.

The feed takes at most a third of the rows, up to `feed.height`, until the user drags its
rule or resizes it with a key.

## Peek

`ui/peek.rs` draws a few lines of a file under its row: the change the agent made, or the
start of a file with none. It lies on the terminal's own background, so code has the
colours it has in an editor. A line in the accent down column 0 joins it to its row, and
turns in at the last one. The file keeps its icon, because only a folder's icon changes
when it opens.

The peek folds while its row's menu is open, and while its page is in a frame beside it.
Going back from a page to a changed file's peek always shows the diff, at the change
nearest the line the page was on.

A peek takes a third of the tree's rows, at least 4 and at most 12, and fewer when it has
less to show. The cursor passes over it. Its rows, from the top:

1. **Trail**, from `ui/trail.rs`: the calls on the file, oldest first, each as its glyph
   in its feed colour and its age in `Ink::Quiet`. A running call reads `now`, in cyan.
   The oldest calls leave first. Peeks under 6 rows leave out the trail and the trouble.
2. **Trouble:** why the last call was denied or failed, in red, such as
   `Permission denied: edit`.
3. **Code:** the sign beside the line and the code two columns on, indented as on a page.
   A changed line's ground starts at its sign. A long line is cut with `…`, because a peek
   shows what changed and the page shows all of it.
4. **Place**, in `Ink::Quiet`: `line 41 · 1 of 2 changes`, or `81 more lines`.
5. **[Hints](#hints):** `↵ page  space fullscreen  h close`. A peek under 6 rows leaves
   them out. The place then ends with the enter key's glyph, because a click anywhere on
   the peek opens the page, and with the control that gives the file the whole window.

## Page

`ui/page.rs` draws a file over the header and the tree, with no frame. Its rows from the
top:

1. The back chevron, the bold name, and at the right end the line counts and the file's
   place among those the agent changed, as in `+4 −9  3/6`. The row goes back, apart from
   the control at its end.
2. The folder, then the trail, then any trouble.
3. A blank row, then the file or its diff. After its last line come the key and name of
   the next changed file, with its own counts and place.

The first file opened is read at once, and a file opened within `PREVIEW_PAUSE` of another
waits for the cursor to rest, so a held key reads only the first and the last.

A step to another file keeps the old page, header included, until the new one can draw
whole, so nothing blanks. After 200 ms the new header shows over a quiet `loading…`.

A page with fewer than 16 rows of its own keeps only the first of the header's rows. The
activity opens under a page as it does under the tree, and whichever of the two lacks the
keys keeps its cursor on `Hover`.

The companion draws every diff itself, with `ui/code.rs`. A page is wide from 60 columns
of text, which is a pane of 62 columns over the tree, and more for a frame beside it. A
peek shares the sign, the ground and the syntax colours:

- **Sign:** `+` or `-` in green or red, in column 0, or after the numbers on a wide page.
  The code starts two columns after it.
- **Ground:** `Ground::Added` or `Ground::Removed`, which the cursor's band steps over.
  Where the terminal reports no colours, the code is green or red instead.
- **Code:** in its syntax colours, on every line, so that a changed line still reads as
  code.
- **Hunks:** a blank row, then where the change is, in `Ink::Quiet`, such as
  `line 48 · impl Sessions`. `preview/scope.rs` keeps git's scope text only when it opens
  a function or a type, because git also names an import. It starts the text at the word
  that opens it, so `pub(crate) async fn load` reads `fn load` and fits 28 columns. A wide
  page leaves out `line 48`, because the gutter says it.
- **Indent:** a hunk drops the indent its lines share, and each level takes two columns
  whatever the file spends on one. `app/indent.rs` finds the file's level. A wider page
  keeps the file's own indent.
- **Long lines** wrap, and their later rows hang two columns past the line's own indent.
  `app/wrap.rs` ends a row at a space, else after a bracket or a separator, else inside a
  path, and inside a name only when the name is wider than the row. The cursor's band
  covers every row of the line, and `j` and `k` take the line as one. A count with `gg` or
  `G` goes to that line of the file, or in a diff to the nearest one it shows.

A wide page numbers its lines in a gutter, before the signs. A narrower one has no gutter,
because it costs 4 or 5 of 34 cells, and the hunks and the footer give the numbers.

A view always says why it is empty. A file or folder with nothing to draw says why in
`Ink::Quiet` where its code would start: `empty file`, `binary · 10 KB`, `not on disk`,
`ignored by git` or `unchanged since main`. A tree with no rows says `empty folder` or
`only hidden files`. A file whose changes the agent has committed says so above its diff,
as in `committed 2m ago`.

**Frame:** from 100 columns a page sits beside the tree, or below it with
`preview.position = "below"`, in the rounded frame. Its title is the page's first row,
`session.rs  +3 −5  3/6`, with a quiet `diff since main` at the top right and the cursor's
line on the bottom border. The border is in the accent while the page has the keys.
Without them, the page follows the tree's cursor.

## A call's page

`ui/inspect.rs` fills the same page for a line of the activity. Its first row is the back
chevron, then the glyph and the name of its line in the feed. While the call runs, a verb
comes before the name, as in `editing session.rs`.

Each field is a row: a quiet label in a nine-cell column, then the value. What the call
did comes first and how it was made last: `outcome`, `command`, `path`, `commit`,
`started`, `took`, `agent` and `tool`. A field the call has nothing for leaves its row
out. A value too long for its row wraps under itself, where code would break. The outcome
is quiet when the call succeeded or its end never arrived, cyan while it runs, and red
with its whole reason when it failed or was denied. `started` is a middle-dot meta string,
such as `14:02:09 · 2m ago`.

Under the fields, a quiet `changes since main` heads the current git diff of the call's
first file or folder, or of the one it moved a file to. The heading says so because the
diff holds every change, not only this call's. A path without one reads
`unchanged since main`, and a denied call has neither line, because it changed nothing.
The fields and the diff are one column and scroll together. The cursor's band shows on the
diff alone, because no key acts on a field.

## Look

A look gives a file the whole Rex window. `app/look.rs` asks Rex to zoom the pane, and the
tree keeps its width, its side and its scroll, so nothing the user was reading moves. The
page fills the rest, in its frame.

It is the last of three steps: `l` goes from the row to its peek, to its page, to the
whole window, and `h` goes back one step at a time. `<Space>` goes straight to the window
from the tree and leaves the keys there. `ui/expander.rs` draws the control that does the
same for the pointer, at the end of a page's header, a frame's title and a peek's last row
when the row names no keys. It shows only where Rex can give the pane the window. Without
that room, `<Space>` opens the page in the pane and `l` stops at the page. Every way out
puts the panes back as they were, and the file stays drawn until they are, so the pane
never stands empty.

`ui/look.rs` draws the row under the frame. At the left it says what the agent in the
covered pane is doing, or what it needs. At the right are the [hints](#hints), for the
tree or for the page, whichever has the keys. `back` is the last, so it stays in the
corner. `ga answer` joins while the agent waits. The status keeps 16 cells, so in a narrow
window the hints furthest from `back` go first, then the status loses its end.

## Review

`ui/review.rs` draws the review: the list, and beside it the diff in the rounded frame.
Across a look, the list stands where the tree did, at the tree's width. In a pane of 100
columns or more, it is at the left, in 40 columns. In a narrower one only the part with
the keys shows. The list comes first, because it says what there is to read, except when
the review opens on a file, or where the user left it in the diff.

**List**, from `ui/review/sidebar.rs`: the header's row, then `1 of 10 viewed` with
`since main` at its right end, both in `Ink::Quiet`. Under them stand the groups, each a
bold name with its count at the right end, and a blank row between two. A file's row reads
as the tree's do: the name, its folder in `Ink::Dim`, and at the right end what the branch
did. `Glyphs::check` before the name says that the user viewed the file, and the whole row
then recedes to `Ink::Dim`. `updated` in the warning colour takes the check's place in
words when the file changed again. A comment's row has its sign, `sessions.rs:52`, and the
start of what it says, or `suggests` and the first line of its code when it has no words.

**Diff**, from `ui/review/diff.rs`: every file under a row with its name, folder, counts
and place, such as `3 of 12`, and a faint rule to the edge. The lines are drawn by
`ui/code.rs`, as on a page. The frame's title names the file of the first row on screen
once its own row has scrolled off, and the bottom border says where the cursor is. The
cursor's band covers every row of a wrapped line, as on a page, because a line is the
least the user can select.

**Comment**, from `ui/review/card.rs`: a card that starts where the code does, on `Hover`,
right under the last line it is about. Its first row is quiet: the sign, the type and the
lines, as in `Issue on line 15`, then `draft` or `these lines have changed`. A row too
narrow for that leaves out the lines and says `outdated`, as the list's row does.
`Glyphs::comment` is filled and `Glyphs::draft` hollow, so the two differ without colour.
The text is at most 70 columns wide. Code it suggests stands below the words, under a
quiet `suggests`, in one colour on the ground of added lines, because that is what it
becomes. When it deletes the lines, that row says `suggests no lines here`. Empty words
take no row.

**Box**, in the same place and shape, one step brighter, on `Open`. Its title is in the
accent. The row under it names the four types, then their key: `tab type`, or
`shift-tab type` while the caret is in suggested code, where Tab indents. The comment's
own type is bold. It is also in the accent, unless it is `Feedback`, which every comment
starts as. In a narrow pane only the comment's own shows. The last row holds the buttons:
`^s save`, `^g suggest code` and `esc keep as a draft`, on `Menu`. A suggestion is drawn
as it is at rest, and no row shows a backtick. The words keep one row even when empty, so
the user can go up to them or tap them. The lines the box is about stay marked while the
user types.

The [hints](#hints) stand under the diff, or above the footer in a narrow pane, and change
with what the cursor is on. `submit` joins them once there is a saved comment, because it
does nothing before that.

## Keys sheet

`ui/help.rs` draws the sheet `?` opens. The first row is the version, which scrolls with
the rest. It lines up with the rows below: `version` in `Ink::Quiet` where they have their
keys, then the number in the accent, because pressing it opens the commit. The cursor
starts on the first key, under it.

The other rows come from the `SHEET` table in `app/help.rs`, or from `REVIEW_SHEET` there
in a review. They are grouped under bold headings, and each pairs related keys, such as
`j k  down, up`. Keep a row's text within 18 cells, so that nothing is cut at 28 columns.
A test fails when an action has no row. Keys are in the accent, and the row of one that
can't act now is `Ink::Dim`. Pressing a key on the sheet runs it. `/` filters the sheet to
one action a row.

## Lists

`ui/palette.rs` lays out every list alike: a filter line, then the rows, with the cursor's
row on `Band` and the pointer's on `Hover`. A list with something to show covers the area
between the header and the footer, however few rows its filter leaves. One with nothing to
show does not open, and a footer notice says so, such as `no edits outside`. A heading is
never the last row on screen: that row stays blank. A list of 17 rows or more has a blank
row below its filter line, and `[palette] spacing` puts one above and below it at any
height. `ui/excerpt.rs` cuts a row's text around its match, so the match stays in view. A
match is cyan and underlined.

- **`ui/grep.rs`, `g/`:** a query line over the tree, then the hits grouped by file, those
  the agent changed first and the rest in the tree's order. A heading holds the file's
  icon, name and folder. Under it each hit has its line number, right-aligned, and its
  text. The filter line ends with the count, such as `7 in 3 files`. Unlike the other
  lists it opens with nothing to show, and leaves the tree on screen until its first hits.
  One notice at a time takes the line after the last hit.
- **`ui/jump.rs`, `zi`, `go` and `gr`:** the name first, then its folder in `Ink::Quiet`,
  because the name is what the user looks for. The list's title stands in the empty filter
  line.

## A row's menu

`ui/menu.rs` draws a row's actions with their keys, over the rows below its own, or above
it where there is no room below. The row and the menu share one outline, so they read as
one card. The row lies on `Open` and the items on the stronger `Menu`. The item `<CR>`
runs is bold, on a pill of `Picked` three quarters of a cell in from each side. The menu
grows out of its row, and closes at once. On a phone, a swipe moves that pill, a tap
anywhere runs the item on it, and a double tap closes the menu. The footer says so while
the menu is open. The pill goes out while a tap waits to see whether a second comes, so
the user sees that the tap arrived. A tapped row of the tree lies on `Picked` for as long.

`Glyphs::menu` is its button, at the right end of the row under the pointer, or of the
cursor's row after a finger, or before any touch on a touchscreen. A mouse presses it on
the row's last three cells, and a finger on the last six. Lit, it lies on the menu's own
ground. It takes its two cells from the row's facts, then from the middle of the name, and
never from the name's end. After a click on it, the footer says that a right-click or `m`
opens the menu too.

## Prompts

`ui/search.rs` draws the line a search is typed in: a sigil, the text, and at the right
end the options that are on and the count. The options can be clicked. In a narrow pane
the ones that are off go first, then those that are on, then the count.
