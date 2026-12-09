//! The agent harnesses `try`, `test opencode` and `test claude` drive, one module each.

use std::path::{Path, PathBuf};

use anyhow::Context as _;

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guard_file_is_named_by_the_repo_key() {
        let key = agent_filetree_core::repo_key("/p");

        assert_eq!(
            guard_file(Path::new("/state"), Path::new("/p")).unwrap(),
            Path::new("/state/agent-filetree/guards").join(format!("{key}.json"))
        );
    }
}
