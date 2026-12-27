//! Whether the companion's pane is on screen, heard from Rex as the session's layout changes.

use std::ffi::{OsStr, OsString};
use std::process::Stdio;
use std::time::Duration;

use anyhow::Context;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;

use super::{OwnBlock, Visibility, place};

/// Prints the session's layout as a line of JSON, now and after it changes. One line stands for all
/// the changes of 50 ms, because dragging a pane's border makes many.
const LAYOUTS: &str = r#"
local pending
local function send()
  pending = nil
  print(rex.json.encode(rex.session.view{}))
end
rex.on("session_view_changed", function()
  pending = pending or rex.after(0.05, send)
end)
send()
"#;

/// Sends whether `own` is on screen, now and after each change of its session's layout, until
/// `news` closes. While `rex`, a name looked up on `PATH` or a path, can't say, the pane counts as
/// shown, and `rex` is started again every `retry`.
pub async fn watch_visibility(
    rex: OsString,
    own: OwnBlock,
    retry: Duration,
    news: mpsc::Sender<Visibility>,
) {
    while !news.is_closed() {
        if let Err(error) = follow_layouts(&rex, &own, &news).await {
            tracing::info!(error = format!("{error:#}"), "layouts not followed");
        }

        // Fails only once `news` has closed.
        let _ = news.send(Visibility::Shown).await;
        tokio::time::sleep(retry).await;
    }
}

/// Sends what each layout `rex` prints says of `own`, until `news` closes.
///
/// # Errors
///
/// When `rex` can't start or stops, or a layout doesn't hold `own`, as once its window has moved
/// to another session.
async fn follow_layouts(
    rex: &OsStr,
    own: &OwnBlock,
    news: &mpsc::Sender<Visibility>,
) -> anyhow::Result<()> {
    let running = || format!("running {}", rex.display());
    let mut child = Command::new(rex)
        .args(["--autostart=false", "do", "-s"])
        .arg(own.as_os_str())
        .args(["-e", LAYOUTS])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .with_context(running)?;
    let layouts = child.stdout.take().expect("stdout is piped");

    let mut layouts = BufReader::new(layouts).lines();
    while let Some(layout) = layouts.next_line().await.with_context(running)? {
        let place = place::find(layout.as_bytes(), own)?;
        if news.send(place.visibility).await.is_err() {
            return Ok(());
        }
    }

    anyhow::bail!("rex stopped: {}", child.wait().await.with_context(running)?)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    use nix::unistd::Pid;
    use tokio::task::JoinHandle;

    use super::*;
    use crate::is_running;
    use crate::rex::place::tests::{view, window_of};

    /// Longer than a test runs.
    const NEVER: Duration = Duration::from_hours(1);

    /// The layout of a session that shows the tree's window, or another one.
    fn layout(visibility: Visibility) -> String {
        let active = match visibility {
            Visibility::Shown => "window:w",
            Visibility::Hidden => "window:other",
        };
        let view = view(active, &[window_of("window:w", "block:agent", None)]);

        String::from_utf8(view).unwrap()
    }

    /// Watches the tree's pane through a `rex` in `dir` that prints `layouts`, then runs `after`.
    fn watch(
        dir: &Path,
        layouts: &[Visibility],
        after: &str,
        retry: Duration,
    ) -> (JoinHandle<()>, mpsc::Receiver<Visibility>) {
        let lines: String = layouts.iter().map(|&shown| layout(shown) + "\n").collect();
        fs::write(dir.join("layouts"), lines).unwrap();
        let rex = dir.join("rex");
        let script = format!("#!/bin/sh\ncd '{}'\ncat layouts\n{after}\n", dir.display());
        fs::write(&rex, script).unwrap();
        fs::set_permissions(&rex, fs::Permissions::from_mode(0o755)).unwrap();

        let own = OwnBlock::new(Some("block:tree".into())).unwrap();
        let (news, seen) = mpsc::channel(8);
        let watching = tokio::spawn(watch_visibility(rex.into(), own, retry, news));

        (watching, seen)
    }

    #[tokio::test]
    async fn each_layout_says_whether_the_pane_is_on_screen() {
        let dir = tempfile::tempdir().unwrap();
        let layouts = [Visibility::Hidden, Visibility::Shown, Visibility::Hidden];

        let (watching, mut seen) = watch(dir.path(), &layouts, "exec sleep 60", NEVER);

        for visibility in layouts {
            assert_eq!(seen.recv().await, Some(visibility));
        }
        watching.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn the_pane_counts_as_shown_while_rex_cannot_say() {
        let dir = tempfile::tempdir().unwrap();
        for after in ["exit 1", "echo null; exec sleep 60"] {
            let (watching, mut seen) = watch(
                dir.path(),
                &[Visibility::Hidden],
                after,
                Duration::from_secs(30),
            );

            for _ in 0..2 {
                assert_eq!(seen.recv().await, Some(Visibility::Hidden), "{after}");
                assert_eq!(seen.recv().await, Some(Visibility::Shown), "{after}");
            }
            watching.abort();
        }
    }

    #[tokio::test]
    async fn rex_ends_with_the_watch() {
        let dir = tempfile::tempdir().unwrap();
        let (watching, mut seen) = watch(
            dir.path(),
            &[Visibility::Hidden],
            "echo $$ > pid.new; mv pid.new pid; exec sleep 60",
            NEVER,
        );
        seen.recv().await.unwrap();
        let pid = dir.path().join("pid");
        while !pid.exists() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let rex = Pid::from_raw(fs::read_to_string(pid).unwrap().trim().parse().unwrap());

        watching.abort();

        let ended = async {
            while is_running(rex) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let limit = Duration::from_secs(20);
        tokio::time::timeout(limit, ended).await.unwrap();
    }
}
