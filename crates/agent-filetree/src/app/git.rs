//! Git status reads landing in the tree.

use std::collections::HashMap;

use agent_filetree::git_status::GitRead;

use super::{App, Flow};

/// Stamps a read of the shown root onto the tree, keeps its branch and line counts, and
/// redraws; a read of another root, from
/// before a re-root, is dropped.
pub(super) fn refreshed(app: &mut App, read: GitRead) -> Flow {
    if read.root != app.root() {
        return Flow::Continue;
    }

    let keep = app.cursor_node();
    let (branch, statuses, line_counts) = match read.repo {
        Some(repo) => (Some(repo.branch), repo.statuses, repo.line_counts),
        None => (None, HashMap::new(), HashMap::new()),
    };
    app.branch = branch;
    app.line_counts = line_counts;
    app.tree.set_git_statuses(statuses);
    app.refresh_rows(keep);

    Flow::Redraw
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};

    use agent_filetree::git_status::{Branch, Head, LineCounts, Repo};
    use agent_filetree::tree::GitStatus;

    use super::*;
    use crate::app::tests::{app, feed};
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs::{self, ROOT};

    fn read(root: &str, statuses: Option<&[(&str, GitStatus)]>) -> AppEvent {
        AppEvent::GitRead(GitRead {
            root: PathBuf::from(root),
            repo: statuses.map(|statuses| Repo {
                branch: Branch {
                    head: Head::Branch("main".into()),
                    ahead_behind: None,
                    dirty: statuses.len(),
                },
                statuses: statuses
                    .iter()
                    .map(|&(path, status)| (PathBuf::from(path), status))
                    .collect(),
                line_counts: HashMap::new(),
            }),
        })
    }

    fn status(app: &App, path: &str) -> Option<GitStatus> {
        let id = app.tree().find(Path::new(path)).unwrap();
        app.tree().node(id).git_status()
    }

    #[test]
    fn re_rooting_asks_for_git() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        app.take_git_request();
        let crates = Path::new(ROOT).join("crates");

        app.re_root(&crates, None, &fs);

        assert_eq!(app.take_git_request(), Some(crates));
        feed(&mut app, "-", &fs);
        assert_eq!(app.take_git_request(), Some(PathBuf::from(ROOT)));
    }

    #[test]
    fn a_read_stamps_statuses_and_redraws() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        let flow = flow_for_event(
            &mut app,
            read(ROOT, Some(&[("README.md", GitStatus::Modified)])),
            &fs,
        );

        assert_eq!(flow, Flow::Redraw);
        assert_eq!(status(&app, "README.md"), Some(GitStatus::Modified));
    }

    #[test]
    fn a_read_for_another_root_is_dropped() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        let flow = flow_for_event(
            &mut app,
            read("/elsewhere", Some(&[("README.md", GitStatus::Modified)])),
            &fs,
        );

        assert_eq!(flow, Flow::Continue);
        assert_eq!(status(&app, "README.md"), None);
    }

    #[test]
    fn a_read_shows_the_branch_and_line_counts_until_the_root_changes() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        let mut event = read(ROOT, Some(&[("README.md", GitStatus::Modified)]));
        let AppEvent::GitRead(GitRead {
            repo: Some(repo), ..
        }) = &mut event
        else {
            unreachable!()
        };
        let counts = LineCounts {
            added: 3,
            deleted: 1,
        };
        repo.line_counts.insert(PathBuf::from("README.md"), counts);
        assert!(app.branch().is_none() && app.line_counts().is_none());

        flow_for_event(&mut app, event, &fs);

        assert_eq!(app.branch().unwrap().head, Head::Branch("main".into()));
        assert_eq!(app.line_counts().unwrap()[Path::new("README.md")], counts);
        app.re_root(&Path::new(ROOT).join("crates"), None, &fs);
        assert!(app.branch().is_none() && app.line_counts().is_none());
    }

    #[test]
    fn a_read_outside_a_repo_clears_the_statuses() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        flow_for_event(
            &mut app,
            read(ROOT, Some(&[("README.md", GitStatus::Modified)])),
            &fs,
        );

        flow_for_event(&mut app, read(ROOT, None), &fs);

        assert_eq!(status(&app, "README.md"), None);
        assert!(app.branch().is_none() && app.line_counts().is_none());
    }
}
