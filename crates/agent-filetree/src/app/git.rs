//! Git status reads landing in the tree and refreshing a shown diff. Also the `[branch_row]`
//! section.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use agent_filetree::config::Section;
use agent_filetree::git_status::{Branch, GitRead, LineCounts};
use agent_filetree::tree::Fs;
use agent_filetree::watch::{common_dir, git_dir};
use serde::Deserialize;

use super::{App, Flow};
use crate::ui::diff_line;

/// `[branch_row]`: whether the header's hint names the branch's upstream.
#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct BranchRowSection {
    pub upstream: bool,
}

impl Section for BranchRowSection {
    const NAME: &'static str = "branch_row";
}

/// What the last read of the shown root found, less the statuses the tree holds.
#[derive(Debug, PartialEq, Eq)]
pub struct RepoView {
    pub branch: Branch,
    /// Root-relative line counts of changed files.
    pub line_counts: HashMap<PathBuf, LineCounts>,
    /// The widest `+added -deleted` text; `None` when no file has counts.
    pub diff_width: Option<u16>,
}

impl RepoView {
    pub fn new(branch: Branch, line_counts: HashMap<PathBuf, LineCounts>) -> Self {
        let diff_width = line_counts
            .values()
            .map(|&counts| u16::try_from(diff_line(counts).width()).unwrap_or(u16::MAX))
            .max();
        Self {
            branch,
            line_counts,
            diff_width,
        }
    }
}

impl App {
    /// The folder name of the repo's main checkout while the root is the top of one of its other
    /// worktrees, whose own folder is named for a branch.
    pub fn main_checkout(&self) -> Option<&str> {
        self.repo.as_ref()?;
        self.main_checkout.as_deref()
    }

    /// The upstream's name for the header's hint to show; `None` without one, or while
    /// `[branch_row] upstream` is off.
    pub fn shown_upstream(&self) -> Option<&str> {
        let branch = &self.repo.as_ref()?.branch;
        branch
            .upstream
            .as_deref()
            .filter(|_| self.sections.branch_row.upstream)
    }
}

/// Stamps a read of the shown root onto the tree, keeps its branch and line counts, asks
/// again for a shown diff, and redraws; a read of another root from before a re-root is
/// ignored, and one matching what is already shown only refreshes the diff.
pub(super) fn refreshed(app: &mut App, read: GitRead, fs: &impl Fs) -> Flow {
    if read.root != app.root() {
        return Flow::Continue;
    }

    let (statuses, repo) = match read.repo {
        Some(repo) => (
            repo.statuses,
            Some(RepoView::new(repo.branch, repo.line_counts)),
        ),
        None => (HashMap::new(), None),
    };
    let queued = app.refresh_diff();
    if repo == app.repo && &statuses == app.tree.git_statuses() {
        return if queued { Flow::Redraw } else { Flow::Continue };
    }

    let keep = app.cursor_node();
    if app.repo.is_none() {
        app.main_checkout = main_checkout(app.root(), fs);
    }
    app.repo = repo;
    app.tree.set_git_statuses(statuses);
    app.refresh_rows(keep);

    Flow::Redraw
}

/// The folder name of the main checkout of the repo that `root` is another worktree's top of.
fn main_checkout(root: &Path, fs: &impl Fs) -> Option<String> {
    // A folder in the main checkout; a file at the top of a worktree or a submodule.
    fs.read_to_string(&root.join(".git")).ok()?;
    let git_dir = git_dir(root, fs)?;
    let shared = common_dir(&git_dir, fs)?;
    if shared == git_dir {
        return None;
    }

    let name = shared.file_name()?.to_string_lossy();
    if name.starts_with('.') {
        let checkout = shared.parent()?.file_name()?;
        Some(checkout.to_string_lossy().into_owned())
    } else {
        Some(name.strip_suffix(".git").unwrap_or(&name).to_owned())
    }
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
                    upstream: None,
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
    fn a_read_matching_what_is_shown_is_ignored() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        let statuses = [("README.md", GitStatus::Modified)];
        flow_for_event(&mut app, read(ROOT, Some(&statuses)), &fs);

        let flow = flow_for_event(&mut app, read(ROOT, Some(&statuses)), &fs);

        assert_eq!(flow, Flow::Continue);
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
        assert!(app.repo().is_none());

        flow_for_event(&mut app, event, &fs);

        let repo = app.repo().unwrap();
        assert_eq!(repo.branch.head, Head::Branch("main".into()));
        assert_eq!(repo.line_counts[Path::new("README.md")], counts);
        app.re_root(&Path::new(ROOT).join("crates"), None, &fs);
        assert!(app.repo().is_none());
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
        assert!(app.repo().is_none());
    }

    #[test]
    fn the_diff_width_is_the_widest_files_counts() {
        let branch = Branch {
            head: Head::Branch("main".into()),
            upstream: None,
            ahead_behind: None,
            dirty: 2,
        };
        let counts = |added, deleted| LineCounts { added, deleted };
        let line_counts = HashMap::from([
            (PathBuf::from("a"), counts(12, 3)),
            (PathBuf::from("b"), counts(1, 0)),
        ]);

        assert_eq!(
            RepoView::new(branch.clone(), line_counts).diff_width,
            Some(6)
        );
        assert_eq!(RepoView::new(branch, HashMap::new()).diff_width, None);
    }
}
