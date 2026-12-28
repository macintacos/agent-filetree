//! `xtask release`: merges a release's pull request, tags the merged commit, and checks the
//! release that the tag publishes.

mod check;

use std::path::Path;
use std::process::{Command, ExitCode};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, bail, ensure};
use serde_json::Value;

use crate::commands::release_notes;
use crate::git::git;
use crate::step::stdout_of;

const CI: &str = "CI";
const RELEASE: &str = "Release";

/// The `name:` of each workflow a release's pull request starts.
const PR_WORKFLOWS: [&str; 3] = [CI, RELEASE, "docs-gate"];

/// The files a release changes. Its PR merges without a review, so it may change no other.
/// Keep in step with `scripts/bump_version.py`, which writes the version files.
const RELEASE_FILES: [&str; 4] = [
    release_notes::CHANGELOG,
    "Cargo.lock",
    "Cargo.toml",
    release_notes::PLUGIN,
];

/// How to wait for a workflow run.
#[derive(Debug, Clone, Copy)]
pub struct Wait {
    /// The pause between two looks at GitHub.
    pub interval: Duration,
    /// How long to keep looking.
    pub limit: Duration,
}

/// Publishes `tag` from the pull request of the branch checked out in `root`, or from `HEAD`
/// when that is on `main`.
///
/// Reads how far the release is from GitHub, so a run after one that stopped goes on from there.
///
/// # Errors
///
/// Fails at the first step that does.
pub fn run(root: &Path, tag: &str, wait: Wait) -> anyhow::Result<ExitCode> {
    let notes = release_notes::notes(root, Some(tag))?;

    // The checks need these only after the merge, which is too late to find one missing.
    for tool in ["mise", "shasum"] {
        stdout_of(Command::new(tool).arg("--version"))?;
    }

    let commit = Release { root, tag, wait }.publish()?;
    check::run(root, tag, &commit, &notes)?;

    Ok(ExitCode::SUCCESS)
}

#[derive(Debug)]
struct Release<'a> {
    root: &'a Path,
    tag: &'a str,
    wait: Wait,
}

#[derive(Debug)]
struct PullRequest {
    number: String,
    state: State,
    base: String,
    head: String,
}

#[derive(Debug)]
enum State {
    Open,
    /// Holds the commit it merged as.
    Merged(String),
    Closed,
}

