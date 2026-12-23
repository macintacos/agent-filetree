use std::assert_matches;
use std::env;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::Duration;

use agent_filetree::grep::{GrepError, GrepJob, Grepper, Hits, LIMIT, Progress, Tool, run};
use agent_filetree::search::Syntax;
use agent_filetree::tree::CancelToken;
use tempfile::TempDir;

use crate::support::fixture_repo;

/// A folder of symlinks to `programs`, each found on the test's own `PATH`; `None` when
/// one is not installed.
fn search_path(programs: &[&str]) -> Option<TempDir> {
    let dir = tempfile::tempdir().unwrap();
    for program in programs {
        let found = env::split_paths(&env::var_os("PATH")?)
            .map(|folder| folder.join(program))
            .find(|path| path.is_file())?;
        symlink(found, dir.path().join(program)).unwrap();
    }

    Some(dir)
}

/// Each tool's search path, leaving out `rg` when it is not installed.
fn each_tool() -> Vec<(Tool, TempDir)> {
    [
        (Tool::Rg, &["rg"][..]),
        (Tool::GitGrep, &["git"][..]),
        (Tool::Grep, &["grep"][..]),
    ]
    .into_iter()
    .filter_map(|(tool, programs)| Some((tool, search_path(programs)?)))
    .collect()
}

fn job(root: &Path, query: &str, syntax: Syntax) -> GrepJob {
    GrepJob {
        generation: 1,
        root: root.to_path_buf(),
        query: query.to_owned(),
        syntax,
        cancel: CancelToken::new(),
    }
}

#[track_caller]
fn grep(root: &Path, query: &str, syntax: Syntax, path: &TempDir) -> Hits {
    run(
        &job(root, query, syntax),
        path.path().as_os_str(),
        &|| false,
        &mut |_| {},
    )
    .expect("an unstopped search returns")
    .expect("the search succeeds")
}

fn lines(hits: &Hits) -> Vec<(PathBuf, usize)> {
    hits.hits
        .iter()
        .map(|hit| (hit.path.clone(), hit.line.get()))
        .collect()
}

#[test]
fn finds_a_literal_query() {
    let repo = fixture_repo();
    fs::write(repo.path().join("needle.txt"), "foo.bar\nfooxbar\n").unwrap();

    for (tool, path) in each_tool() {
        let hits = grep(repo.path(), "foo.bar", Syntax::Literal, &path);

        assert_eq!(hits.tool, tool);
        assert_eq!(
            lines(&hits),
            [(repo.path().join("needle.txt"), 1)],
            "{tool:?}"
        );
        assert_eq!(hits.hits[0].snippet, "foo.bar");
    }
}

#[test]
fn finds_a_regex_query() {
    let repo = fixture_repo();
    fs::write(repo.path().join("needle.txt"), "foo.bar\nfooxbar\n").unwrap();

    for (tool, path) in each_tool() {
        let hits = grep(repo.path(), "foo.bar", Syntax::Regex, &path);

        let mut found = lines(&hits);
        found.sort();
        let needle = repo.path().join("needle.txt");
        assert_eq!(found, [(needle.clone(), 1), (needle, 2)], "{tool:?}");
    }
}

#[test]
fn stops_at_200_and_says_there_are_more() {
    for (count, more) in [(250, true), (LIMIT, false)] {
        let repo = fixture_repo();
        fs::write(repo.path().join("many.txt"), "needle\n".repeat(count)).unwrap();

        for (tool, path) in each_tool() {
            let hits = grep(repo.path(), "needle", Syntax::Literal, &path);

            assert_eq!(hits.hits.len(), LIMIT, "{tool:?} {count}");
            assert_eq!(hits.more, more, "{tool:?} {count}");
        }
    }
}

#[test]
fn the_first_200_are_the_first_by_path() {
    let repo = fixture_repo();
    let mut files: Vec<PathBuf> = (100..400)
        .map(|n| repo.path().join(format!("{}/{n}.txt", n % 7)))
        .collect();
    for file in &files {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "needle\n").unwrap();
    }
    files.sort();
    let first: Vec<_> = files
        .into_iter()
        .take(LIMIT)
        .map(|file| (file, 1))
        .collect();

    // grep has no option for an order.
    let sorting = each_tool()
        .into_iter()
        .filter(|(tool, _)| *tool != Tool::Grep);
    for (tool, path) in sorting {
        let hits = grep(repo.path(), "needle", Syntax::Literal, &path);

        assert_eq!(lines(&hits), first, "{tool:?}");
    }
}

