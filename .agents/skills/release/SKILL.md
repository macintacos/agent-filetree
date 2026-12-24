---
name: release
description: Use when the user wants to cut, tag or publish a release of agent-filetree, such as "cut a release", "release 0.2.0" or "ship v0.1.0", or to check a release or recover one whose run failed. Not for adding an unreleased change to CHANGELOG.md.
argument-hint: "[version]"
---

# Release

Read
[`docs/DEVELOPMENT.md` § Cutting a release](../../../docs/DEVELOPMENT.md#cutting-a-release)
in full, then follow it in order to the end of its § Check the release. To check a
release, start at [§ Check the release](../../../docs/DEVELOPMENT.md#check-the-release).
To recover one, start at
[§ When the release run fails](../../../docs/DEVELOPMENT.md#when-the-release-run-fails).

That section holds every step and command. When a step turns out wrong or missing, fix
that section, not this file. This file holds only what an agent does differently.

As an agent, also do the following:

- **Settle the version first.** Use the one the user named. Otherwise use the version
  `main` already carries when it has no tag yet, or propose the next one and ask.
- **Leave every merge to the user.** Where the section says to open a PR or merge a fix,
  open the PR, then wait for the user to merge it.
- **Ask before you push the tag.** Pushing it publishes the release with no approval step,
  and the workflow runs no tests. Show the user the version, the commit with its CI
  result, and the notes step 4 prints on that commit, and push only after they say yes.
  Ask again before you delete a pushed tag.
- **Leave the user's own install alone.** Check the install only in an empty scratch
  folder, as the section shows. Never run `agent-filetree setup`, `mise use -g` or
  `mise upgrade` for them.
- **Report what you checked.** Give the release's URL and the result of each step in §
  Check the release. The release isn't done until every one passes.