impl Release<'_> {
    /// Merges, tags and waits for the `Release` run, and returns the commit it released.
    fn publish(&self) -> anyhow::Result<String> {
        let changes = self.git(&["status", "--porcelain"])?;
        ensure!(changes.is_empty(), "commit these changes first:\n{changes}");

        self.fetch_main()?;
        let tagged = self.tagged_commit()?;
        let head = self.git(&["rev-parse", "HEAD"])?;
        let on_main = self.commits("origin/main..HEAD")?.is_empty();

        let commit = if on_main {
            head
        } else {
            self.land_pull_request(&head, tagged.as_deref())?
        };
        ensure!(
            tagged.as_ref().is_none_or(|tagged| *tagged == commit),
            "{} is already on another commit, and a pushed tag never moves",
            self.tag
        );

        if tagged.is_none() {
            self.wait_for(&[CI], "push", &commit)?;
            self.push_tag(&commit)?;
        }
        self.wait_for(&[RELEASE], "push", &commit)?;

        Ok(commit)
    }

    /// Merges the pull request of `head` if it is open, and returns the commit it merged as.
    fn land_pull_request(&self, head: &str, tagged: Option<&str>) -> anyhow::Result<String> {
        let pr = self.pull_request(None)?;
        let number = &pr.number;
        ensure!(pr.base == "main", "#{number} merges into {}", pr.base);
        ensure!(
            pr.head == head,
            "#{number} is at {:.7}, but HEAD is {head:.7}",
            pr.head
        );

        let merged = match &pr.state {
            State::Merged(commit) => commit.clone(),
            State::Closed => bail!("#{number} is closed and never merged"),
            State::Open => {
                ensure!(
                    tagged.is_none(),
                    "{} is already on origin, but #{number} isn't merged; it needs a new version",
                    self.tag
                );
                self.merge(&pr)?
            }
        };

        self.fetch_main()?;
        ensure!(
            self.tree(head)? == self.tree(&merged)?,
            "{merged:.7} holds more than #{number}, because another change landed on main just \
             before it; check that the changelog covers it"
        );
        println!("merged #{number} as {merged:.7}");

        Ok(merged)
    }

    /// Merges `pr` once its checks pass, if it holds a release and all of `main`, and returns
    /// the commit it merged as.
    fn merge(&self, pr: &PullRequest) -> anyhow::Result<String> {
        let number = &pr.number;
        let changed = self.git(&["diff", "--name-only", "origin/main...HEAD"])?;
        let others: Vec<_> = changed
            .lines()
            .filter(|path| !RELEASE_FILES.contains(path))
            .collect();
        ensure!(
            others.is_empty(),
            "#{number} changes more than a release does, so it needs a review: {}",
            others.join(", ")
        );

        // `gh pr checks` alone would pass too early: a run lists a job only once the jobs it
        // needs are done.
        self.wait_for(&PR_WORKFLOWS, "pull_request", &pr.head)?;
        gh(
            self.root,
            &["pr", "checks", number, "--watch", "--fail-fast"],
        )?;

        self.fetch_main()?;
        let missing = self.commits("HEAD..origin/main")?;
        ensure!(
            missing.is_empty(),
            "main has commits that #{number} and its changelog lack:\n{missing}"
        );

        gh(
            self.root,
            &[
                "pr",
                "merge",
                number,
                "--squash",
                "--match-head-commit",
                &pr.head,
            ],
        )?;
        let State::Merged(commit) = self.pull_request(Some(number))?.state else {
            bail!("merged #{number}, but GitHub doesn't show it as merged yet; run this again");
        };

        Ok(commit)
    }

    /// Waits until the newest run of each of `workflows` that `event` started on `commit`
    /// succeeds.
    fn wait_for(&self, workflows: &[&str], event: &str, commit: &str) -> anyhow::Result<()> {
        let names = workflows.join(", ");
        println!("waiting for {names} on {commit:.7}");

        let args = [
            "run",
            "list",
            "--commit",
            commit,
            "--event",
            event,
            "--json",
            "workflowName,status,conclusion,url",
        ];
        let start = Instant::now();
        while !all_succeeded(&gh_json(self.root, &args)?, workflows)? {
            ensure!(
                start.elapsed() < self.wait.limit,
                "gave up waiting for {names} on {commit:.7}"
            );
            thread::sleep(self.wait.interval);
        }

        Ok(())
    }

    /// The commit the tag names on `origin`, if it is there.
    fn tagged_commit(&self) -> anyhow::Result<Option<String>> {
        let tag = format!("refs/tags/{}", self.tag);
        let refs = self.git(&["ls-remote", "origin", &tag, &format!("{tag}^{{}}")])?;

        // An annotated tag's commit is on the line after the tag's own.
        Ok(refs
            .lines()
            .last()
            .and_then(|line| line.split_whitespace().next())
            .map(str::to_owned))
    }

    fn push_tag(&self, commit: &str) -> anyhow::Result<()> {
        let tag = self.tag;

        // Replaces only a local tag that a failed push left behind: origin has none.
        self.git(&["tag", "--force", "-a", tag, "-m", tag, commit])?;
        self.git(&["push", "origin", &format!("refs/tags/{tag}")])?;

        println!("pushed {tag} on {commit:.7}");
        Ok(())
    }

    /// The pull request `number`, or the checked-out branch's own.
    fn pull_request(&self, number: Option<&str>) -> anyhow::Result<PullRequest> {
        let mut args = vec!["pr", "view"];
        args.extend(number);
        args.extend(["--json", "number,state,baseRefName,headRefOid,mergeCommit"]);
        let pr = gh_json(self.root, &args)?;
        let text = |value: &Value| value.as_str().map(str::to_owned);

        let state = match pr["state"].as_str() {
            Some("OPEN") => State::Open,
            Some("MERGED") => State::Merged(
                text(&pr["mergeCommit"]["oid"])
                    .context("the pull request is merged, but has no merge commit")?,
            ),
            Some("CLOSED") => State::Closed,
            _ => bail!("the pull request has an unknown state: {}", pr["state"]),
        };

        Ok(PullRequest {
            number: pr["number"].to_string(),
            state,
            base: text(&pr["baseRefName"]).context("the pull request has no base")?,
            head: text(&pr["headRefOid"]).context("the pull request has no head")?,
        })
    }

    /// One line for each commit in `range`.
    fn commits(&self, range: &str) -> anyhow::Result<String> {
        self.git(&["log", "--oneline", range])
    }

    fn tree(&self, commit: &str) -> anyhow::Result<String> {
        self.git(&["rev-parse", &format!("{commit}^{{tree}}")])
    }

    fn fetch_main(&self) -> anyhow::Result<()> {
        self.git(&["fetch", "origin", "main"]).map(drop)
    }

    fn git(&self, args: &[&str]) -> anyhow::Result<String> {
        Ok(git(self.root, args)?.trim_end().to_owned())
    }
}

fn gh(root: &Path, args: &[&str]) -> anyhow::Result<String> {
    stdout_of(Command::new("gh").args(args).current_dir(root))
}

fn gh_json(root: &Path, args: &[&str]) -> anyhow::Result<Value> {
    serde_json::from_str(&gh(root, args)?).context("parsing gh's output")
}

/// Whether the newest run of each of `workflows` in `runs`, newest first, has succeeded.
///
/// # Errors
///
/// Fails when one ended any other way.
fn all_succeeded(runs: &Value, workflows: &[&str]) -> anyhow::Result<bool> {
    let runs = runs.as_array().context("gh listed no runs")?;
    let mut all = true;

    for workflow in workflows {
        let newest = runs.iter().find(|run| run["workflowName"] == *workflow);
        let Some(run) = newest.filter(|run| run["status"] == "completed") else {
            all = false;
            continue;
        };
        ensure!(
            run["conclusion"] == "success",
            "{workflow} ended with {}: {}",
            run["conclusion"],
            run["url"]
        );
    }

    Ok(all)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn waits_for_workflows_by_the_names_they_have() {
        let files = [
            include_str!("../../../../.github/workflows/ci.yml"),
            include_str!("../../../../.github/workflows/release.yml"),
            include_str!("../../../../.github/workflows/docs-gate.yml"),
        ];

        let names = files.map(|file| {
            file.lines()
                .find_map(|line| line.strip_prefix("name: "))
                .unwrap()
        });

        assert_eq!(names, PR_WORKFLOWS);
    }

    #[test]
    fn a_workflows_newest_run_decides() {
        let runs = |newest: &str, older: &str| {
            json!([
                { "workflowName": "docs-gate", "status": "completed", "conclusion": newest },
                { "workflowName": "docs-gate", "status": "completed", "conclusion": older },
            ])
        };

        assert!(all_succeeded(&runs("success", "failure"), &["docs-gate"]).unwrap());
        assert!(all_succeeded(&runs("failure", "success"), &["docs-gate"]).is_err());
    }
}
