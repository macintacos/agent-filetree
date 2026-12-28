//! Shared fixtures for `xtask`'s integration tests.
//!
//! [`docs_fixture`] builds a git repo with no commit, so every file is untracked, whose doc
//! landscape covers every doc, pointer file, crate and plugin it holds. [`scrub_fixture`]
//! builds a temp dir holding `repo/`, a repo with one committed clean fixture. [`stub`]
//! writes the stub executables the `try tui`, `try sandbox` and `release` tests put on `PATH`.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};

const ARCHITECTURE: &str = "# Architecture

`crates/core` and `plugins/opencode/reporter`.
";

const RULES: &str = "# Documentation rules

## The doc landscape

- **`README.md`** — the front page. See [pointer](references/readme.md).
- **`docs/adr/`** — decision records, one per file, wrapped onto a continuation line.
  See [pointer](references/adr.md).
- **`docs/ARCHITECTURE.md`** — modules. See [pointer](references/architecture.md).
- **`docs/agents/documentation-rules.md`** — this router. See
  [pointer](references/documentation-rules.md).

## The maintenance rule

- **`not/a/key.md`** sits outside the landscape and is ignored.
";

pub fn docs_fixture() -> tempfile::TempDir {
    let repo = tempfile::tempdir().unwrap();
    let dir = repo.path();

    assert!(git(dir, &["init", "-q"]).status.success());

    write(dir, "README.md", "# Readme\n");
    write(dir, "docs/adr/0001-x.md", "# ADR 1\n");
    write(dir, "crates/core/Cargo.toml", "[package]\n");
    write(dir, "plugins/opencode/reporter/package.json", "{}\n");
    for name in ["readme", "adr", "architecture", "documentation-rules"] {
        write(
            dir,
            &format!("docs/agents/references/{name}.md"),
            &format!("# Editing {name}\n"),
        );
    }
    write(dir, "docs/ARCHITECTURE.md", ARCHITECTURE);
    write(dir, "docs/agents/documentation-rules.md", RULES);

    repo
}

/// A temp dir holding `repo/`, a git repo with one clean fixture committed, so a linked
/// worktree at `../linked` stays inside the temp dir.
pub fn scrub_fixture() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().join("repo");
    fs::create_dir(&repo).unwrap();

    assert!(git(&repo, &["init", "-q"]).status.success());
    write(
        &repo,
        "tests/fixtures/clean.jsonl",
        "{\"location\":\"/work/repo\",\"paths\":[\"/work/repo/src/a.txt\"]}\n",
    );
    assert!(git(&repo, &["add", "-A"]).status.success());
    assert!(
        git(&repo, &["commit", "-q", "-m", "fixture"])
            .status
            .success()
    );

    temp
}

/// Runs `xtask preflight` in `dir`.
pub fn preflight(dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("preflight")
        .current_dir(dir)
        .output()
        .unwrap()
}

/// Writes `contents` to `path` under `root`, creating its parent directories.
pub fn write(root: &Path, path: &str, contents: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

/// Writes an executable `#!/bin/sh` script `name` running `script` into `bin`.
pub fn stub(bin: &Path, name: &str, script: &str) {
    let path = bin.join(name);
    fs::write(&path, format!("#!/bin/sh\n{script}")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// Inserts `line` as the first bullet under `## The doc landscape`.
pub fn add_bullet(root: &Path, line: &str) {
    let path = root.join("docs/agents/documentation-rules.md");
    let rules = fs::read_to_string(&path).unwrap();

    let mut out = Vec::new();
    let mut lines = rules.lines();
    while let Some(current) = lines.next() {
        out.push(current);
        if current == "## The doc landscape" {
            out.extend(lines.next());
            out.push(line);
        }
    }

    fs::write(path, out.join("\n") + "\n").unwrap();
}

/// Drops every inherited `GIT_*` variable from `command`'s environment.
pub fn without_git_env(command: &mut Command) -> &mut Command {
    // Git hooks export GIT_DIR and GIT_INDEX_FILE; hk's pre-push runs these tests inside one.
    for (key, _) in std::env::vars_os() {
        if key.as_encoded_bytes().starts_with(b"GIT_") {
            command.env_remove(key);
        }
    }

    command
}

/// Runs git in `dir` with no inherited `GIT_*` variables, no user config and a neutral identity.
pub fn git(dir: &Path, args: &[&str]) -> Output {
    let mut command = Command::new("git");

    without_git_env(&mut command)
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "fixture")
        .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
        .env("GIT_COMMITTER_NAME", "fixture")
        .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
        .output()
        .unwrap()
}
