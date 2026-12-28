---
name: release
description: Use when the user wants to cut, tag or publish a release of agent-filetree, such as "cut a release", "ship a patch release" or "release 0.2.0", or to check a release or recover one whose run failed. Not for adding an unreleased change to CHANGELOG.md.
argument-hint: "[patch | minor | major]"
---

# Release

Read
[`docs/DEVELOPMENT.md` § Cutting a release](../../../docs/DEVELOPMENT.md#cutting-a-release)
in full, then follow it in order until its last step's command exits 0. To check a
release, start at [§ Check the release](../../../docs/DEVELOPMENT.md#check-the-release).
To recover one, start at
[§ When the command stops](../../../docs/DEVELOPMENT.md#when-the-command-stops).

That section holds every step and command. When a step turns out wrong or missing, fix
that section, not this file, in a PR of its own once the release is out. This file holds
only what an agent does differently.

As an agent, also do the following:

- **Ask one question, at step 1.** Show the last released version and the new one that the
  script prints, and ask the user whether the new one is right. If they named a version,
  use whichever of `patch`, `minor` or `major` gives it. If they gave none of the three,
  or none gives the version they named, show what each gives and let them pick instead.
  Never work out or edit the version yourself. Their answer covers the whole release, the
  PR's merge and the tag included, so go on to the end without asking anything else unless
  something fails.
- **Write the changelog section yourself.** Step 3 is yours to do, not to ask the user
  for. Read each PR it lists, or the commit where there is none, not only the titles.
  Rewrite entries that don't fit the format it links to.
- **Leave the merge and the tag to the command.** Run step 6 in the background, because it
  takes longer than a foreground command may, and act when it exits. Never merge the PR or
  push the tag yourself, because the command does each only once its checks pass.
- **Go on by yourself when nothing failed.** Do what § When the command stops says and run
  the command again when it stops because:
  - `main` moved
  - the PR changes more than a release does
  - you left work unpushed
  - a connection dropped
  - GitHub doesn't show the merge yet
- **Stop and report for anything else.** Tell the user what failed, its link, the cause
  you read in its log, and the way on that the section gives. Do nothing more to the
  release until they answer, and never delete a pushed tag without their yes.
- **Leave the user's own install alone.** Never run `agent-filetree setup`, `mise use -g`
  or `mise upgrade` for them.
- **Report what the command checked.** Give the release's URL and each check it printed.
