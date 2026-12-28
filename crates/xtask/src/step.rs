//! The command a subcommand runs, and the runners they share.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use anyhow::{Context, bail};

/// One command, run in `dir`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub program: &'static str,
    pub args: &'static [&'static str],
    pub dir: PathBuf,
}

impl Step {
    /// A step that runs `program` with `args` in `dir`.
    #[must_use]
    pub fn new(program: &'static str, args: &'static [&'static str], dir: &Path) -> Self {
        Self {
            program,
            args,
            dir: dir.to_path_buf(),
        }
    }
}

/// Runs `steps` in order with inherited stdio, stopping at the first that fails and
/// returning its exit code (1 when a signal killed it).
///
/// # Errors
///
/// Fails when a step cannot start.
pub fn run(steps: &[Step]) -> anyhow::Result<ExitCode> {
    first_failure(steps.iter().map(exit_code))
}

/// The first error or failing exit code in `results`, or success. Pulls lazily, so nothing
/// after the first failure runs.
///
/// # Errors
///
/// Returns the first error in `results`.
pub fn first_failure(
    results: impl IntoIterator<Item = anyhow::Result<ExitCode>>,
) -> anyhow::Result<ExitCode> {
    for result in results {
        let code = result?;
        if code != ExitCode::SUCCESS {
            return Ok(code);
        }
    }

    Ok(ExitCode::SUCCESS)
}

/// Runs `command` with no stdin and returns its stdout.
///
/// # Errors
///
/// Fails when it cannot start, exits non-zero, or prints output that is not UTF-8.
pub fn stdout_of(command: &mut Command) -> anyhow::Result<String> {
    let words: Vec<_> = std::iter::once(command.get_program())
        .chain(command.get_args())
        .map(|word| word.to_string_lossy().into_owned())
        .collect();
    let label = words.join(" ");

    let output = command
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("running {label}"))?;
    if !output.status.success() {
        // Some tools, such as `shasum -c` and `gh pr checks`, say what failed on stdout.
        let printed = [&output.stderr, &output.stdout]
            .map(|text| String::from_utf8_lossy(text).trim().to_owned())
            .join("\n");
        let printed = printed.trim();
        let separator = if printed.is_empty() { "" } else { ": " };
        bail!("{label} failed ({}){separator}{printed}", output.status);
    }

    String::from_utf8(output.stdout).with_context(|| format!("reading the output of {label}"))
}

fn exit_code(step: &Step) -> anyhow::Result<ExitCode> {
    let status = Command::new(step.program)
        .args(step.args)
        .current_dir(&step.dir)
        .status()
        .with_context(|| format!("running {} {}", step.program, step.args.join(" ")))?;

    Ok(if status.success() {
        ExitCode::SUCCESS
    } else {
        status
            .code()
            .and_then(|code| u8::try_from(code).ok())
            .map_or(ExitCode::FAILURE, ExitCode::from)
    })
}

#[cfg(test)]
mod tests {
    use std::process::ExitCode;

    use super::first_failure;

    fn then_panic() -> impl Iterator<Item = anyhow::Result<ExitCode>> {
        std::iter::from_fn(|| panic!("pulled past the first failure"))
    }

    #[test]
    fn returns_the_first_failing_code_and_pulls_nothing_after_it() {
        let results = [Ok(ExitCode::SUCCESS), Ok(ExitCode::from(3))]
            .into_iter()
            .chain(then_panic());

        assert_eq!(first_failure(results).unwrap(), ExitCode::from(3));
    }

    #[test]
    fn propagates_the_first_error_and_pulls_nothing_after_it() {
        let results = [Ok(ExitCode::SUCCESS), Err(anyhow::anyhow!("boom"))]
            .into_iter()
            .chain(then_panic());

        assert_eq!(first_failure(results).unwrap_err().to_string(), "boom");
    }

    #[test]
    fn succeeds_when_every_result_succeeds() {
        let results = [Ok(ExitCode::SUCCESS), Ok(ExitCode::SUCCESS)];

        assert_eq!(first_failure(results).unwrap(), ExitCode::SUCCESS);
    }
}
