---
Status: superseded by ADR-0006
---

# Parity per issue

Each issue names the `docs/parity.md` rows it satisfies in its PR body and leaves the file
unedited. EXC-2497 then ticks the Done column and sets every row's final status in one
pass. Ticking rows in every PR would make the checklist a hot file that conflicts across
the stacked PRs.