#[test]
fn never_runs_the_query() {
    let queries = [
        "$(touch pwned)",
        "`touch pwned`",
        "a;touch pwned",
        "'\"",
        "--pre=touch pwned",
        "-e",
    ];
    let repo = fixture_repo();
    fs::write(repo.path().join("queries.txt"), queries.join("\n") + "\n").unwrap();

    for (tool, path) in each_tool() {
        for query in queries {
            let hits = grep(repo.path(), query, Syntax::Literal, &path);

            assert!(
                hits.hits.iter().any(|hit| hit.snippet == query),
                "{tool:?} {query:?} {hits:?}"
            );
            assert!(!repo.path().join("pwned").exists(), "{tool:?} {query:?}");
        }
    }
}

#[test]
fn falls_back_from_rg_to_git_grep_to_grep() {
    let path = search_path(&["git", "grep"]).unwrap();
    let repo = fixture_repo();
    let plain = tempfile::tempdir().unwrap();
    fs::write(plain.path().join("a.txt"), "hello\n").unwrap();

    assert_eq!(
        grep(repo.path(), "hello", Syntax::Literal, &path).tool,
        Tool::GitGrep
    );
    assert_eq!(
        grep(plain.path(), "hello", Syntax::Literal, &path).tool,
        Tool::Grep
    );

    let empty = tempfile::tempdir().unwrap();
    let outcome = run(
        &job(repo.path(), "hello", Syntax::Literal),
        empty.path().as_os_str(),
        &|| false,
        &mut |_| {},
    );
    assert_eq!(outcome, Some(Err(GrepError::NoTool)));
}

#[test]
fn a_missing_folder_is_named_rather_than_searched() {
    let path = search_path(&["grep"]).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let gone = dir.path().join("gone");

    let outcome = run(
        &job(&gone, "x", Syntax::Literal),
        path.path().as_os_str(),
        &|| false,
        &mut |_| {},
    );

    assert_eq!(outcome, Some(Err(GrepError::MissingFolder(gone))));
}

#[test]
fn hits_arrive_before_the_search_ends() {
    // This `rg` prints its second hit only once `seen` exists, which the first hit's arrival
    // creates.
    let path = search_path(&["sleep"]).unwrap();
    let program = path.path().join("rg");
    let script = r"#!/bin/sh
printf './a.txt\0001:first\n'
tries=0
while [ ! -e seen ] && [ $tries -lt 500 ]; do
    sleep 0.01
    tries=$((tries + 1))
done
printf './a.txt\0002:second\n'
";
    fs::write(&program, script).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    let root = tempfile::tempdir().unwrap();
    let (grepper, messages) = Grepper::spawn(path.path().as_os_str().to_owned());
    let next = || {
        let message = messages.recv_timeout(Duration::from_secs(10)).unwrap();
        message.progress
    };

    grepper.submit(job(root.path(), "x", Syntax::Literal));

    let first = next();
    assert!(
        matches!(&first, Progress::Searching(hits) if hits.len() == 1),
        "{first:?}"
    );
    fs::write(root.path().join("seen"), "").unwrap();
    // A slow machine can pause between the second hit and the tool's exit, sending both hits
    // as another batch.
    let last = loop {
        match next() {
            Progress::Searching(hits) => assert_eq!(hits.len(), 2),
            Progress::Done(outcome) => break outcome.unwrap(),
        }
    };
    let file = root.path().join("a.txt");
    assert_eq!(lines(&last), [(file.clone(), 1), (file, 2)]);
}

#[test]
fn dropping_the_grepper_stops_a_running_search() {
    let path = search_path(&["sleep"]).unwrap();
    let program = path.path().join("rg");
    // `exec` makes the blocked process the one the drop kills.
    let script = r"#!/bin/sh
printf './a.txt\0001:first\n'
exec sleep 60
";
    fs::write(&program, script).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    let root = tempfile::tempdir().unwrap();
    let (grepper, messages) = Grepper::spawn(path.path().as_os_str().to_owned());

    grepper.submit(job(root.path(), "x", Syntax::Literal));
    let first = messages.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_matches!(first.progress, Progress::Searching(_));
    drop(grepper);

    for message in messages {
        assert_matches!(message.progress, Progress::Searching(_));
    }
}

