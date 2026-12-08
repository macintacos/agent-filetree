//! `xtask test`: the repo's test suites, run in order.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::plugins;
use crate::step::{self, Step};

/// A suite `xtask test` can run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Target {
    /// cargo test --workspace --locked
    Rust,
    /// bun test in each plugin under plugins/opencode
    Plugins,
}

/// The commands for `targets` in the order given, or for every target in declared order when
/// `targets` is empty.
#[must_use]
pub fn steps(root: &Path, plugin_dirs: &[PathBuf], targets: &[Target]) -> Vec<Step> {
    let targets = if targets.is_empty() {
        <Target as clap::ValueEnum>::value_variants()
    } else {
        targets
    };

    targets
        .iter()
        .flat_map(|target| match target {
            Target::Rust => vec![Step::new(
                "cargo",
                &["test", "--workspace", "--locked"],
                root,
            )],
            Target::Plugins => plugin_dirs
                .iter()
                .map(|dir| Step::new("bun", &["test"], dir))
                .collect(),
        })
        .collect()
}

/// Runs the steps for `targets` in the repository at `root` with inherited stdio, stopping at
/// the first that fails and returning its exit code (1 when a signal killed it).
///
/// # Errors
///
/// Fails when the plugin directories cannot be listed or a step cannot start.
pub fn run(root: &Path, targets: &[Target]) -> anyhow::Result<ExitCode> {
    step::run(&steps(root, &plugins::dirs(root)?, targets))
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{Target, steps};
    use crate::step::Step;

    fn step(program: &'static str, args: &'static [&'static str], dir: &Path) -> Step {
        Step::new(program, args, dir)
    }

    #[test]
    fn no_targets_runs_every_suite_in_order() {
        let root = Path::new("/repo");
        let a = PathBuf::from("/repo/plugins/opencode/a");
        let b = PathBuf::from("/repo/plugins/opencode/b");

        let got = steps(root, &[a.clone(), b.clone()], &[]);

        assert_eq!(
            got,
            [
                step("cargo", &["test", "--workspace", "--locked"], root),
                step("bun", &["test"], &a),
                step("bun", &["test"], &b),
            ]
        );
    }

    #[test]
    fn given_targets_run_only_those_in_order() {
        let root = Path::new("/repo");
        let a = PathBuf::from("/repo/plugins/opencode/a");

        let got = steps(
            root,
            std::slice::from_ref(&a),
            &[Target::Plugins, Target::Rust],
        );

        assert_eq!(
            got,
            [
                step("bun", &["test"], &a),
                step("cargo", &["test", "--workspace", "--locked"], root),
            ]
        );
    }
}
