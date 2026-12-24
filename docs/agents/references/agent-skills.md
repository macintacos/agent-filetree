# Editing `.agents/skills/`

*Audience: coding agents and contributors.*

`.agents/skills/` holds the repo's agent skills, one `<name>/SKILL.md` each. OpenCode
reads that folder. Claude Code reads `.claude/skills`, a symlink to it. Leave a symlinked
skill in the folder alone: mise links it from an installed tool, and git ignores it.

When to edit it:

- A job an agent does from start to finish needs a skill of its own.
- An agent doing a skill's job needs an instruction that a person following the same doc
  doesn't.
- A skill loads for the wrong requests, or not for the right ones.
- The doc or section a skill links to is renamed or moved.

How to edit it:

- Keep the steps in the doc the skill links to. The skill holds only what an agent does
  differently.
- Give a new skill's folder the same name as the `name` in its frontmatter.
- Write the `description` as the requests that should load the skill, because an agent
  sees nothing else until the skill loads.

After the edit, run `mise run preflight`, which checks the doc landscape and lints the
file.
