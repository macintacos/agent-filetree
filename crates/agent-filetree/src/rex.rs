//! The companion's own Rex block, running `rex` to completion, and the [`Link`] that asks Rex
//! for things off the UI loop.

use std::ffi::{OsStr, OsString};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use anyhow::Context;
use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;

mod device;
mod host_mouse;
mod link;
mod place;
mod status;
mod visibility;

pub use device::Device;
pub use host_mouse::HostMouse;
pub use link::{Blocks, Float, Link, News, Request};
pub use place::{Focus, Place, Share, Side, Visibility, Window};
pub use status::{AgentStatus, ReportedState};
pub use visibility::watch_visibility;

/// How long one call of `rex` may take. Each returns as soon as Rex has done what it asks, so past
/// this the server is stuck.
pub const CALL_LIMIT: Duration = Duration::from_secs(5);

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
/// it to exit, for [`CALL_LIMIT`] at most.
///
/// # Errors
///
/// When it can't start, takes longer than the limit, or exits with a failure, whose text holds
/// the exit status and rex's stderr.
pub(crate) fn run(rex: &OsStr, args: &[&str]) -> anyhow::Result<()> {
    output(rex, args).map(drop)
}

/// Does what [`run`] does, and returns what `rex` printed.
///
/// # Errors
///
/// As [`run`].
fn output(rex: &OsStr, args: &[&str]) -> anyhow::Result<Vec<u8>> {
    output_within(CALL_LIMIT, rex, args)
}

/// Does what [`output`] does, killing `rex` and its children once `limit` has passed.
fn output_within(limit: Duration, rex: &OsStr, args: &[&str]) -> anyhow::Result<Vec<u8>> {
    let running = || format!("running {}", rex.display());
    let child = Command::new(rex)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .with_context(running)?;
    let process_group = Pid::from_raw(i32::try_from(child.id()).expect("a pid fits in i32"));

    // Never joined, so that a child of `rex` that left its group can't hold up the caller; it
    // ends with the last process that holds the output open.
    let (done, output) = mpsc::channel();
    thread::spawn(move || {
        // Fails only once the limit has passed.
        let _ = done.send(child.wait_with_output());
    });
    let Ok(output) = output.recv_timeout(limit) else {
        let _ = killpg(process_group, Signal::SIGKILL);
        anyhow::bail!("{}: no answer in {limit:?}", rex.display());
    };

    let output = output.with_context(running)?;
    anyhow::ensure!(
        output.status.success(),
        "{}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    );

    Ok(output.stdout)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::time::Instant;

    use super::*;
    use crate::is_running;

    #[test]
    fn a_rex_past_the_limit_is_killed_with_its_children() {
        let dir = tempfile::tempdir().unwrap();
        let rex = dir.path().join("rex");
        let child = dir.path().join("child");
        let script = format!(
            "#!/bin/sh\nsleep 30 &\necho $! > '{}'\nwait\n",
            child.display()
        );
        fs::write(&rex, script).unwrap();
        fs::set_permissions(&rex, fs::Permissions::from_mode(0o755)).unwrap();
        let started = Instant::now();

        let error = output_within(Duration::from_secs(2), rex.as_os_str(), &[]).unwrap_err();

        assert!(error.to_string().contains("no answer"), "{error:#}");
        assert!(started.elapsed() < Duration::from_secs(20));
        let child = fs::read_to_string(child).unwrap().trim().parse().unwrap();
        while is_running(Pid::from_raw(child)) {
            assert!(started.elapsed() < Duration::from_secs(20));
            thread::sleep(Duration::from_millis(20));
        }
    }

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
