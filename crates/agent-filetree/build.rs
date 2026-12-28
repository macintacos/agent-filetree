//! Tells the companion which commit it is built from: the one `git archive` wrote into
//! `commit.txt`, or in a checkout, where that file is still a template, the one checked out.

use std::env;
use std::fs;
use std::path::Path;
use std::process::Command;

const STAMP: &str = "commit.txt";

fn main() {
    println!("cargo::rerun-if-changed={STAMP}");
    let stamp = fs::read_to_string(STAMP).unwrap_or_default();

    let (commit, described) = if stamp.is_empty() || stamp.starts_with("$Format") {
        rerun_when_the_commit_changes();
        let described = git(&["describe", "--tags", "--match", "v*"]);
        (git(&["rev-parse", "HEAD"]), described)
    } else {
        let mut lines = stamp.lines().map(str::to_owned);
        let commit = lines.next();
        // The line is empty when no tag matches.
        (commit, lines.next().filter(|line| !line.is_empty()))
    };

    if let Some(commit) = commit {
        println!("cargo::rustc-env=AGENT_FILETREE_COMMIT={commit}");
    }
    if let Some(described) = described {
        println!("cargo::rustc-env=AGENT_FILETREE_DESCRIBED={described}");
    }
}

/// Watches what git writes when the checked-out commit changes or gets a tag.
fn rerun_when_the_commit_changes() {
    for name in ["logs/HEAD", "refs/tags"] {
        // Cargo reruns the script on every build for a path that doesn't exist.
        if let Some(path) = git(&["rev-parse", "--git-path", name])
            && Path::new(&path).exists()
        {
            println!("cargo::rerun-if-changed={path}");
        }
    }
}

/// What git prints for `args`; `None` when it fails or isn't there.
fn git(args: &[&str]) -> Option<String> {
    let mut command = Command::new("git");
    // A hook-exported GIT_DIR would point git at another repository.
    for (key, _) in env::vars_os() {
        if key.as_encoded_bytes().starts_with(b"GIT_") {
            command.env_remove(key);
        }
    }

    let output = command.args(args).output().ok()?;
    let printed = String::from_utf8(output.stdout).ok()?;

    output.status.success().then(|| printed.trim().to_owned())
}
