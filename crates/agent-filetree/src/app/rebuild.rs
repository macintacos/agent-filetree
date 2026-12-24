//! Rebuilding the companion from the checkout of agent-filetree its agent works in, and leaving to
//! start again as that build.

use std::path::{Path, PathBuf};

use agent_filetree::keymap::Action;
use agent_filetree::tree::Fs;

use super::{App, Flow, Notice};

const REBUILD: Action = Action {
    name: "rebuild",
    default_keys: &["R"],
    description: "in agent-filetree's own repo: rebuild and restart",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&REBUILD];

/// The file that marks a checkout of agent-filetree.
const MANIFEST: &str = "crates/agent-filetree/Cargo.toml";

/// How far a rebuild has come.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) enum Rebuild {
    #[default]
    Idle,
    /// The loop has yet to start the build of this checkout.
    Requested(PathBuf),
    Running,
    /// The new build is in place, and the companion leaves to start as it.
    Installed,
}

/// Performs `action` when it is this module's: requests a build of the checkout the agent works
/// in, unless one runs already, or says that there is none.
pub(super) fn perform(app: &mut App, action: &Action, fs: &impl Fs) -> Option<Flow> {
    if action != &REBUILD {
        return None;
    }

    if app.rebuild == Rebuild::Idle {
        let Some(checkout) = app.agent_directory().and_then(|dir| checkout_of(dir, fs)) else {
            app.notice = Some(Notice::NotOwnCheckout);
            return Some(Flow::Redraw);
        };
        app.rebuild = Rebuild::Requested(checkout);
    }
    app.notice = Some(Notice::Rebuilding);

    Some(Flow::Redraw)
}

/// The checkout of agent-filetree that holds `directory`.
fn checkout_of(directory: &Path, fs: &impl Fs) -> Option<PathBuf> {
    directory
        .ancestors()
        .find(|folder| fs.read_to_string(&folder.join(MANIFEST)).is_ok())
        .map(Path::to_path_buf)
}

impl App {
    /// The checkout to build, once per request.
    pub fn take_rebuild(&mut self) -> Option<PathBuf> {
        let Rebuild::Requested(checkout) = &mut self.rebuild else {
            return None;
        };
        let checkout = std::mem::take(checkout);
        self.rebuild = Rebuild::Running;

        Some(checkout)
    }

    /// Hears how the build ended: leaves once it is installed, and otherwise stays and logs why.
    pub fn rebuilt(&mut self, result: anyhow::Result<()>) -> Flow {
        if let Err(error) = result {
            tracing::warn!(error = format!("{error:#}"), "rebuild failed");
            self.rebuild = Rebuild::Idle;
            self.notice = Some(Notice::RebuildFailed);
            return Flow::Redraw;
        }

        self.rebuild = Rebuild::Installed;
        Flow::Quit
    }

    /// Whether the companion left to start again as the build a rebuild installed.
    pub fn is_rebuilt(&self) -> bool {
        self.rebuild == Rebuild::Installed
    }
}

#[cfg(test)]
mod tests {
    use agent_filetree::follow::Followed;

    use super::*;
    use crate::app::tests::{app, feed};
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs::{self, MemFs};

    /// A disk with a checkout of agent-filetree at `/w/tree`.
    fn checkout_fs() -> MemFs {
        MemFs {
            files: [(Path::new("/w/tree").join(MANIFEST), String::new())].into(),
            ..test_fs::fixture_fs()
        }
    }

    /// An app that shows a session in `directory`.
    fn app_in(directory: &str, fs: &MemFs) -> App {
        let mut app = app();
        let shown: Followed = test_fs::shows("ses_a", directory);
        flow_for_event(&mut app, AppEvent::Followed(shown), fs);

        app
    }

    #[test]
    fn builds_the_checkout_that_holds_the_agents_directory() {
        let fs = checkout_fs();

        for directory in ["/w/tree", "/w/tree/crates/core/src"] {
            let mut app = app_in(directory, &fs);

            feed(&mut app, "R", &fs);

            assert_eq!(app.take_rebuild(), Some("/w/tree".into()), "{directory}");
            assert_eq!(app.notice(), Some(Notice::Rebuilding), "{directory}");
        }
    }

    #[test]
    fn builds_nothing_for_an_agent_in_another_project() {
        let fs = checkout_fs();
        let mut app = app_in("/w/other", &fs);

        feed(&mut app, "R", &fs);

        assert_eq!(app.take_rebuild(), None);
        assert_eq!(app.notice(), Some(Notice::NotOwnCheckout));
    }

    #[test]
    fn one_build_runs_at_a_time_and_a_failed_one_can_be_tried_again() {
        let fs = checkout_fs();
        let mut app = app_in("/w/tree", &fs);
        feed(&mut app, "R", &fs);
        app.take_rebuild().unwrap();

        feed(&mut app, "R", &fs);
        assert_eq!(app.take_rebuild(), None);

        let flow = app.rebuilt(Err(anyhow::anyhow!("no")));
        assert_eq!(flow, Flow::Redraw);
        assert!(!app.is_rebuilt());

        feed(&mut app, "R", &fs);
        assert_eq!(app.take_rebuild(), Some("/w/tree".into()));
    }
}
