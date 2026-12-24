# Editing `CHANGELOG.md`

*Audience: coding agents and contributors.*

`CHANGELOG.md` says what each release does, for people installing or upgrading. The
release workflow publishes a version's section as its GitHub release notes, through
`xtask release-notes`.

When to edit it:

- The version in `Cargo.toml` changes. `xtask release-notes` fails until the new version
  has a section.
- A change a user would notice lands. Add it to the first section if that is
  `## Unreleased` or a version that `git ls-remote --tags origin` doesn't list. Otherwise
  start an `## Unreleased` section above it, because whoever cuts the release chooses the
  version then.

How to edit it:

- Head each section `## <version>`, with no `v` and no date, newest first. The GitHub
  release carries the date. Only the first section can be `## Unreleased` instead.
- Use `###` for headings inside a section, because the next `#` or `##` heading ends it.
- Say what a user can now do, not how the code changed.
- Write each paragraph and bullet on one line, because GitHub keeps line breaks in release
  notes. rumdl skips this file, so nothing reflows it.
- Link with full URLs, because a relative link breaks on the release page.

After the edit, run `cargo run -q --locked -p xtask -- release-notes`, which prints the
current version's notes. It doesn't read an `## Unreleased` section.
