//! Shared fixture git repo for integration tests.
//!
//! [`fixture_repo`] builds, on branch `main`:
//!
//! - committed: `README.md` (`hello\n`), `src/main.rs`, `binary.bin` (holds a NUL),
//!   `image.png` (1×1 PNG), `large.txt` (1,100,000 bytes), `.gitignore` (`*.log`),
//!   `link-good` → `README.md`, `link-broken` → `missing.txt`;
//! - conflicted (`UU`): `conflict.txt`, from an unresolved merge of branch `other`;
//! - staged rename (`R`): `old-name.txt` → `new-name.txt`;
//! - untracked: `untracked.txt`; ignored: `ignored.log`.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::{Command, Output};

const PNG: [u8; 70] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x64, 0x60, 0xf8, 0x5f,
    0x0f, 0x00, 0x02, 0x87, 0x01, 0x80, 0xeb, 0x47, 0xba, 0x92, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

pub fn fixture_repo() -> tempfile::TempDir {
    let repo = tempfile::tempdir().unwrap();
    let dir = repo.path();
    let ok = |args: &[&str]| assert!(git(dir, args).status.success(), "git {args:?} failed");

    ok(&["init", "-q", "-b", "main", "."]);
    fs::create_dir(dir.join("src")).unwrap();
    fs::write(dir.join("README.md"), "hello\n").unwrap();
    fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
    fs::write(dir.join("binary.bin"), b"a\0b").unwrap();
    fs::write(dir.join("image.png"), PNG).unwrap();
    fs::write(dir.join("large.txt"), vec![b'x'; 1_100_000]).unwrap();
    fs::write(dir.join(".gitignore"), "*.log\n").unwrap();
    symlink("README.md", dir.join("link-good")).unwrap();
    symlink("missing.txt", dir.join("link-broken")).unwrap();
    fs::write(dir.join("conflict.txt"), "base\n").unwrap();
    fs::write(dir.join("old-name.txt"), "old\n").unwrap();
    ok(&["add", "-A"]);
    ok(&["commit", "-q", "-m", "base"]);

    ok(&["checkout", "-q", "-b", "other"]);
    fs::write(dir.join("conflict.txt"), "theirs\n").unwrap();
    ok(&["commit", "-q", "-am", "theirs"]);
    ok(&["checkout", "-q", "main"]);
    fs::write(dir.join("conflict.txt"), "ours\n").unwrap();
    ok(&["commit", "-q", "-am", "ours"]);
    assert!(!git(dir, &["merge", "other"]).status.success());

    ok(&["mv", "old-name.txt", "new-name.txt"]);
    fs::write(dir.join("untracked.txt"), "u\n").unwrap();
    fs::write(dir.join("ignored.log"), "i\n").unwrap();

    repo
}

/// Runs git in `dir` with no inherited `GIT_*` variables, no user config and a neutral identity.
pub fn git(dir: &Path, args: &[&str]) -> Output {
    let mut cmd = Command::new("git");
    // Git hooks export GIT_DIR and GIT_INDEX_FILE; hk's pre-push runs these tests inside one.
    for (key, _) in std::env::vars_os() {
        if key.as_encoded_bytes().starts_with(b"GIT_") {
            cmd.env_remove(key);
        }
    }

    cmd.args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "fixture")
        .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
        .env("GIT_COMMITTER_NAME", "fixture")
        .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
        .output()
        .unwrap()
}

#[test]
fn fixture_repo_has_every_git_state() {
    let repo = fixture_repo();
    let dir = repo.path();

    let status = git(dir, &["status", "--porcelain=v1", "--ignored"]);
    assert!(status.status.success());
    let status = String::from_utf8(status.stdout).unwrap();
    for line in [
        "UU conflict.txt",
        "R  old-name.txt -> new-name.txt",
        "?? untracked.txt",
        "!! ignored.log",
    ] {
        assert!(
            status.lines().any(|l| l == line),
            "missing {line:?} in:\n{status}"
        );
    }

    assert_eq!(
        std::fs::canonicalize(dir.join("link-good")).unwrap(),
        std::fs::canonicalize(dir.join("README.md")).unwrap(),
    );
    assert!(std::fs::symlink_metadata(dir.join("link-broken")).is_ok());
    assert!(std::fs::metadata(dir.join("link-broken")).is_err());
    assert!(
        std::fs::read(dir.join("image.png"))
            .unwrap()
            .starts_with(b"\x89PNG\r\n\x1a\n")
    );
    assert!(std::fs::read(dir.join("binary.bin")).unwrap().contains(&0));
    assert!(std::fs::metadata(dir.join("large.txt")).unwrap().len() > 1_000_000);
}

#[test]
fn fixture_repo_ignores_an_inherited_git_dir() {
    let decoy = tempfile::tempdir().unwrap();
    let decoy_dir = decoy.path();
    assert!(
        git(decoy_dir, &["init", "-q", "-b", "main", "."])
            .status
            .success()
    );
    fs::write(decoy_dir.join("keep.txt"), "keep\n").unwrap();
    assert!(git(decoy_dir, &["add", "-A"]).status.success());
    assert!(
        git(decoy_dir, &["commit", "-q", "-m", "decoy"])
            .status
            .success()
    );
    let snapshot = |args: &[&str]| git(decoy_dir, args).stdout;
    let before = (
        snapshot(&["rev-parse", "HEAD"]),
        snapshot(&["status", "--porcelain"]),
        snapshot(&["branch", "--list"]),
    );

    let child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "support::fixture_repo_has_every_git_state"])
        .env("GIT_DIR", decoy_dir.join(".git"))
        .env("GIT_WORK_TREE", decoy_dir)
        .output()
        .unwrap();

    assert!(
        child.status.success(),
        "{}",
        String::from_utf8_lossy(&child.stdout)
    );
    let after = (
        snapshot(&["rev-parse", "HEAD"]),
        snapshot(&["status", "--porcelain"]),
        snapshot(&["branch", "--list"]),
    );
    assert_eq!(before, after);
}