#[test]
fn git_grep_sees_untracked_but_not_ignored_files() {
    let path = search_path(&["git"]).unwrap();
    let repo = fixture_repo();
    fs::write(repo.path().join("needle.txt"), "needle\n").unwrap();
    fs::write(repo.path().join("needle.log"), "needle\n").unwrap();

    let hits = grep(repo.path(), "needle", Syntax::Literal, &path);

    assert_eq!(lines(&hits), [(repo.path().join("needle.txt"), 1)]);
}

#[test]
fn searches_only_the_jobs_root() {
    let repo = fixture_repo();
    for folder in ["sub", "sibling"] {
        fs::create_dir(repo.path().join(folder)).unwrap();
        fs::write(repo.path().join(folder).join("a.txt"), "needle\n").unwrap();
    }
    let sub = repo.path().join("sub");

    for (tool, path) in each_tool() {
        let hits = grep(&sub, "needle", Syntax::Literal, &path);

        assert_eq!(lines(&hits), [(sub.join("a.txt"), 1)], "{tool:?}");
    }
}

#[test]
fn a_stopped_search_returns_nothing() {
    let repo = fixture_repo();
    let path = search_path(&["grep"]).unwrap();

    let outcome = run(
        &job(repo.path(), "hello", Syntax::Literal),
        path.path().as_os_str(),
        &|| true,
        &mut |_| {},
    );

    assert_eq!(outcome, None);
}

#[test]
fn grepper_tags_results_with_the_jobs_generation() {
    let repo = fixture_repo();
    let (grepper, outcomes) = Grepper::spawn(OsStr::new("").to_owned());
    let mut sent = job(repo.path(), "hello", Syntax::Literal);
    sent.generation = 7;

    grepper.submit(sent);

    let result = outcomes.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(result.generation, 7);
}

#[test]
fn an_unreadable_folder_does_not_fail_a_search_with_no_hits() {
    let repo = fixture_repo();
    let locked = repo.path().join("locked");
    fs::create_dir(&locked).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read_dir(&locked).is_ok() {
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        return;
    }

    let outcomes: Vec<_> = each_tool()
        .into_iter()
        .map(|(tool, path)| {
            let outcome = run(
                &job(repo.path(), "absent-needle", Syntax::Literal),
                path.path().as_os_str(),
                &|| false,
                &mut |_| {},
            );
            (tool, outcome)
        })
        .collect();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();

    for (tool, outcome) in outcomes {
        let hits = outcome
            .unwrap()
            .unwrap_or_else(|e| panic!("{tool:?}: {e:?}"));
        assert!(hits.hits.is_empty(), "{tool:?}");
    }
}

#[test]
fn grep_skips_a_fifo() {
    // macOS's BSD grep reads a FIFO by default; GNU grep, often first on PATH, skips it.
    let path = tempfile::tempdir().unwrap();
    let bsd = Path::new("/usr/bin/grep");
    let program = if bsd.is_file() {
        bsd.to_path_buf()
    } else {
        search_path(&["grep"])
            .unwrap()
            .path()
            .join("grep")
            .canonicalize()
            .unwrap()
    };
    symlink(program, path.path().join("grep")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.txt"), "needle\n").unwrap();
    let status = std::process::Command::new("mkfifo")
        .arg(dir.path().join("pipe"))
        .status()
        .unwrap();
    assert!(status.success());

    let (sent, received) = std::sync::mpsc::channel();
    let root = dir.path().to_path_buf();
    let cancel = CancelToken::new();
    let mut searched = job(&root, "needle", Syntax::Literal);
    searched.cancel = cancel.clone();
    let stopper = cancel.clone();
    std::thread::spawn(move || {
        let stop = || stopper.is_cancelled();
        let _ = sent.send(run(&searched, path.path().as_os_str(), &stop, &mut |_| {}));
    });

    let outcome = received.recv_timeout(Duration::from_secs(5));
    cancel.cancel();
    let hits = outcome.expect("grep returns").unwrap().unwrap();
    assert_eq!(lines(&hits), [(root.join("a.txt"), 1)]);
}

#[test]
fn git_grep_skips_an_untracked_node_modules() {
    let path = search_path(&["git"]).unwrap();
    let repo = fixture_repo();
    let modules = repo.path().join("sub/node_modules");
    fs::create_dir_all(&modules).unwrap();
    fs::write(modules.join("x.js"), "needle\n").unwrap();

    let hits = grep(repo.path(), "needle", Syntax::Literal, &path);

    assert!(hits.hits.is_empty(), "{hits:?}");
}
