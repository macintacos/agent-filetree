//! `xtask test`: the repo's test suites, run in order.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::ValueEnum;

use crate::harness::{claude, opencode::live_test};
use crate::plugins;
use crate::step::{self, Step};

/// A suite `xtask test` can run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Target {
    /// cargo nextest run --workspace --locked
    Rust,
    /// bun test in each Bun package under plugins/
    Plugins,
    /// the live `OpenCode` test: seven cheap-model turns in a fresh `try sandbox`, so it
    /// needs opencode and model credentials and runs only when named
    Opencode,
    /// the live Claude Code test: one cheap `claude -p` turn with plugins/claude loaded in a
    /// throwaway `CLAUDE_CONFIG_DIR`, so it needs claude and credentials and runs only when named
    Claude,
}

impl Target {
    /// Whether bare `xtask test` (so `preflight`, CI and the `pre-push` hook) runs this target.
    /// The live targets are left out because they need an agent and model credentials.
    const fn runs_by_default(self) -> bool {
        match self {
            Self::Rust | Self::Plugins => true,
            Self::Opencode | Self::Claude => false,
        }
    }
}

/// `targets`, or every target that runs by default when none is given.
fn selected(targets: &[Target]) -> Vec<Target> {
    if targets.is_empty() {
        Target::value_variants()
            .iter()
            .copied()
            .filter(|target| target.runs_by_default())
            .collect()
    } else {
        targets.to_vec()
    }
}

fn rust_step(root: &Path) -> Step {
    Step::new(
        "cargo",
        &["nextest", "run", "--workspace", "--locked"],
        root,
    )
}

fn plugin_steps(plugin_dirs: &[PathBuf]) -> Vec<Step> {
    plugin_dirs
        .iter()
        .map(|dir| Step::new("bun", &["test"], dir))
        .collect()
}

/// Runs `targets` in the repository at `root` in order, or every target that runs by
/// default when none is given, stopping at the first that fails and returning its exit
/// code.
///
/// # Errors
///
/// Fails when the plugin directories cannot be listed, a step cannot start, or
/// [`live_test::run`] or [`claude::run`] fails.
pub fn run(root: &Path, targets: &[Target]) -> anyhow::Result<ExitCode> {
    let targets = selected(targets);
    step::first_failure(targets.iter().map(|&target| match target {
        Target::Rust => step::run(&[rust_step(root)]),
        Target::Plugins => step::run(&plugin_steps(&plugins::dirs(root)?)),
        Target::Opencode => live_test::run(root),
        Target::Claude => claude::run(root),
    }))
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{Target, plugin_steps, rust_step, selected};
    use crate::step::Step;

    #[test]
    fn no_targets_select_rust_then_plugins() {
        assert_eq!(selected(&[]), [Target::Rust, Target::Plugins]);
    }

    #[test]
    fn only_the_live_targets_are_left_out_by_default() {
        assert!(Target::Rust.runs_by_default());
        assert!(Target::Plugins.runs_by_default());
        assert!(!Target::Opencode.runs_by_default());
        assert!(!Target::Claude.runs_by_default());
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
            rust_step(root),
            Step::new(
                "cargo",
                &["nextest", "run", "--workspace", "--locked"],
                root
            )
        );
    }

    #[test]
    fn plugins_run_bun_test_in_each_plugin() {
        let a = PathBuf::from("/repo/plugins/opencode/a");
        let b = PathBuf::from("/repo/plugins/opencode/b");

        assert_eq!(
            plugin_steps(&[a.clone(), b.clone()]),
            [
                Step::new("bun", &["test"], &a),
                Step::new("bun", &["test"], &b),
            ]
        );
    }
}
