# agent-filetree design patterns

*Audience: coding agents changing how agent-filetree looks, moves, or reads, and the
people who maintain its design direction.*

Each pattern names the module that builds it. Build a new element by extending that
module's pattern, so the companion keeps one way of doing each thing. Module paths are
relative to `crates/agent-filetree/src/`. "Today" is what the code draws; "Direction" is
what a redesign changes.

## Tree rows

`ui/tree_view.rs` builds each row: the file-type icon, the name, then the columns in muted
text (size, lines and age while details are on, and the `+n -n` diff count), the git
status letter, and the badges at the row's right end. `[tree] columns` picks which of
`size`, `lines`, `modified` (the age) and `git` a row may show. `git` covers both the diff
count and the status letter. A badged row's icon and name, an instruction file's brain
included, rest in its badge's colour, never dimmed, and a ghost row's name rests red and
struck through; `resting` picks both, and `name_line` draws them. Folders take the default
text colour, indent guides are muted, ignored rows are dimmed, except on the cursor band
(one that rests in a colour dims only past its name), and a guarded row carries a lock.

A file with more lines than `[tree] long_file_lines` shows its line count in
`theme::LONG_FILE`, red, instead of muted. Folders' counts and ignored files' counts never
turn red, however large.

A touched row's icon and name ripple ([Touch motion](#touch-motion)).

## Touch motion

