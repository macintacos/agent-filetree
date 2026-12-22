//! The companion's own Rex block, and running `rex` to completion.

use std::ffi::{OsStr, OsString};
use std::process::{Command, Stdio};

use anyhow::Context;

/// The Rex block the companion runs in, never empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnBlock(OsString);

impl OwnBlock {
    /// The block `rex_block`, the raw `REX_BLOCK`, names; `None` when unset or empty, which
    /// means the companion is not in Rex.
    #[must_use]
    pub fn new(rex_block: Option<OsString>) -> Option<Self> {
        rex_block.filter(|block| !block.is_empty()).map(Self)
    }

    #[must_use]
    pub(crate) fn as_os_str(&self) -> &OsStr {
        &self.0
    }
}

/// Runs `rex`, a name looked up on `PATH` or a path, with `args` and no stdin, and waits for
/// it to exit.
///
/// # Errors
///
/// When it can't start, or exits with a failure; the latter's text holds the exit status and
/// rex's stderr.
pub(crate) fn run(rex: &OsStr, args: &[&str]) -> anyhow::Result<()> {
    let output = Command::new(rex)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("running {}", rex.display()))?;
    anyhow::ensure!(
        output.status.success(),
        "{}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    );

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_own_block_needs_a_non_empty_rex_block() {
        assert_eq!(OwnBlock::new(None), None);
        assert_eq!(OwnBlock::new(Some("".into())), None);
        assert_eq!(
            OwnBlock::new(Some("block:T".into())),
            Some(OwnBlock("block:T".into()))
        );
    }
}
