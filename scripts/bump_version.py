#!/usr/bin/env -S uv run --script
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

ROOT: Final = Path(__file__).resolve().parent.parent

# Each file's version line, up to the version itself.
VERSION_LINES: Final = {
    "Cargo.toml": r'^version\s*=\s*"',
    "plugins/claude/.claude-plugin/plugin.json": r'^\s*"version":\s*"',
}

# No --version: it would print the script's own.
app = App(help_format="markdown", version_flags=[])


def latest_release(refs: str) -> Version:
    """The highest version tagged in `git ls-remote`'s output, or 0.0.0 with none."""
    tags = re.findall(r"refs/tags/v(\S+)$", refs, re.MULTILINE)
    return max(
        (Version.parse(tag) for tag in tags if Version.is_valid(tag)),
        default=Version(0),
    )


def with_version(text: str, version_line: str, version: Version) -> str | None:
    """Puts `version` on the one line `version_line` matches; None unless one does."""
    replaced, count = re.subn(
        rf'({version_line})[^"]*', rf"\g<1>{version}", text, flags=re.MULTILINE
    )
    return replaced if count == 1 else None


@app.default
def bump(level: Level, *, dry_run: bool = False) -> None:
    """Set the next release's version, and print it.

    Counts from the highest `v<version>` tag on `origin`, or from 0.0.0 when there is
    none, so it gives the same version until that version's tag is pushed. Writes it to
    `Cargo.toml`, `Cargo.lock` and the Claude Code plugin's `plugin.json`.

    Args:
        level: The part of the version to raise.
        dry_run: Print the version, and change no file.
    """
    refs = subprocess.run(
        ["git", "ls-remote", "--tags", "--refs", "origin", "v*"],
        cwd=ROOT,
        check=True,
        stdout=subprocess.PIPE,
        text=True,
    ).stdout
    version = latest_release(refs).next_version(level)

    if not dry_run:
        write_version(version)

    print(version)


def write_version(version: Version) -> None:
    """Writes `version` to every file that holds one, or to none if one has no place."""
    texts: dict[Path, str] = {}
    for name, version_line in VERSION_LINES.items():
        path = ROOT / name
        text = with_version(path.read_text(), version_line, version)
        if text is None:
            sys.exit(f"bump_version: {name} should have exactly one version line")
        texts[path] = text

    for path, text in texts.items():
        path.write_text(text)

    # Rewrites only the workspace's own crates in Cargo.lock.
    subprocess.run(["cargo", "update", "--quiet", "--workspace"], cwd=ROOT, check=True)


if __name__ == "__main__":
    try:
        app()
    except subprocess.CalledProcessError as error:
        sys.exit(f"bump_version: {error}")
