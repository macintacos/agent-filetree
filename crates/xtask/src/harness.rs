//! The agent harnesses `try`, `test opencode` and `test claude` drive, one module each, and
//! the companion build and `PATH` that `try tui` and `test claude` share.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::{env, iter};

use anyhow::Context as _;
use serde_json::Value;

pub mod claude;
pub mod opencode;

/// `cargo test` selecting the companion's integration tests; building and running share it so
/// a prebuild leaves nothing for the run to rebuild.
pub(crate) const COMPANION_TESTS: [&str; 6] =
    ["test", "-p", "agent-filetree", "--locked", "--test", "it"];

/// What follows `COMPANION_TESTS` and precedes the name of one of the companion's ignored live
/// tests.
pub(crate) const LIVE_TEST_FILTER: [&str; 3] = ["--", "--ignored", "--exact"];

// keep in sync with GUARD_SUBDIR in plugins/opencode/guards/guard-file.ts and
// crates/agent-filetree/src/guards.rs
pub(crate) const GUARDS_DIR: &str = "agent-filetree/guards";

/// The guard file the guards read for the project at `dir`, which must be the project's
/// canonical root.
pub(crate) fn guard_file(state_home: &Path, dir: &Path) -> anyhow::Result<PathBuf> {
    let dir = dir.to_str().context("the project dir is not UTF-8")?;

    Ok(state_home
        .join(GUARDS_DIR)
        .join(format!("{}.json", agent_filetree_core::repo_key(dir))))
}

/// Builds the companion in `root` with cargo, returning the executable it built.
pub(crate) fn build_companion(root: &Path) -> anyhow::Result<PathBuf> {
    let output = Command::new("cargo")
        .args([
            "build",
            "--locked",
            "-p",
            "agent-filetree",
            "--bin",
            "agent-filetree",
            "--message-format=json-render-diagnostics",
        ])
        .current_dir(root)
        .stderr(Stdio::inherit())
        .output()
        .context("running cargo build")?;
    anyhow::ensure!(output.status.success(), "building agent-filetree failed");

    executable(&String::from_utf8_lossy(&output.stdout))
        .context("cargo build named no agent-filetree executable")
}

/// `path` with the companion's directory first, so `agent-filetree` names the build under test.
pub(crate) fn path_with_companion(
    companion: &Path,
    path: Option<&OsStr>,
) -> anyhow::Result<OsString> {
    let bin_dir = companion
        .parent()
        .context("the companion has no parent dir")?;
    env::join_paths(
        iter::once(bin_dir.to_path_buf()).chain(path.into_iter().flat_map(env::split_paths)),
    )
    .context("joining PATH")
}

/// The `agent-filetree` binary in cargo's `--message-format=json` output: the last
/// `compiler-artifact` for it with an executable.
fn executable(cargo_json: &str) -> Option<PathBuf> {
    cargo_json
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|message| {
            message["reason"] == "compiler-artifact"
                && message["target"]["name"] == "agent-filetree"
        })
        .filter_map(|message| message["executable"].as_str().map(PathBuf::from))
        .next_back()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_with_companion_puts_the_build_first() {
        let companion = Path::new("/r/target/debug/agent-filetree");

        assert_eq!(
            path_with_companion(companion, Some(OsStr::new("/usr/bin:/bin"))).unwrap(),
            "/r/target/debug:/usr/bin:/bin"
        );
        assert_eq!(
            path_with_companion(companion, None).unwrap(),
            "/r/target/debug"
        );
    }

    #[test]
    fn executable_is_the_last_agent_filetree_artifact_with_one() {
        let json = [
            r#"{"reason":"compiler-artifact","target":{"name":"agent-filetree"},"executable":"/t/old"}"#,
            r#"{"reason":"compiler-artifact","target":{"name":"agent-filetree-core"},"executable":null}"#,
            r#"{"reason":"compiler-artifact","target":{"name":"agent-filetree"},"executable":"/t/agent-filetree"}"#,
            r#"{"reason":"compiler-artifact","target":{"name":"other"},"executable":"/t/other"}"#,
            r#"{"reason":"build-finished","success":true}"#,
        ]
        .join("\n");

        assert_eq!(executable(&json), Some(PathBuf::from("/t/agent-filetree")));
        assert_eq!(
            executable(
                r#"{"reason":"compiler-artifact","target":{"name":"agent-filetree"},"executable":null}"#
            ),
            None
        );
        assert_eq!(executable("not json"), None);
    }

    #[test]
    fn the_guard_file_is_named_by_the_repo_key() {
        let key = agent_filetree_core::repo_key("/p");

        assert_eq!(
            guard_file(Path::new("/state"), Path::new("/p")).unwrap(),
            Path::new("/state/agent-filetree/guards").join(format!("{key}.json"))
        );
    }
}
