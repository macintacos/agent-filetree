# agent-filetree

A live file tree that sits beside your coding agent and follows what it reads, edits and
runs. It works with OpenCode and Claude Code, inside
[Rex](https://www.superlogical.com/rex/docs), a terminal multiplexer.

<p align="center">
  <strong>New here? Read the <a href="docs/guide.md">user guide</a>.</strong><br>
  It sets you up, then walks through watching the agent, reviewing its changes and finding
  out what went wrong.
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/live-dark.gif">
    <img src="docs/images/live-light.gif" width="300" alt="The file tree during one turn. Folders open to the files the agent works on, which light up as it finds, reads, creates and edits them, each with signs at the end of its row for what was done. The bottom right corner shows an icon for each of its last calls and a failed test run, and at the end it says 3 files changed. The row above it names the most useful keys.">
  </picture>
</p>

With it you can:

- **Watch.** Folders open to the files the agent works on, a light crosses each name for
  every call, and signs at the end of its row say what was done. The corner shows the
  running command.
- **Review.** Step through every change with one key, in the tree, on a page of its own or
  across the whole window. Cut the tree down to the files the agent touched.
- **Ask.** Add files to your prompt, give them to the agent as context, and open the lines
  it names in its replies.

## Install

You need:

- [Rex](https://www.superlogical.com/rex/docs), because the tree opens in a Rex split.
- OpenCode 2.6.7, Claude Code, or both. Other OpenCode versions run, but the tree calls
  them `untested` until the agent's first call.
- macOS or Linux, on arm64 or x86_64. Linux needs glibc 2.39 or later, as in Ubuntu 24.04.
- A [Nerd Font](https://www.nerdfonts.com) in your terminal for the icons, or
  [one setting](docs/config.md#config-keys) to do without.
- git.

Then:

1. Install the program with [mise](https://mise.jdx.dev), or
   [without it](docs/install.md#without-mise):

   ```bash
   mise use -g github:macintacos/agent-filetree
   ```

2. Add its plugins to OpenCode and Claude Code. It asks before it changes anything: answer
   `y` to each question for the setup the guide uses. Then restart what it lists at the
   end:

   ```bash
   agent-filetree setup
   ```

3. Check the install. This prints a version, such as `agent-filetree 0.1.0`, and a link to
   its commit:

   ```bash
   agent-filetree --version
   ```

Now follow the [user guide](docs/guide.md). If a step fails, see
[Troubleshooting](docs/install.md#troubleshooting).

## Documentation

- [User guide](docs/guide.md): a recommended setup, then the common tasks step by step.
- [Reference](docs/reference.md): every key, click, sign and command-line flag.
- [Config file](docs/config.md): every setting and its default.
- [How it behaves](docs/behaviour.md): exactly what each part does.
- [Installing in detail](docs/install.md): other ways to install, upgrading, each plugin,
  and troubleshooting.

## Contributing

[CONTRIBUTING.md](CONTRIBUTING.md) gets a clone ready, tells you how to try the tree from
it without installing anything, and lists what to run before you open a pull request.

## License

MIT. See [LICENSE](LICENSE).
