//! Git status reads landing in the tree and refreshing a shown diff. Also finds and names the
//! project that holds the root, and holds the `[branch_row]` section.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use agent_filetree::config::Section;
use agent_filetree::git_status::{Branch, GitRead, Head, LineCounts, Since};
use agent_filetree::review::Base;
use agent_filetree::tree::Fs;
use agent_filetree::watch::{common_dir, git_dir, project_of};
use serde::Deserialize;

use super::{App, Cause, Flow};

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
    /// Root-relative line counts of changed files, and each folder's sum.
    pub line_counts: HashMap<PathBuf, LineCounts>,
    /// What changed since the branch started, when git can say.
    since: Option<Since>,
    /// The root git counted the lines for; `None` until its first read of a new root.
    pub(super) counted_root: Option<PathBuf>,
}

impl RepoView {
    pub fn new(branch: Branch, line_counts: HashMap<PathBuf, LineCounts>) -> Self {
        Self {
            branch,
            line_counts,
            since: None,
            counted_root: None,
        }
    }

    /// The lines the root-relative `path` changed since the branch started, or else since the last
    /// commit; `None` when it did not change.
    pub fn counts_since(&self, path: &Path) -> Option<LineCounts> {
        let counts = match &self.since {
            Some(since) => &since.line_counts,
            None => &self.line_counts,
        };

        counts.get(path).copied()
    }
}

impl App {
    /// The top of the project that holds the root: its git worktree, or the root itself outside git.
    pub fn project(&self) -> &Path {
        &self.project
    }

    /// The folder name of the repo's main checkout while the project is another of its worktrees,
    /// whose own folder is named for a branch.
    pub fn main_checkout(&self) -> Option<&str> {
        self.main_checkout.as_deref()
    }

    /// Finds the project that holds the root. Until its first call, the project is the root itself.
    pub fn note_project(&mut self, fs: &impl Fs) {
        self.project = project_of(self.root(), fs).to_path_buf();
        self.main_checkout = main_checkout(&self.project, fs);
    }

    /// What a diff is compared with, once git has said where the branch started.
    pub(super) fn base(&self) -> Option<&Base> {
        let since = self.repo.as_ref()?.since.as_ref()?;
        Some(&since.base)
    }

    /// Whether the last read of git saw `branch` checked out, `None` being a detached HEAD.
    pub(super) fn is_checked_out(&self, branch: Option<&str>) -> bool {
        self.repo.as_ref().is_some_and(|repo| {
            let seen = match &repo.branch.head {
                Head::Branch(name) => Some(name.as_str()),
                Head::Detached(_) => None,
            };
            seen == branch
        })
    }

    /// Whether the file or folder at `path` differs from the branch's start.
    pub(super) fn is_changed_since_start(&self, path: &Path) -> bool {
        let since = self.repo.as_ref().and_then(|repo| repo.since.as_ref());
        self.tree
            .relative(path)
            .zip(since)
            .is_some_and(|(path, since)| since.line_counts.contains_key(&*path))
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

    let (mut statuses, tracked_ignored, repo) = match read.repo {
        Some(repo) => (
            repo.statuses,
            repo.tracked_ignored,
            Some(RepoView {
                since: repo.since,
                counted_root: Some(read.root),
                ..RepoView::new(repo.branch, repo.line_counts)
            }),
        ),
        None => (HashMap::new(), HashSet::new(), None),
    };
    app.keep_ignored(&mut statuses, tracked_ignored, fs);
    // Both, with no short circuit.
    let queued = app.refresh_diff() | app.reread_review();
    if repo == app.repo && &statuses == app.tree.git_statuses() {
        return if queued { Flow::Redraw } else { Flow::Continue };
    }

    app.note_recounted(repo.as_ref());
    // A repo may have appeared at or above the root, or gone away, since the project was found.
    app.note_project(fs);
    app.repo = repo;
    app.tree.set_git_statuses(statuses);
    app.refresh_rows(Cause::Agent);

    Flow::Redraw
}

/// The folder name of the main checkout of the repo that `project` is another worktree's top of.
fn main_checkout(project: &Path, fs: &impl Fs) -> Option<String> {
    // A folder in the main checkout; a file at the top of a worktree or a submodule.
    fs.read_to_string(&project.join(".git")).ok()?;
    let git_dir = git_dir(project, fs)?;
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
pub(crate) mod tests {
    use std::path::{Path, PathBuf};

    use agent_filetree::git_status::Repo;
    use agent_filetree::tree::GitStatus;

    use super::*;
    use crate::app::tests::{app, feed};
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs::{self, ROOT};

    pub(crate) fn repo_of(statuses: &[(&str, GitStatus)], counts: &[(&str, LineCounts)]) -> Repo {
        Repo {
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
            line_counts: counts
                .iter()
                .map(|&(path, counts)| (PathBuf::from(path), counts))
                .collect(),
            since: None,
            tracked_ignored: [].into(),
        }
    }

    fn read(root: &str, statuses: Option<&[(&str, GitStatus)]>) -> AppEvent {
        AppEvent::GitRead(GitRead {
            root: PathBuf::from(root),
            repo: statuses.map(|statuses| repo_of(statuses, &[])),
        })
    }

    /// Hears a git read of the shown root that finds `statuses` and `counts`.
    pub(crate) fn hear_git(
        app: &mut App,
        statuses: &[(&str, GitStatus)],
        counts: &[(&str, LineCounts)],
    ) {
        let read = GitRead {
            root: app.root().to_path_buf(),
            repo: Some(repo_of(statuses, counts)),
        };
        flow_for_event(app, AppEvent::GitRead(read), &test_fs::fixture_fs());
    }

    /// Hears a git read of the shown root on `topic`, a branch off `main` whose commits changed
    /// `counts`, with nothing changed since the last.
    pub(crate) fn hear_branch(app: &mut App, counts: &[(&str, LineCounts)]) {
        let since = Since {
            base: Base {
                commit: "start".into(),
                name: Some("main".into()),
            },
            line_counts: repo_of(&[], counts).line_counts,
        };
        let mut repo = Repo {
            since: Some(since),
            ..repo_of(&[], &[])
        };
        repo.branch.head = Head::Branch("topic".into());
        let read = GitRead {
            root: app.root().to_path_buf(),
            repo: Some(repo),
        };
        flow_for_event(app, AppEvent::GitRead(read), &test_fs::fixture_fs());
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
}
