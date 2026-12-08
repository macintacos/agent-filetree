//! `xtask setup`: install the pinned tools and fetch the Rust and Bun dependencies.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::plugins;
use crate::step::{self, Step};

/// The setup steps: tools and crates in `root`, then each plugin's packages.
#[must_use]
pub fn steps(root: &Path, plugin_dirs: &[PathBuf]) -> Vec<Step> {
    let mut steps = vec![
        // mise.toml's postinstall hook runs `hk install --mise`, which registers the git hooks.
        Step::new("mise", &["install"], root),
        Step::new("cargo", &["fetch", "--locked"], root),
    ];
    steps.extend(
        plugin_dirs
            .iter()
            .map(|dir| Step::new("bun", &["install", "--frozen-lockfile"], dir)),
    );

    steps
}

/// Runs [`steps`] for the plugins under `root`.
///
/// # Errors
///
/// Fails when the plugins cannot be listed or a step cannot start.
pub fn run(root: &Path) -> anyhow::Result<ExitCode> {
    step::run(&steps(root, &plugins::dirs(root)?))
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::steps;
    use crate::step::Step;

    #[test]
    fn steps_install_tools_then_fetch_crates_then_each_plugins_packages() {
        let root = Path::new("/repo");
        let a = PathBuf::from("/repo/plugins/opencode/a");
        let b = PathBuf::from("/repo/plugins/opencode/b");

        let got = steps(root, &[a.clone(), b.clone()]);

        assert_eq!(
            got,
            [
                Step::new("mise", &["install"], root),
                Step::new("cargo", &["fetch", "--locked"], root),
                Step::new("bun", &["install", "--frozen-lockfile"], &a),
                Step::new("bun", &["install", "--frozen-lockfile"], &b),
            ]
        );
    }
}
