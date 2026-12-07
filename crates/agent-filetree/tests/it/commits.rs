use std::path::{Path, PathBuf};

use agent_filetree::commits::{git_commit_files, resolve};
use agent_filetree_core::{Activity, Agent, Gap, GitAction, Kind, Phase, WriteKind};

use crate::support::{fixture_repo, git, shell_call};

const AT: u64 = 7;

type Lookup = fn() -> anyhow::Result<Vec<PathBuf>>;

fn activity(
    phase: Phase,
    kind: Kind,
    git_action: Option<GitAction>,
    commit: Option<&str>,
) -> Activity {
    Activity {
        agent: Agent::Opencode,
        session_id: "ses".into(),
        root_session_id: "ses".into(),
        parent_session_id: None,
        agent_id: None,
        agent_type: None,
        call_id: "call".into(),
        tool: "shell".into(),
        kind,
        write_kind: None,
        git_action,
        commit: commit.map(Into::into),
        paths: Vec::new(),
        location: PathBuf::from("/repo/sub"),
        commands: vec!["git commit".into()],
        phase,
        reason: None,
        error: None,
        truncated: None,
        at: AT,
    }
}

fn commit(sha: Option<&str>) -> Activity {
    activity(Phase::Succeeded, Kind::Git, Some(GitAction::Commit), sha)
}

#[test]
fn fills_a_commit_or_signals_a_gap() {
    let gap = Some(Gap {
        agent: Agent::Opencode,
        from: AT,
        to: AT,
    });
    let files = || Ok(vec![PathBuf::from("/repo/a.txt")]);
    let error = || Err(anyhow::anyhow!("git failed"));
    let mut write = activity(Phase::Succeeded, Kind::Write, None, None);
    write.paths = vec![PathBuf::from("/repo/w.txt")];
    write.write_kind = Some(WriteKind::Created);
    let untouched = [
        activity(Phase::Succeeded, Kind::Git, Some(GitAction::Push), None),
        write,
        activity(Phase::Started, Kind::Shell, None, None),
    ];

    let table: [(Activity, Lookup, Vec<PathBuf>, Option<Gap>); 4] = [
        (
            commit(Some("abc1234")),
            files,
            vec![PathBuf::from("/repo/a.txt")],
            None,
        ),
        (commit(None), files, Vec::new(), gap),
        (commit(Some("abc1234")), error, Vec::new(), gap),
        (commit(Some("abc1234")), || Ok(Vec::new()), Vec::new(), gap),
    ];
    for (input, lookup, paths, expected_gap) in table {
        let mut out = vec![input.clone()];
        let got_gap = resolve(&mut out, |dir: &Path, sha: &str| {
            assert_eq!((dir, sha), (Path::new("/repo/sub"), "abc1234"));
            lookup()
        });
        assert_eq!(out, vec![Activity { paths, ..input }]);
        assert_eq!(got_gap, expected_gap);
    }

    let mut calls = 0;
    let mut out = untouched.to_vec();
    let got_gap = resolve(&mut out, |_: &Path, _: &str| {
        calls += 1;
        files()
    });
    assert_eq!(out, untouched.to_vec());
    assert_eq!(got_gap, None);
    assert_eq!(calls, 0);
}

#[test]
fn the_gap_spans_every_commit_that_could_not_be_read() {
    let mut early = commit(None);
    early.at = 3;
    let mut late = commit(None);
    late.at = 9;
    let mut batch = [late, commit(Some("abc1234")), early];

    let gap = resolve(&mut batch, |_: &Path, _: &str| Ok(Vec::new()));

    assert_eq!(
        gap,
        Some(Gap {
            agent: Agent::Opencode,
            from: 3,
            to: 9,
        })
    );
}

#[test]
fn a_successful_commit_lists_its_files() {
    let repo = fixture_repo();
    let dir = repo.path();
    let sha = String::from_utf8(git(dir, &["rev-parse", "--short", "HEAD~1"]).stdout).unwrap();
    let output = format!("[main (root-commit) {}] base", sha.trim());

    let mut activity = shell_call(
        "cd src && git commit -m base",
        dir.to_str().unwrap(),
        &output,
        Some(0),
    );
    let gap = resolve(&mut activity, git_commit_files);

    let commit = activity
        .iter()
        .find(|a| a.git_action == Some(GitAction::Commit) && a.phase == Phase::Succeeded)
        .unwrap();
    let mut paths = commit.paths.clone();
    paths.sort();
    let mut expected: Vec<PathBuf> = [
        ".gitignore",
        "README.md",
        "binary.bin",
        "conflict.txt",
        "image.png",
        "large.txt",
        "link-broken",
        "link-good",
        "old-name.txt",
        "src/main.rs",
    ]
    .iter()
    .map(|f| dir.join(f))
    .collect();
    expected.sort();
    assert_eq!(paths, expected);
    assert_eq!(gap, None);
}

#[test]
fn an_unknown_sha_is_an_error() {
    let repo = fixture_repo();

    assert!(git_commit_files(repo.path(), "deadbeef").is_err());
}

#[test]
fn a_commit_lists_every_file_at_its_full_path_from_a_subdirectory() {
    let repo = fixture_repo();
    let dir = repo.path();
    git(dir, &["config", "diff.relative", "true"]);
    git(dir, &["config", "log.showSignature", "true"]);
    let sha = String::from_utf8(git(dir, &["rev-parse", "HEAD~1"]).stdout).unwrap();

    let paths = git_commit_files(&dir.join("src"), sha.trim()).unwrap();

    assert!(paths.contains(&dir.join("README.md")), "{paths:?}");
    assert!(paths.contains(&dir.join("src/main.rs")), "{paths:?}");
}

#[test]
fn an_option_like_sha_is_an_error_and_runs_nothing() {
    let repo = fixture_repo();
    let target = repo.path().join("x");

    let sha = format!("--output={}", target.display());

    assert!(git_commit_files(repo.path(), &sha).is_err());
    assert!(!target.exists());
}
