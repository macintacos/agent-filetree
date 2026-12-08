//! The `setup` task's `#MISE sources=` list. mise ignores an entry that matches nothing, so
//! a moved file would silently stop re-triggering setup.

use std::fs;
use std::path::Path;

use globset::Glob;

use crate::support::{git, write};

/// The entries of `task`'s `#MISE sources=[…]` line that match no path under `root`.
/// `files` lists every path under `root`, against which glob entries match.
fn unmatched_sources(task: &str, root: &Path, files: &[&str]) -> Vec<String> {
    let line = task
        .lines()
        .find_map(|line| line.strip_prefix("#MISE sources="))
        .expect("task should declare #MISE sources=");

    line.trim_matches(['[', ']'])
        .split(',')
        .map(|entry| entry.trim().trim_matches('"'))
        .filter(|entry| !matches_any(entry, root, files))
        .map(String::from)
        .collect()
}

fn matches_any(entry: &str, root: &Path, files: &[&str]) -> bool {
    if !entry.contains('*') {
        return root.join(entry).exists();
    }

    let glob = Glob::new(entry).unwrap().compile_matcher();
    files.iter().any(|file| glob.is_match(file))
}

#[test]
fn reports_a_source_that_matches_nothing() {
    let root = tempfile::tempdir().unwrap();
    write(root.path(), "a.toml", "");
    write(root.path(), "pkg/x/package.json", "{}");
    let task = "#!/bin/sh\n#MISE sources=[\"a.toml\",\"gone.rs\",\"pkg/*/package.json\",\"pkg/*/bun.lock\"]\n";

    let unmatched = unmatched_sources(task, root.path(), &["a.toml", "pkg/x/package.json"]);

    assert_eq!(unmatched, ["gone.rs", "pkg/*/bun.lock"]);
}

#[test]
fn every_setup_source_matches_a_path() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let task = fs::read_to_string(root.join(".mise/tasks/setup")).unwrap();
    let listed = git(&root, &["ls-files"]);
    let listed = String::from_utf8(listed.stdout).unwrap();
    let files: Vec<&str> = listed.lines().collect();

    assert_eq!(
        unmatched_sources(&task, &root, &files),
        Vec::<String>::new()
    );
}
