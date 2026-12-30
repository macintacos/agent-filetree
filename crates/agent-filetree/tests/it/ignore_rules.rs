use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::{fs, io};

use agent_filetree::ignore_rules::IgnoreRules;
use agent_filetree::tree::{DirEntry, Fs, RealFs};

use crate::support::git;

/// A repo at `dir` that holds each of `files`, by its path and its text.
fn repo(dir: &Path, files: &[(&str, &str)]) {
    fs::create_dir_all(dir).unwrap();
    assert!(git(dir, &["init", "-q"]).status.success());
    for (path, text) in files {
        let path = dir.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
}

/// The topmost ignored path at or above each of `paths`, relative to `root`, where git tracks
/// `tracked` whatever its rules say.
fn tops(root: &Path, global: &str, tracked: &[&str], paths: &[&str]) -> Vec<Option<String>> {
    let tracked: HashSet<PathBuf> = tracked.iter().map(PathBuf::from).collect();
    let mut rules = IgnoreRules::new(root, global, &tracked, &RealFs);

    paths
        .iter()
        .map(|path| {
            let top = rules.top_ignored(&root.join(path))?;
            Some(top.strip_prefix(root).unwrap().display().to_string())
        })
        .collect()
}

#[test]
fn the_rules_ignore_what_git_ignores() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    repo(
        root,
        &[
            (
                ".gitignore",
                "build/\n*.log\n!keep.log\n/only-top\na/**/z\n# note\n\n",
            ),
            (".git/info/exclude", "secret\n*.tmp\n"),
            ("src/.gitignore", "/gen/\n!*.tmp\n!build/\n"),
            ("cache/.gitignore", "*\n"),
            ("list/.gitignore", "*\n!.gitignore\n!wanted/\n!wanted/**\n"),
        ],
    );
    let paths = [
        "main.rs",
        "build/out.o",
        "deep/build/keep.log",
        "x.log",
        "keep.log",
        "src/keep.log",
        "only-top/a",
        "src/only-top/a",
        "a/b/c/z",
        "secret/key",
        "x.tmp",
        "src/x.tmp",
        "src/gen/out.rs",
        "src/deep/gen/out.rs",
        "src/build/out.o",
        "cache/v/1",
        "cache/.gitignore",
        "list/other",
        "list/wanted/a/b",
    ];

    let ignored: Vec<&str> = paths
        .into_iter()
        .zip(tops(root, "", &[], &paths))
        .filter_map(|(path, top)| top.map(|_| path))
        .collect();

    // git takes a path that is gone for a file, so no folder-only rule names one.
    let checked = git(root, &[&["check-ignore"], &paths[..]].concat());
    let by_git = String::from_utf8(checked.stdout).unwrap();
    assert_eq!(ignored, by_git.lines().collect::<Vec<_>>());
}

#[test]
fn the_topmost_folder_stands_for_all_in_it_unless_it_holds_a_tracked_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    repo(root, &[(".gitignore", "dist/\n")]);
    let paths = ["dist/js/a.js", "dist/index.html"];

    let top = Some("dist".to_owned());
    assert_eq!(tops(root, "", &[], &paths), [top.clone(), top]);
    assert_eq!(
        tops(root, "", &["dist/index.html"], &paths),
        [Some("dist/js".to_owned()), None]
    );
}

#[test]
fn a_folder_whose_own_rules_ignore_all_in_it_is_ignored_whole() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    repo(
        root,
        &[
            ("cache/.gitignore", "# Made by a tool.\n*\n"),
            ("some/.gitignore", "*\n!wanted\n"),
        ],
    );
    let paths = ["cache/v/1", "cache/.gitignore", "some/other", "some/wanted"];

    let cache = Some("cache".to_owned());
    assert_eq!(
        tops(root, "", &[], &paths),
        [cache.clone(), cache, Some("some/other".to_owned()), None]
    );
    assert_eq!(
        tops(root, "", &["cache/kept"], &paths[..1]),
        [Some("cache/v".to_owned())]
    );
}

#[test]
fn the_users_own_rules_give_way_to_the_repos() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    repo(root, &[(".gitignore", "!wanted/\n")]);

    assert_eq!(
        tops(
            root,
            "venv/\nwanted/\ndocs/plans/\n",
            &[],
            &["venv/a", "wanted/a", "docs/plans/a"]
        ),
        [Some("venv".to_owned()), None, Some("docs/plans".to_owned())]
    );
}

