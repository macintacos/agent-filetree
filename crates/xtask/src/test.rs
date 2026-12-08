//! `xtask test`: the repo's test suites, run in order.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::Context;

/// A suite `xtask test` can run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Target {
    /// cargo test --workspace --locked
    Rust,
    /// bun test in each plugin under plugins/opencode
    Plugins,
    /// bun test ./scripts/
    Scripts,
    /// the scrub check's tests (mise run scrub-test)
    Scrub,
    /// the try task's tests (mise run try-test)
    Try,
}

/// One command of a suite, run in `dir`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub program: &'static str,
    pub args: &'static [&'static str],
    pub dir: PathBuf,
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
    let step_in = |program, args, dir: &Path| Step {
        program,
        args,
        dir: dir.to_path_buf(),
    };

    targets
        .iter()
        .flat_map(|target| match target {
            Target::Rust => vec![step_in("cargo", &["test", "--workspace", "--locked"], root)],
            Target::Plugins => plugin_dirs
                .iter()
                .map(|dir| step_in("bun", &["test"], dir))
                .collect(),
            Target::Scripts => vec![step_in("bun", &["test", "./scripts/"], root)],
            Target::Scrub => vec![step_in("mise", &["run", "scrub-test"], root)],
            Target::Try => vec![step_in("mise", &["run", "try-test"], root)],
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
    let plugin_dirs = plugin_dirs(root)?;

    for step in steps(root, &plugin_dirs, targets) {
        let status = std::process::Command::new(step.program)
            .args(step.args)
            .current_dir(&step.dir)
            .status()
            .with_context(|| format!("running {} {}", step.program, step.args.join(" ")))?;
        if !status.success() {
            return Ok(status
                .code()
                .and_then(|code| u8::try_from(code).ok())
                .map_or(ExitCode::FAILURE, ExitCode::from));
        }
    }

    Ok(ExitCode::SUCCESS)
}

/// The directories under `plugins/opencode/`, sorted, skipping names that start with `.` as
/// a shell glob does.
fn plugin_dirs(root: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let parent = root.join("plugins/opencode");
    let mut dirs = Vec::new();
    for entry in
        std::fs::read_dir(&parent).with_context(|| format!("listing {}", parent.display()))?
    {
        let entry = entry?;
        let path = entry.path();
        if !entry.file_name().as_encoded_bytes().starts_with(b".") && path.is_dir() {
            dirs.push(path);
        }
    }
    dirs.sort();

    Ok(dirs)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{Step, Target, plugin_dirs, steps};

    fn step(program: &'static str, args: &'static [&'static str], dir: &Path) -> Step {
        Step {
            program,
            args,
            dir: dir.to_path_buf(),
        }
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
                step("bun", &["test", "./scripts/"], root),
                step("mise", &["run", "scrub-test"], root),
                step("mise", &["run", "try-test"], root),
            ]
        );
    }

    #[test]
    fn given_targets_run_only_those_in_order() {
        let root = Path::new("/repo");

        let got = steps(root, &[], &[Target::Try, Target::Rust]);

        assert_eq!(
            got,
            [
                step("mise", &["run", "try-test"], root),
                step("cargo", &["test", "--workspace", "--locked"], root),
            ]
        );
    }

    #[test]
    fn plugin_dirs_lists_visible_directories_sorted() {
        let root = tempfile::tempdir().unwrap();
        let parent = root.path().join("plugins/opencode");
        for name in ["b", "a", ".hidden"] {
            std::fs::create_dir_all(parent.join(name)).unwrap();
        }
        std::fs::write(parent.join("file"), "").unwrap();

        let got = plugin_dirs(root.path()).unwrap();

        assert_eq!(got, [parent.join("a"), parent.join("b")]);
    }
}
