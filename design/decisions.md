# agent-filetree design decisions

*Audience: coding agents changing how agent-filetree looks, moves, or reads, and the
people who maintain its design direction.*

Each entry records one design pick: what was asked, what was compared, what won, and why.
Add new entries at the top, dated.

## 2026-12-09: File and diff preview

- **Asked:** what the preview is for, which view it opens in, and how its diff looks. An
  interview with no mockups: the maintainer ruled them out once the diff became the user's
  own diff pager.
- **Compared:** git's diff against only the agent's own changes, or the agent's hunks
  marked; diff first against the view last left on; a diff the companion draws against the
  user's diff pager.
- **Won:** the diff the user's git shows, drawn by the pager their git config names, such
  as delta, in the preview, and in the feed's inspect view once EXC-2617 adds it. Without
  one, the built-in diff stays as it is. A file with changes opens in the diff view, and a
  file with none in the file view; `d` still switches.
- **Why:** the maintainer uses the preview "mostly checking what the agent changed in a
  file. if I want to view the file directly, I'll open it from there in my editor of
  choice", asked to "just show me the diff", and then said "the diff view should be
  whatever diff tool is used in the user's gitconfig. I don't think we need to come up
  with mockusp for this". A diff that looks the way the user reads diffs everywhere else
  needs no new design of its own.

## 2026-12-09: The whole direction

- **Asked:** whether to accept the direction as one summary: the brief, the palette, the
  motion, the keys, and what is kept from today.
- **Compared:** "Accept it" and "Accept with changes".
- **Won:** "Accept it", with no changes.

## 2026-12-09: Touch motion

- **Asked:** not asked; the maintainer requested it: "I want the filenames themselves to
  shimmer as they're being worked on (color-coded shimmers of course) - I don't like the
  way that there's a bar that "travels" across the file row or something".
- **Compared:** the maintainer's request against today's sheen, with no A/B.
- **Won:** a touched file's name shimmers on its own letters, in its kind's colour. The
  sheen band (`theme::sheen_style`, `SHEEN_*`, `sheen` in `ui/tree_view.rs`) goes.
- **Why:** the maintainer's own request. Not built yet: the tree-and-badges redesign
  (EXC-2603) builds it.

## 2026-12-09: Key hints

- **Asked:** where key hints live. No artifact.
- **Compared:** "Footer hints follow focus", "Keep '? help q quit'", and "Hints on each
  region's frame".
- **Won:** footer hints that follow focus, on the tree, the feed, the preview or a prompt;
  `?` still lists every key.
- **Superseded:** the overlays redesign (EXC-2618) replaces this decision. `?` becomes the
  footer's only hint and opens a palette of every key; EXC-2619 records that decision
  here.

## 2026-12-09: Palette

- **Asked:** where the colours come from. Artifact:
  <https://claude.ai/artifact/DJhKPnVabjFoTu1FsihxyC> ("agent-filetree palette"): real
  captures of the companion following a Claude Code session in a scratch repo, rendered in
  the maintainer's own terminal themes, Van Helsing (dark) and Alucard (light), with each
  slot's roles and its contrast under the Web Content Accessibility Guidelines (WCAG) and
  the Accessible Perceptual Contrast Algorithm (APCA).
- **Compared:** "ANSI slots, de-collide per surface"; "ANSI slots exactly as today", which
  records today's mapping and accepts its overlaps; and "Its own truecolor palette", fixed
  hex values independent of the terminal's theme.
- **Won:** ANSI slots, de-collided per surface. The palette stays the ANSI-named styles in
  `theme.rs`, so no new values were picked.
- **Considered and not shown:** a palette that took hue away from activity that changes
  nothing, lighting reads, searches and shell calls in bold default text. It was built and
  captured, then dropped before the maintainer saw it, because it breaks the maintainer's
  "color-coded shimmers" request.
- **Open:** these collisions, where one slot means two things, are for the per-surface
  redesigns to resolve:
  - **Cyan** is the accent (marks, the focused border, the keys in `?`, the instruction
    glyph), and also the Pushed badge and the `@@` hunk header of the built-in diff the
    preview falls back to. The File and diff preview entry keeps that diff as it is, its
    cyan `@@` and bold file path included, beside the accent frame.
  - **Blue** is folders, and also the Read badge, the read shimmer and git's `R`, so a
    file being read briefly looks like a folder.
  - **Yellow** is change (a modified file, an edit, the write shimmer, the branch's dirty
    count). It also marks warnings, a link out of the root, and the `/` search match's
    background.
  - **On Alucard, yellow and magenta are both pink:** its yellow slot is `#c025ba` and its
    magenta `#c70f6f`, so a modified `M` looks like a commit, the branch or the search
    shimmer.
  - **Light red**, the git shimmer, sits beside red: deletions, errors and denials.
  - **Magenta and light magenta:** the branch and commits are magenta, and a guarded lock
    is light magenta, which most themes draw as a lighter shade of the same hue.
  - **Contrast on Alucard** (background `#f7f5f2`): light red (`#f81622`, the git shimmer)
    is 3.8:1, and light magenta (`#e41380`, a guarded lock and the guard count) is 4.1:1,
    both under the 4.5:1 text floor. Red, yellow, blue and cyan sit at 4.6:1, just above
    it. Every slot the companion uses clears 4.5:1 on Van Helsing (background `#0b0d0f`).

## 2026-12-09: Brief

- **Asked:** what every screen leads with. No artifact.
- **Compared:** "What the agent touches now", "Agent activity and repo state, equally",
  and "The repo's state first".
- **Won:** what the agent touches now. Lit filenames, badges and the activity feed lead;
  repo state recedes.