`theme::Ripple` and `draw_ripple` in `ui/tree_view.rs` draw a touched row's ripple. A
light crosses the icon and name once a `RIPPLE_PASS` while the call runs, at least once,
finishing the pass in progress. The head is a two-cell block of the call's colour on the
name's letters, white over the icon and the space after it, with a bright-variant cell and
then a bold colour cell either side. The name is bold while the call runs. One more pass
hands the name back when the ripple's colour differs from the resting colour. A row two
calls touch at once ripples until the last ends. Nothing ripples `RIPPLE_CAP` after its
start. On the cursor row the head stays a block of its colour on the cursor band, and any
ripple colour with too little contrast there steps toward the text colour
([`tokens.md`](tokens.md#colour)). On a terminal that doesn't report its colours, the
cursor inverts the ripple cell by cell instead, so the head draws un-reversed, a gap in
the reversed bar.

## Badges

`badge_cell` in `ui/tree_view.rs` draws a row's badges, with `theme::badge_color` and the
`Glyphs` sets. Each badge (read, edited, created, deleted, committed, pushed) has its own
glyph. Committed and pushed share the default text colour, so their glyphs tell them
apart. A badged row's icon and name take the badge's colour. A collapsed folder with a
badge below it shows the touched dot.

## Title row

`ui.rs` draws the title row, the companion's top row: the root's name, two blank cells,
the toggles, and then, at the row's right end, the session and the connection as a
middle-dot meta string, such as `following · Claude Code`. A row too narrow for all of it
leaves out the session and the connection together. A root name still too long is cut with
the ellipsis, so the toggles stay visible.

`ui/toggles.rs` draws the toggles: sort, folds, auto-collapse, the preview, the feed and
details, left to right. Each is two cells wide, its glyph and a blank one, and both take
its clicks. Each state has its own glyph. Sort's shows the current order. Folds' shows
what a click does: collapse all while a folder directly under the root is open, otherwise
expand all. The other four show on or off, and an off one is dark grey. Details is always
off when `[tree] columns` lists no details, and its tip then says so. Every other glyph
takes the default text colour.

`draw_tip` in `ui/toggles.rs` draws the hovered toggle's tip, such as
`sort: name → git (og)`: what a click does, then the keys that do the same. The tip takes
the whole branch row, or outside a git repository the first row under the title row, over
whatever is there. The tip starts under its toggle, or only as far left as it must to fit.
A tip wider than the pane is cut with the ellipsis. It takes the default text colour and
never animates. Its words come from the toggle's state and the keymap at each draw, so a
click rewords it. The hovered toggle's two cells draw on the cursor band.

## Branch row

`ui.rs` draws the branch row under the title row, in a git repository. It shows the branch
glyph and name, the ahead and behind arrows, the dirty count, and the agent's last git
call, such as `main ⇡1 · 4 changed · committed 16m ago`. `last_git_call` in `ui/feed.rs`
words the call, its verb in the feed's outcome style and its age muted. A row too narrow
for all of it leaves out the whole git call.

With `[branch_row] upstream` on, the upstream's name follows the branch name, muted, as in
`main origin/main ⇡1 · 4 changed`. It gets a narrow row's room before the git call does:
it shows whole when it fits beside the branch, the arrows and the dirty count, and
otherwise not at all. The git call then shows if it still fits, so an upstream too long
for the row leaves its room to the git call.

## Feed

`ui/feed.rs` titles the feed with a `── Activity ──` rule. Each line holds the age, a
gutter, the kind's glyph, the verb, and the path or command. The age counts from the
call's start, and the pending glyph takes its place while the call runs. The age is at
most three cells wide, so ten months up to a year reads `1y`. The kind's glyph says which
kind of call it was, and its colour what the call did: cyan while it runs, red when it
failed or was denied, and otherwise the colour of the badge it left, or the default text
colour when it left none. The verb takes its call's outcome style: the default text colour
when the call succeeded, red when it failed or was denied, and muted while it runs or when
its outcome is unknown. A failed or denied call's reason takes the verb's red.

An edit that names a file outside the session's project carries the outside glyph and a
space before its path, in the default text colour whatever the edit's outcome. The two
cells come out of the path's room. While `O` hides the edits that name only files outside
the project, the title rule counts them at its right, such as `2 outside edits hidden`, or
`0 outside edits hidden` when there are none. A narrow title drops the subagents' counts
first, then `older activity not loaded`, and keeps the hidden count.

`[activity] kinds` picks which kinds of call have a line. A call also has one when it
leaves a badge the setting shows, as a shell command that writes a file does under
`write`. The hidden count leaves out edits of a kind the setting doesn't list. With no
line to draw, the body reads one muted text:

- `Only outside edits, hidden` when the hidden count is above zero
- `Only other kinds, hidden` when the agent has made calls, but the setting shows none
- `No activity yet` when it has made none

The gutter, worked out in `ui/lanes.rs`, gives each subagent a muted rail: `╭` on its
first line, `├` on each later one, `│` on the lines between that are not its own, and `╰`
on the line after its last. While the subagent looks active, by the title rule's 60-second
guess, its rail runs on to the newest line instead. Each lane is two cells wide, and the
gutter has as many as the lines the feed shows use, on screen or not, up to three. A
finished lane frees for the next subagent, and a fourth subagent at once shares the third
lane. A subagent's label, its type or `subagent`, shows once, muted, at the right of its
first line on screen; a narrow pane cuts it short, and one under about 30 columns leaves
it out. A denied or failed call's reason comes first, and the label takes only the room it
leaves.

## Inspect

`ui/inspect.rs` draws the feed cursor's call in the preview's place, in the preview's
rounded frame. The title holds the kind's glyph in its feed colour, the verb, and the name
of the call's first file or folder, or its tool when it has none, with `inspect`, muted,
at the frame's right. The frame stays muted, because the feed holds the keys and its title
rule already carries the accent.

Each field is a row: a muted label in a nine-cell column, then the value in the default
text colour. The rows are `tool`, `path`, `command`, `commit`, `outcome`, `started` and
`agent`, in that order, and a field the call has nothing for leaves its row out. `path`
lists the first four paths, then a count of the rest, such as `+2 more`. A value too long
for its row wraps under itself, after a space where it can. The outcome is in the default
text colour when the call succeeded, cyan while it runs, red with its whole reason when it
failed or was denied, and muted when its end never arrived. `started` is a middle-dot meta
string, such as `14:02:09 · 2m ago · took 0.3s`, on a 24-hour clock in the system's time
zone, and a running call's pending glyph takes the place of `took`.

Under the fields, a muted `── diff now · path ──` rule heads the current git diff of the
call's first file or folder, drawn as [the preview](#preview) draws it. A path too long
for the rule is cut from the left, and a call that named no file leaves the path out.
Where there is no diff, one muted line says why: `the call named no file`,
`outside the tree`, or the preview's own notice, such as `no changes`. While a slow pager
draws, that line names it, as in the preview.

The fields, the rule and the diff are one column and scroll together, with no cursor
drawn. Each call starts at its top. The bottom border shows, muted, the diff's notes (a
pager that failed, or that only the diff's start shows), then the count of rows below. A
middle dot joins them, as in `delta timed out · 12 more rows`.

## Preview

`ui/preview_view.rs` draws a rounded frame titled with the file's name, with `diff` at the
frame's right when it shows the git diff. The frame turns accent when it has focus. A node
git reports changed opens in the diff view, and any other node in the file view.

The diff is drawn by the pager the user's git config names for `git diff`, such as delta,
at the preview's width. Only its text, colours and styles reach the screen. With no such
pager, or when it fails, the companion draws the diff itself: added lines green, deleted
lines red, the `@@` line cyan, and the file path bold. The frame's bottom border names a
pager that failed, muted, such as `delta timed out`. While a slow pager draws, the empty
body names it, muted and still, such as `delta…`.

## Palette

`ui/palette.rs` draws a palette: a filter line, then one row per result, with a cursor. It
has no frame or title. It covers the whole area between the branch row and the footer,
however few rows match the filter. In a pane at least 60 columns wide, a row can carry a
label at its right edge, and the row's text is cut to leave two blank cells before the
label. A narrower pane drops the labels. The cursor row is bold on the cursor band across
its whole width, or reversed on a terminal that doesn't report its colours;
`draw_cursor_row` in `ui/cursor_row.rs` draws it, as it does every view's.

With `[palette] spacing` on, a blank row goes above and below the filter line of every
palette. A palette under five rows tall leaves both out, to keep its rows for results. The
name search's `/` prompt is in the footer and takes no blank rows.

`ui/help.rs` builds the `?` palette's rows from the keymap: the keys in the accent, what
the action does in the default text colour, and its group as a muted label. The keys
column fits the widest keys of every action, so filtering never shifts it. An action with
no keys shows a muted `unbound`, and one that can't run now is muted throughout. The
filter line starts with `/`, drawn as the footer's search line is, and a filter that
matches nothing leaves a muted `no matches` under it.

`ui/grep.rs` builds the `g/` palette's rows, one per hit: a blank cell, then
`path:line: snippet`, with `:line:` muted and no label. Its filter line is the search
query and starts with `g/`. The line's right end shows, muted, `regex` and `in <folder>/`
when they are on, then the pending glyph and the count so far while the search runs, and
the count and the tool once it ends, such as `2 hits  rg`. No row is the cursor's while
the query has the keys, so a cursor row always means `<CR>` acts on that hit, not on the
query. One notice at a time takes the line after the last hit, and always keeps that line:
`invalid regex` or the tool's error in red, or the pending glyph and `searching`,
`no matches` or `only the first 200 hits are shown`, muted.

`ui/jump.rs` builds the jump picker's rows, under `zi` one per recent folder: the folder
glyph, the parent path muted, and the folder's name in the folder colour. A path too long
for its row is cut from the left, so the name stays. The filter line starts with `zi` and
a space, and its right end reads `recent folders`, muted. With no row to show, a muted
notice reads `ranking…`, `no recent folders` or `no matches`.

Under `go` the same rows list the files edited outside the project: the file-type icon,
the parent path and the file's name. The parent path is muted, and the icon and name take
the default text colour. The filter line starts with `go` and a space, and its right end
reads `edited outside`, muted. With no row to show, the notice reads
`no files edited outside` or `no matches`.

Under `gr` they list the lines named in replies, drawn as under `go`, with `:line` after
the file's name in the same colour, so a cut row keeps both. The path starts from the
tree's root, or is absolute for a file outside it. The filter line starts with `gr` and a
space, and its right end reads `named in replies`, muted. With no row to show, the notice
reads `no lines named in replies` or `no matches`.

## Prompts

`ui/search.rs` draws the name search's prompt in the footer, and the line every palette
starts with: a sigil and the typed text, then a status at the right end, which drops when
the text leaves it no room. `name_spans` in `ui/tree_view.rs` draws a name search's match:
reverse video over the name's own colours, which stays while the row ripples. It stays on
the cursor band too, in the name's colour as the band draws it. On a terminal that doesn't
report its colours, the cursor inverts the match, so it draws un-reversed, a gap in the
reversed bar.

## Footer

`ui.rs` draws the footer: `?` alone on the left, then marks, the guard count, the outside
count, the attached context, and notices. With `[footer] key_hint` off, the left is blank
except while a name search is active, when it holds the search line. The outside count,
such as `2 outside`, and the first outside write's notice, `wrote outside the project`,
take the default text colour.
