//! Checks a published release the way a user gets it: its page, its archives and an install.

use std::path::Path;
use std::process::Command;

use anyhow::{Context, ensure};

use super::gh_json;
use crate::step::stdout_of;

const REPO: &str = "macintacos/agent-filetree";

/// The targets `.github/workflows/release.yml` builds.
const TARGETS: [&str; 4] = [
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "aarch64-unknown-linux-gnu",
    "x86_64-unknown-linux-gnu",
];

/// Checks the release `tag`, built from `commit`, and prints a line for each check it passes.
///
/// # Errors
///
/// Fails at the first check that does.
pub fn run(root: &Path, tag: &str, commit: &str, notes: &str) -> anyhow::Result<()> {
    let scratch = tempfile::tempdir().context("creating a scratch folder")?;
    // mise prints real paths, and macOS's temp folder is behind a symlink.
    let scratch = scratch
        .path()
        .canonicalize()
        .context("resolving the scratch folder")?;

    let url = page(root, tag, notes)?;
    println!("{url} has the changelog's notes, the four archives and SHA256SUMS");

    archives(root, tag, &scratch)?;
    println!("each archive matches its checksum");

    let printed = install(tag, commit, &scratch)?;
    println!("mise installs it, and `agent-filetree --version` prints:\n{printed}");

    Ok(())
}

/// Checks the release's notes and files, and returns its URL.
fn page(root: &Path, tag: &str, notes: &str) -> anyhow::Result<String> {
    let view = ["release", "view", tag, "--json", "assets,body,isDraft,url"];
    let release = gh_json(root, &view)?;

    ensure!(release["isDraft"] == false, "{tag} is still a draft");
    ensure!(
        release["body"].as_str().map(str::trim) == Some(notes),
        "{tag}'s notes are not its changelog section"
    );

    let assets = release["assets"].as_array().context("listing the files")?;
    for file in archive_names().chain(["SHA256SUMS".to_owned()]) {
        ensure!(
            assets.iter().any(|asset| asset["name"] == *file),
            "{tag} has no {file}"
        );
    }

    let url = release["url"].as_str().context("the release has no URL")?;
    Ok(url.to_owned())
}

/// Downloads the release, and checks each archive against `SHA256SUMS`.
fn archives(root: &Path, tag: &str, scratch: &Path) -> anyhow::Result<()> {
    let dir = scratch.join("download");
    std::fs::create_dir(&dir).context("creating the download folder")?;

    stdout_of(
        Command::new("gh")
            .args(["release", "download", tag, "--dir"])
            .arg(&dir)
            .current_dir(root),
    )?;
    let checked = stdout_of(
        Command::new("shasum")
            .args(["-a", "256", "-c", "SHA256SUMS"])
            .current_dir(&dir),
    )?;

    for archive in archive_names() {
        ensure!(
            checked.lines().any(|line| line == format!("{archive}: OK")),
            "SHA256SUMS has no checksum for {archive}"
        );
    }
    Ok(())
}

/// Installs the release with mise in an empty folder, and returns what its program prints.
fn install(tag: &str, commit: &str, scratch: &Path) -> anyhow::Result<String> {
    let dir = scratch.join("install");
    std::fs::create_dir(&dir).context("creating the install folder")?;
    let version = tag.strip_prefix('v').context("the tag has no `v`")?;
    let tool = format!("github:{REPO}@{version}");

    let mise = |args: &[&str]| {
        stdout_of(
            Command::new("mise")
                .arg("-C")
                .arg(&dir)
                .args(args)
                // Keep the user's own installs and config out of it.
                .env("MISE_DATA_DIR", dir.join("data"))
                .env("MISE_CACHE_DIR", dir.join("cache"))
                .env("MISE_STATE_DIR", dir.join("state"))
                .env("MISE_CONFIG_DIR", dir.join("config"))
                // Read the release from GitHub, not from mise's own version server.
                .env("MISE_USE_VERSIONS_HOST", "0"),
        )
    };

    let printed = mise(&["exec", &tool, "--", "agent-filetree", "--version"])?;
    let expected = format!("agent-filetree {version}\nhttps://github.com/{REPO}/commit/{commit}");
    ensure!(
        printed.trim() == expected,
        "the installed program prints:\n{printed}\nnot:\n{expected}"
    );

    // `mise exec` falls back to a copy on `PATH` when the install provides no program.
    let program = mise(&["which", "agent-filetree", "--tool", &tool])?;
    ensure!(
        Path::new(program.trim()).starts_with(&dir),
        "mise installed no program, and ran {program}"
    );

    Ok(expected)
}

fn archive_names() -> impl Iterator<Item = String> {
    TARGETS
        .into_iter()
        .map(|target| format!("agent-filetree-{target}.tar.gz"))
}

#[cfg(test)]
mod tests {
    use super::TARGETS;

    #[test]
    fn checks_each_target_the_workflow_builds() {
        let workflow = include_str!("../../../../../.github/workflows/release.yml");
        let built: Vec<_> = workflow
            .lines()
            .filter_map(|line| line.trim().strip_prefix("- target: "))
            .collect();

        assert_eq!(built, TARGETS);
    }
}
