#!/usr/bin/env -S uv run --locked --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["cyclopts==5.9.0", "semver==3.2.2"]
# ///
"""Works out the next release's version and writes it wherever the repo keeps one."""

import re
import subprocess
import sys
from pathlib import Path
from typing import Final, Literal

from cyclopts import App
from semver import Version

Level = Literal["patch", "minor", "major"]

# Keep in step with xtask release-notes, which checks they agree, and with RELEASE_FILES
# in xtask release, which merges a PR that changes no other file.
_VERSION_LINES: Final = {
    "Cargo.toml": re.compile(r'^(version\s*=\s*")[^"]*', re.MULTILINE),
    "plugins/claude/.claude-plugin/plugin.json": re.compile(
        r'^(\s*"version":\s*")[^"]*', re.MULTILINE
    ),
}

# No --version: it would print 0.0.0, which reads like a release.
app = App(version_flags=[])


class VersionLineError(Exception):
    """A file doesn't have exactly one version line."""


@app.default
def bump(level: Level, *, dry_run: bool = False) -> None:
    """Set the next release's version, and print it.

    Counts from the highest `v<version>` tag on `origin`, or from 0.0.0 when there is
    none, so it gives the same version until that version's tag is pushed. Writes it to
    `Cargo.toml`, `Cargo.lock` and the Claude Code plugin's `plugin.json`.

    Args:
        level: The part of the version to raise.
        dry_run: Print the last release's version and the next's, and change no file.
    """
    latest = _latest_release(_git("ls-remote", "--tags", "--refs", "origin", "v*"))
    next_version = latest.next_version(level)

    if dry_run:
        print(f"{latest} -> {next_version}")
        return

    root = Path(_git("rev-parse", "--show-toplevel").removesuffix("\n"))
    _write_version(root, next_version)
    print(next_version)


def _git(*args: str) -> str:
    """Runs git in the current directory and returns its stdout."""
    return subprocess.run(
        ["git", *args], check=True, stdout=subprocess.PIPE, text=True
    ).stdout


def _latest_release(refs: str) -> Version:
    """The highest version tagged in `git ls-remote`'s output, or 0.0.0 with none."""
    tags = re.findall(r"refs/tags/v(\S+)$", refs, re.MULTILINE)
    return max(
        (Version.parse(tag) for tag in tags if Version.is_valid(tag)),
        default=Version(0),
    )


def _write_version(root: Path, version: Version) -> None:
    """Writes the version to every file that holds one.

    Raises:
        VersionLineError: A file doesn't have exactly one version line; no file is
            changed.
    """
    updated_texts: dict[Path, str] = {}
    for name, version_line in _VERSION_LINES.items():
        path = root / name
        updated_texts[path], count = version_line.subn(
            rf"\g<1>{version}", path.read_text()
        )
        if count != 1:
            raise VersionLineError(f"{name} should have exactly one version line")

    for path, text in updated_texts.items():
        path.write_text(text)

    # Rewrites only the workspace's own crates in Cargo.lock.
    subprocess.run(["cargo", "update", "--quiet", "--workspace"], cwd=root, check=True)


def main() -> None:
    """Runs the command, printing a failure as one line."""
    try:
        app()
    except (subprocess.CalledProcessError, OSError, VersionLineError) as error:
        sys.exit(f"bump_version: {error}")


if __name__ == "__main__":
    main()
