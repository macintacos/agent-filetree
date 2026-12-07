# Parity rows change with the PR that changes them

A PR that ships a deferred row, or changes what a row does, updates that row's Final and
Owner cells, and for a setting its Decision cell, itself. ADR 0005 kept PRs out of
`docs/parity.md` only so the MVP's stacked PRs would not conflict on it; with its one-pass
consolidation done in EXC-2497, another single pass would leave the checklist stale
between audits.