#[test]
fn a_repo_below_the_root_has_rules_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    // As canonical as the paths that git names.
    let root = &dir.path().canonicalize().unwrap();
    fs::write(root.join(".gitignore"), "src/\n").unwrap();
    repo(&root.join("one"), &[(".gitignore", ".venv/\n")]);

    assert_eq!(
        tops(
            root,
            "",
            &[],
            &["one/.venv/bin/python", "one/src/a", "src/a"]
        ),
        [Some("one/.venv".to_owned()), None, None]
    );
}

#[test]
fn a_repo_that_the_rules_around_it_ignore_is_ignored_with_all_in_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    repo(root, &[(".gitignore", "build/\nvendored/\n")]);
    repo(&root.join("build/dep"), &[("a.c", "")]);
    repo(&root.join("vendored"), &[(".gitignore", "!a.c\n")]);
    let paths = ["build/dep/a.c", "build/dep/src/b.c", "vendored/a.c"];

    let checked = git(root, &[&["check-ignore"], &paths[..]].concat());
    let by_git = String::from_utf8(checked.stdout).unwrap();
    assert_eq!(by_git.lines().collect::<Vec<_>>(), paths);

    let build = Some("build".to_owned());
    assert_eq!(
        tops(root, "", &[], &paths),
        [build.clone(), build, Some("vendored".to_owned())]
    );
}

#[test]
fn a_folder_is_judged_as_one_by_its_own_path() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    repo(
        root,
        &[
            (".gitignore", "build/\n/only/*\n!/only/*/\n"),
            ("build/out.o", ""),
            ("deep/build", "a file"),
            ("only/file", ""),
            ("only/folder/a", ""),
        ],
    );

    assert_eq!(
        tops(
            root,
            "",
            &[],
            &["build", "deep/build", "only/file", "only/folder"]
        ),
        [
            Some("build".to_owned()),
            None,
            Some("only/file".to_owned()),
            None,
        ]
    );
}

#[test]
fn a_path_that_is_gone_is_judged_as_a_folder() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    repo(root, &[(".gitignore", "build/\n"), ("src/main.rs", "")]);
    let paths = ["src/build", "gone/build", "src/gone.rs"];

    assert_eq!(
        tops(root, "", &[], &paths),
        [
            Some("src/build".to_owned()),
            Some("gone/build".to_owned()),
            None
        ]
    );
    // The index still names a deleted folder's tracked files.
    assert_eq!(
        tops(root, "", &["src/build/kept"], &paths[..1]),
        [None::<String>]
    );
}

/// The real filesystem, noting each path it is asked about.
#[derive(Default)]
struct NotingFs(RefCell<Vec<PathBuf>>);

impl NotingFs {
    fn note(&self, path: &Path) {
        self.0.borrow_mut().push(path.to_path_buf());
    }
}

impl Fs for NotingFs {
    fn read_dir(&self, dir: &Path) -> io::Result<Vec<DirEntry>> {
        self.note(dir);
        RealFs.read_dir(dir)
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        self.note(path);
        RealFs.canonicalize(path)
    }

    fn read_to_string(&self, path: &Path) -> io::Result<String> {
        self.note(path);
        RealFs.read_to_string(path)
    }
}

#[test]
fn nothing_is_read_inside_a_folder_that_is_ignored_whole() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    repo(root, &[(".gitignore", "build/\n"), ("build/a/b/c.o", "")]);
    let (tracked, fs) = (HashSet::new(), NotingFs::default());
    let mut rules = IgnoreRules::new(root, "", &tracked, &fs);

    let build = root.join("build");
    assert_eq!(
        rules.top_ignored(&build.join("a/b/c.o")),
        Some(build.clone())
    );

    let mut asked = fs.0.take();
    asked.retain(|path| path.starts_with(build.join("a")));
    assert_eq!(asked, Vec::<PathBuf>::new());
}

#[test]
fn a_file_that_no_rule_names_costs_no_read_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    repo(root, &[(".gitignore", "build/\n*.log\n")]);
    let (tracked, fs) = (HashSet::new(), NotingFs::default());
    let mut rules = IgnoreRules::new(root, "", &tracked, &fs);
    assert_eq!(rules.top_ignored(&root.join("src/first.rs")), None);
    fs.0.take();

    for n in 0..50 {
        assert_eq!(rules.top_ignored(&root.join(format!("src/{n}.rs"))), None);
    }

    assert_eq!(fs.0.take(), Vec::<PathBuf>::new());
}

#[test]
fn no_rule_ignores_the_root_itself() {
    let dir = tempfile::tempdir().unwrap();
    repo(dir.path(), &[(".gitignore", "build/\n*.o\n")]);

    assert_eq!(
        tops(&dir.path().join("build"), "", &[], &["a.c", "a.o"]),
        [None, Some("a.o".to_owned())]
    );
}
