//! The commit a branch started from.

use std::io;
use std::path::Path;

use crate::git_status::GitRunner;

/// What a review compares the work tree with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Base {
    /// The commit's full hash.
    pub commit: String,
    /// What the branch forks from there, such as `main`; `None` when it is the last commit, for
    /// want of anything to fork from.
    pub name: Option<String>,
}

/// Where `branch`, checked out at `root`, started: at its fork from the branch it was created from,
/// else from the default branch. The default branch itself starts at what its remote has. `branch`
/// is `None` on a detached HEAD.
///
/// The branch it was created from no longer counts once the default branch holds the fork, as when
/// that branch merged and this one was rebased.
///
/// `None` when the repo has no commit yet.
pub fn find_base(root: &Path, branch: Option<&str>, git: GitRunner) -> Option<Base> {
    let repo = Repo { root, git };
    let head = repo.line(&["rev-parse", "--verify", "--quiet", "HEAD"])?;
    let base = |(commit, name)| Base {
        commit,
        name: Some(name),
    };

    let default = repo.default_branch();
    let default_fork = default.as_ref().and_then(|default| {
        if branch != Some(default.as_str()) {
            return Some((repo.fork_from(default)?, default.clone()));
        }
        let upstream = format!("origin/{default}");
        Some((repo.merge_base(&[&upstream])?, upstream))
    });
    let parent_fork = branch
        .and_then(|branch| repo.parent_of(branch))
        .filter(|parent| Some(parent) != default.as_ref())
        .and_then(|parent| Some((repo.fork_from(&parent)?, parent)))
        .filter(|(commit, _)| {
            let is_past = default_fork.as_ref().is_some_and(|(default_commit, _)| {
                default_commit != commit && repo.is_ancestor(commit, default_commit)
            });
            !is_past
        });

    let last_commit = Base {
        commit: head,
        name: None,
    };
    Some(parent_fork.or(default_fork).map_or(last_commit, base))
}

impl Base {
    /// Where the branch checked out in the work tree that holds `dir` started; `None` when its repo
    /// has no commit yet.
    pub(crate) fn of_work_tree(dir: &Path, git: GitRunner) -> Option<Base> {
        let branch = ask(git, dir, &["symbolic-ref", "--quiet", "--short", "HEAD"]);
        find_base(dir, branch.as_deref(), git)
    }
}

/// Asks git about the repo at `root`.
struct Repo<'a> {
    root: &'a Path,
    git: GitRunner,
}

impl Repo<'_> {
    /// The first line git prints for `args`.
    fn line(&self, args: &[&str]) -> Option<String> {
        let text = ask(self.git, self.root, args)?;
        text.lines().next().map(str::to_owned)
    }

    fn exists(&self, rev: &str) -> bool {
        let commit = format!("{rev}^{{commit}}");
        self.line(&["rev-parse", "--verify", "--quiet", &commit])
            .is_some()
    }

    fn is_ancestor(&self, ancestor: &str, commit: &str) -> bool {
        self.merge_base_of(ancestor, &[commit]).as_deref() == Some(ancestor)
    }

    fn merge_base(&self, refs: &[&str]) -> Option<String> {
        self.merge_base_of("HEAD", refs)
    }

    /// The newest commit that `commit` shares with any of `refs`.
    fn merge_base_of(&self, commit: &str, refs: &[&str]) -> Option<String> {
        let args: Vec<_> = ["merge-base", commit]
            .into_iter()
            .chain(refs.iter().copied())
            .collect();
        self.line(&args)
    }

    /// Where HEAD left the branch, tag or commit `name`, or its remote's branch of that name when
    /// that one is ahead.
    fn fork_from(&self, name: &str) -> Option<String> {
        let upstream = format!("origin/{name}");
        let refs: Vec<_> = [upstream.as_str(), name]
            .into_iter()
            .filter(|name| self.exists(name))
            .collect();
        if refs.is_empty() {
            return None;
        }

        self.merge_base(&refs)
    }

    /// The branch `origin` checks out, else the first usual name there is.
    fn default_branch(&self) -> Option<String> {
        if let Some(head) = self.line(&["symbolic-ref", "--short", "refs/remotes/origin/HEAD"]) {
            return Some(head.strip_prefix("origin/").unwrap_or(&head).to_owned());
        }

        ["main", "master", "trunk"]
            .into_iter()
            .find(|name| self.exists(name) || self.exists(&format!("origin/{name}")))
            .map(str::to_owned)
    }

    /// The branch that `branch` was created from, without its remote, as its reflog tells.
    fn parent_of(&self, branch: &str) -> Option<String> {
        let log = self.reflog(&format!("refs/heads/{branch}"))?;
        let (commit, created) = log.lines().next_back()?.split_once(' ')?;
        let source = created.strip_prefix("branch: Created from ")?;
        let source = if source == "HEAD" {
            self.left_for(branch, commit)?
        } else {
            source.to_owned()
        };

        let full = self.line(&["rev-parse", "--symbolic-full-name", &source])?;
        let name = full.strip_prefix("refs/heads/").or_else(|| {
            let (_, name) = full.strip_prefix("refs/remotes/")?.split_once('/')?;
            Some(name)
        })?;
        (name != branch).then(|| name.to_owned())
    }

    /// What HEAD was on when it moved to `branch` at `commit`.
    fn left_for(&self, branch: &str, commit: &str) -> Option<String> {
        let log = self.reflog("HEAD")?;
        // The commit tells this move from one to an earlier branch of the same name.
        log.lines().rev().find_map(|entry| {
            let (at, subject) = entry.split_once(' ')?;
            let (from, to) = subject
                .strip_prefix("checkout: moving from ")?
                .split_once(" to ")?;
            (at == commit && to == branch).then(|| from.to_owned())
        })
    }

    /// The commit and the subject of each of the ref's entries, the latest first.
    fn reflog(&self, name: &str) -> Option<String> {
        ask(
            self.git,
            self.root,
            &["reflog", "show", "--format=%H %gs", name],
        )
    }
}

/// What git prints for `args` in `dir`, without its last newline; `None` when it fails or prints
/// nothing.
pub(super) fn ask(git: GitRunner, dir: &Path, args: &[&str]) -> Option<String> {
    let args: Vec<_> = std::iter::once("--no-optional-locks")
        .chain(args.iter().copied())
        .collect();
    let output = git(dir, &args)
        .inspect_err(|error| {
            let could_not_run = error.is::<io::Error>();
            let error = format!("{error:#}");
            // Git also exits unsuccessfully to answer no, as for a ref there isn't.
            if could_not_run {
                tracing::warn!(error, "git could not run");
            } else {
                tracing::debug!(error, "git had no answer");
            }
        })
        .ok()?;
    let text = String::from_utf8_lossy(&output);
    let text = text.strip_suffix('\n').unwrap_or(&text);

    (!text.is_empty()).then(|| text.to_owned())
}
