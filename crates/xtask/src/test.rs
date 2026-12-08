//! `xtask test`: the repo's test suites, run in order.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::step::{self, Step};
use crate::{opencode_test, plugins};

/// A suite `xtask test` can run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Target {
    /// cargo test --workspace --locked
    Rust,
    /// bun test in each plugin under plugins/opencode
    Plugins,
    /// the live `OpenCode` test: seven cheap-model turns in a fresh opencode-sandbox, so it
    /// needs opencode and model credentials and runs only when named
    Opencode,
}

/// The targets bare `xtask test` runs: every one but `opencode`, which needs `OpenCode` and
/// model credentials.
pub const DEFAULT: &[Target] = &[Target::Rust, Target::Plugins];

/// `targets`, or [`DEFAULT`] when none is given.
#[must_use]
pub fn selected(targets: &[Target]) -> &[Target] {
    if targets.is_empty() { DEFAULT } else { targets }
}

/// The commands that run `target`: none for `opencode`, which [`run`] runs through
/// [`opencode_test::run`].
#[must_use]
pub fn steps(root: &Path, plugin_dirs: &[PathBuf], target: Target) -> Vec<Step> {
    match target {
        Target::Rust => vec![Step::new(
            "cargo",
            &["test", "--workspace", "--locked"],
            root,
        )],
        Target::Plugins => plugin_dirs
            .iter()
            .map(|dir| Step::new("bun", &["test"], dir))
            .collect(),
        Target::Opencode => Vec::new(),
    }
}

/// Runs [`selected`] targets in the repository at `root` in order, stopping at the first
/// that fails and returning its exit code: [`steps`] through [`step::run`], and `opencode`
/// through [`opencode_test::run`].
///
/// # Errors
///
/// Fails when the plugin directories cannot be listed, a step cannot start, or
/// [`opencode_test::run`] fails.
pub fn run(root: &Path, targets: &[Target]) -> anyhow::Result<ExitCode> {
    let plugin_dirs = plugins::dirs(root)?;
    step::first_failure(selected(targets).iter().map(|&target| match target {
        Target::Rust | Target::Plugins => step::run(&steps(root, &plugin_dirs, target)),
        Target::Opencode => opencode_test::run(root),
    }))
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{Target, selected, steps};
    use crate::step::Step;

    #[test]
    fn no_targets_select_rust_then_plugins() {
        assert_eq!(selected(&[]), [Target::Rust, Target::Plugins]);
    }

    #[test]
    fn given_targets_are_selected_in_order() {
        assert_eq!(
            selected(&[Target::Opencode, Target::Rust]),
            [Target::Opencode, Target::Rust]
        );
    }

    #[test]
    fn rust_runs_the_workspace_tests() {
        let root = Path::new("/repo");

        assert_eq!(
            steps(root, &[], Target::Rust),
            [Step::new(
                "cargo",
                &["test", "--workspace", "--locked"],
                root
            )]
        );
    }

    #[test]
    fn plugins_run_bun_test_in_each_plugin() {
        let root = Path::new("/repo");
        let a = PathBuf::from("/repo/plugins/opencode/a");
        let b = PathBuf::from("/repo/plugins/opencode/b");

        assert_eq!(
            steps(root, &[a.clone(), b.clone()], Target::Plugins),
            [
                Step::new("bun", &["test"], &a),
                Step::new("bun", &["test"], &b),
            ]
        );
    }
}
