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

## What a release's section holds

Whoever cuts the release finishes its section, in this order:

1. A summary of one or two sentences. Start it `agent-filetree <version>` and a plain
   verb, such as "adds" or "fixes", then name the changes most worth trying, new features
   before fixes. Say what each one does, with no launch language.
2. The entries, grouped under `### Added`, `### Changed`, `### Deprecated`, `### Removed`,
   `### Fixed` and `### Security`, in that order. Leave out a group with no entries.
3. Anything else the reader needs, such as the first release's `### Install`.
4. A link to every commit in the release, on the last line:
   `**Full Changelog**: https://github.com/macintacos/agent-filetree/compare/v<last version>...v<version>`.
   `<last version>` is the release before this one. The first release has nothing to
   compare with, so it links to
   `https://github.com/macintacos/agent-filetree/commits/v<version>`.

An `## Unreleased` section holds only the grouped entries.

Choose the entries by what someone who installs the release gets:

- Leave out what they can't see: refactors, tests, tooling, docs and dependency updates.
- Leave out code that ships but can't be used yet.
- Don't list a fix to a feature that is new in the same release, because no user saw the
  bug. Describe the fixed behaviour in the feature's entry.
