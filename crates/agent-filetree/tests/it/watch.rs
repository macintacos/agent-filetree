use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use agent_filetree::tree::RealFs;
use agent_filetree::watch::{
    Backend, Changes, POLL_INTERVAL, WINDOW, Watcher, common_dir, git_dir,
};

use crate::support::{fixture_repo, git};

const PER_ATTEMPT: Duration = Duration::from_secs(5);
const ATTEMPTS: u32 = 36;
/// `FSEvents` can go silent for over 30 s on a busy Mac.
const ARRIVAL: Duration = PER_ATTEMPT.saturating_mul(ATTEMPTS);
const POLLED: Duration = POLL_INTERVAL.saturating_mul(3).saturating_add(WINDOW);

fn canonical_tempdir() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = fs::canonicalize(dir.path()).unwrap();
    (dir, path)
}

fn watching(backend: Backend, root: &Path, folders: &[&Path]) -> (Watcher, Receiver<Changes>) {
    let (mut watcher, changes) = Watcher::spawn(backend, Instant::now);
    watcher.set_folders(root, set(folders));
    if backend == Backend::Native {
        wait_until_delivering(&changes, root);
    }
    (watcher, changes)
}

fn set(folders: &[&Path]) -> BTreeSet<PathBuf> {
    folders.iter().map(|folder| folder.to_path_buf()).collect()
}

/// Writes a probe file into `folder` until a batch names it, then drains until a quiet
/// `WINDOW * 2`, so a native stream that starts late cannot swallow the test's own write.
fn wait_until_delivering(changes: &Receiver<Changes>, folder: &Path) {
    let deadline = Instant::now() + ARRIVAL;
    let mut probe = 0;
    while !batch_where(changes, Duration::from_millis(50), |batch| {
        batch.folders().contains(folder)
    }) {
        assert!(
            Instant::now() < deadline,
            "no batch named {}",
            folder.display()
        );
        fs::write(folder.join(format!("probe-{probe}")), "").unwrap();
        probe += 1;
    }
    while changes.recv_timeout(WINDOW * 2).is_ok() {}
}

/// Drains batches until none comes for a while, which leaves every folder watched that will be.
fn settle(changes: &Receiver<Changes>) {
    while changes.recv_timeout(WINDOW * 3).is_ok() {}
}

/// Waits up to `within` for a batch that is `wanted`.
fn batch_where(
    changes: &Receiver<Changes>,
    within: Duration,
    mut wanted: impl FnMut(&Changes) -> bool,
) -> bool {
    let deadline = Instant::now() + within;
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match changes.recv_timeout(left) {
            Ok(batch) if wanted(&batch) => return true,
            Ok(_) => {}
            Err(_) => return false,
        }
    }
    false
}

fn names_folder(changes: &Receiver<Changes>, folder: &Path, within: Duration) -> bool {
    batch_where(changes, within, |batch| batch.folders().contains(folder))
}

/// Runs `operation` with each attempt's number until a batch is `wanted` or `ARRIVAL` passes,
/// because `FSEvents` can lose an event on a busy Mac.
fn repeat_until(
    changes: &Receiver<Changes>,
    mut operation: impl FnMut(u32),
    mut wanted: impl FnMut(&Changes) -> bool,
) -> bool {
    (0..ATTEMPTS).any(|attempt| {
        operation(attempt);
        batch_where(changes, PER_ATTEMPT, &mut wanted)
    })
}

#[test]
fn a_created_file_names_its_folder() {
    let (_dir, root) = canonical_tempdir();
    let sub = root.join("sub");
    fs::create_dir(&sub).unwrap();
    let (_watcher, changes) = watching(Backend::Native, &root, &[&sub]);

    assert!(repeat_until(
        &changes,
        |attempt| fs::write(sub.join(format!("new-{attempt}.txt")), "x").unwrap(),
        |batch| batch.folders().contains(&sub),
    ));
}

#[test]
fn deleting_and_renaming_name_the_folder() {
    let (_dir, holder) = canonical_tempdir();
    // Filled at another path, so a late event for a file made here names no watched folder.
    let setup = holder.join("setup");
    fs::create_dir_all(setup.join("deleting")).unwrap();
    fs::create_dir(setup.join("renaming")).unwrap();
    for attempt in 0..ATTEMPTS {
        fs::write(setup.join(format!("deleting/{attempt}.txt")), "x").unwrap();
    }
    fs::write(setup.join("renaming/a.txt"), "x").unwrap();
    let root = holder.join("root");
    fs::rename(&setup, &root).unwrap();

    // One folder each, so a late delete cannot stand in for the rename.
    let deleting = root.join("deleting");
    let renaming = root.join("renaming");
    let names = [renaming.join("a.txt"), renaming.join("b.txt")];
    let (_watcher, changes) = watching(Backend::Native, &root, &[&deleting, &renaming]);

    let deleted = repeat_until(
        &changes,
        |attempt| fs::remove_file(deleting.join(format!("{attempt}.txt"))).unwrap(),
        |batch| batch.folders().contains(&deleting),
    );
    assert!(deleted, "delete");

    let renamed = repeat_until(
        &changes,
        |attempt| {
            let [a, b] = &names;
            let (from, to) = if attempt % 2 == 0 { (a, b) } else { (b, a) };
            fs::rename(from, to).unwrap();
        },
        |batch| batch.folders().contains(&renaming),
    );
    assert!(renamed, "rename");
}

#[test]
fn a_folder_made_again_is_still_watched_after_a_rewatch() {
    let (_dir, root) = canonical_tempdir();
    let sub = root.join("sub");
    fs::create_dir(&sub).unwrap();
    let (mut watcher, changes) = watching(Backend::Native, &root, &[&sub]);

    let mut last = Changes::default();
    let remade = repeat_until(
        &changes,
        |_| {
            fs::remove_dir_all(&sub).unwrap();
            fs::create_dir(&sub).unwrap();
        },
        |batch| {
            last = batch.clone();
            batch.folders().contains(&root)
        },
    );
    assert!(remade, "remake");
    watcher.rewatch(&last);
    while changes.recv_timeout(WINDOW * 2).is_ok() {}

    let written = repeat_until(
        &changes,
        |attempt| fs::write(sub.join(format!("new-{attempt}.txt")), "x").unwrap(),
        |batch| batch.folders().contains(&sub),
    );
    assert!(written, "write");
}

#[test]
fn polling_watches_the_root_unasked() {
    let (_dir, root) = canonical_tempdir();
    let (_watcher, changes) = watching(Backend::Polling, &root, &[]);

    fs::write(root.join("new.txt"), "x").unwrap();

    assert!(names_folder(&changes, &root, POLLED));
}

#[test]
fn polling_stops_after_a_folder_is_released() {
    let (_dir, root) = canonical_tempdir();
    let sub = root.join("sub");
    fs::create_dir(&sub).unwrap();
    let (mut watcher, changes) = watching(Backend::Polling, &root, &[&sub]);

    watcher.set_folders(&root, BTreeSet::new());
    fs::write(sub.join("new.txt"), "x").unwrap();

    assert!(!names_folder(&changes, &sub, POLLED));
}

#[test]
fn re_rooting_moves_the_native_watch() {
    let (_a, root_a) = canonical_tempdir();
    let (_b, root_b) = canonical_tempdir();
    let sub = root_b.join("sub");
    fs::create_dir(&sub).unwrap();
    let (mut watcher, changes) = watching(Backend::Native, &root_a, &[]);

    watcher.set_folders(&root_b, set(&[&sub]));
    wait_until_delivering(&changes, &root_b);

    let mut named = BTreeSet::new();
    let arrived = repeat_until(
        &changes,
        |attempt| {
            fs::write(root_a.join(format!("old-{attempt}.txt")), "x").unwrap();
            // Only this write names `sub`, so a late probe cannot stand in for it.
            fs::write(sub.join(format!("new-{attempt}.txt")), "x").unwrap();
        },
        |batch| {
            named.extend(batch.folders());
            batch.folders().contains(&sub)
        },
    );
    while let Ok(batch) = changes.recv_timeout(WINDOW * 2) {
        named.extend(batch.folders());
    }
    assert!(arrived, "{named:?}");
    assert!(!named.contains(&root_a), "{named:?}");
}

#[test]
fn re_rooting_moves_the_polling_watch() {
    let (_a, root_a) = canonical_tempdir();
    let (_b, root_b) = canonical_tempdir();
    let (mut watcher, changes) = watching(Backend::Polling, &root_a, &[]);

    watcher.set_folders(&root_b, BTreeSet::new());
    fs::write(root_a.join("old.txt"), "x").unwrap();
    fs::write(root_b.join("new.txt"), "x").unwrap();

    let mut named = BTreeSet::new();
    let deadline = Instant::now() + POLLED;
    while let Some(left) = deadline.checked_duration_since(Instant::now())
        && let Ok(batch) = changes.recv_timeout(left)
    {
        named.extend(batch.folders());
    }
    assert!(named.contains(&root_b), "{named:?}");
    assert!(!named.contains(&root_a), "{named:?}");
}

#[test]
fn staging_a_file_asks_for_git() {
    let repo = fixture_repo();
    let (_dir, holder) = canonical_tempdir();
    // Moved once built, so a late event for its own commits names no watched git dir.
    let root = holder.join("root");
    fs::rename(repo.path(), &root).unwrap();
    let (_watcher, changes) = watching(Backend::Native, &root, &[]);

    assert!(repeat_until(
        &changes,
        |attempt| {
            let name = format!("staged-{attempt}.txt");
            fs::write(root.join(&name), "x").unwrap();
            assert!(git(&root, &["add", &name]).status.success());
        },
        |batch| batch.git,
    ));
}

/// A repo at `root` with two commits, which `main` can be moved between without a file changing.
fn two_commits(root: &Path) {
    let commit = ["commit", "-q", "--allow-empty", "-m", "x"];
    for args in [&["init", "-q", "-b", "main"][..], &commit, &commit] {
        assert!(git(root, args).status.success());
    }
}

/// Whether moving the branch of the work tree at `root` back and forth asks for git.
fn moving_its_branch_asks_for_git(root: &Path, changes: &Receiver<Changes>) -> bool {
    let log = String::from_utf8(git(root, &["log", "--format=%H"]).stdout).unwrap();
    let mut commits = log.lines().cycle();

    repeat_until(
        changes,
        |_| {
            let commit = commits.next().expect("the repo has commits");
            assert!(
                git(root, &["reset", "-q", "--soft", commit])
                    .status
                    .success()
            );
        },
        |batch| batch.git,
    )
}

#[test]
fn moving_a_branch_with_no_file_changed_asks_for_git() {
    let (_dir, holder) = canonical_tempdir();
    let root = holder.join("root");
    fs::create_dir(&root).unwrap();
    two_commits(&root);
    let worktree = add_worktree(&root, &holder);

    for root in [root, worktree] {
        let (_watcher, changes) = watching(Backend::Native, &root, &[]);

        assert!(
            moving_its_branch_asks_for_git(&root, &changes),
            "{}",
            root.display()
        );
    }
}

#[test]
fn a_new_config_or_exclude_asks_for_git_in_every_work_tree() {
    let (_dir, holder) = canonical_tempdir();
    let main = holder.join("root");
    fs::create_dir(&main).unwrap();
    two_commits(&main);
    let linked = add_worktree(&main, &holder);

    for root in [&main, &linked] {
        let (_watcher, changes) = watching(Backend::Native, root, &[]);
        for file in ["config", "info/exclude"] {
            let path = main.join(".git").join(file);
            let text = fs::read_to_string(&path).unwrap();

            let asks = repeat_until(
                &changes,
                |attempt| fs::write(&path, format!("{text}# {attempt}\n")).unwrap(),
                |batch| batch.git,
            );

            assert!(asks, "{file} in {}", root.display());
            while changes.recv_timeout(WINDOW * 2).is_ok() {}
        }
    }
}

#[test]
fn re_rooting_watches_the_other_repo() {
    let (_plain, plain) = canonical_tempdir();
    let (_repo, repo) = canonical_tempdir();
    two_commits(&repo);
    let (mut watcher, changes) = watching(Backend::Native, &plain, &[]);

    watcher.set_folders(&repo, BTreeSet::new());
    wait_until_delivering(&changes, &repo);

    assert!(moving_its_branch_asks_for_git(&repo, &changes));
}

#[cfg(target_os = "macos")]
#[test]
fn a_native_watcher_asks_for_a_rescan_with_no_file_changed() {
    let (_dir, root) = canonical_tempdir();
    let (mut watcher, changes) = Watcher::spawn(Backend::Native, Instant::now);
    watcher.set_folders(&root, BTreeSet::new());

    // A rescan notice from `FSEvents` itself sets `git` too.
    assert!(batch_where(&changes, ARRIVAL, |batch| {
        batch.rescan && !batch.git
    }));
}

#[test]
fn a_whole_work_tree_is_seen_only_from_its_top_and_without_polling() {
    let (_dir, holder) = canonical_tempdir();
    let repo = holder.join("repo");
    fs::create_dir_all(repo.join("src")).unwrap();
    two_commits(&repo);
    let worktree = add_worktree(&repo, &holder);
    let plain = holder.join("plain");
    fs::create_dir(&plain).unwrap();

    for (root, is_whole) in [
        (&repo, true),
        (&worktree, true),
        (&repo.join("src"), false),
        // Outside git, inotify watches only the folders that show.
        (&plain, cfg!(target_os = "macos")),
    ] {
        let (mut watcher, changes) = Watcher::spawn(Backend::Native, Instant::now);
        watcher.set_folders(root, BTreeSet::new());
        settle(&changes);
        assert_eq!(watcher.sees_work_tree(), is_whole, "{}", root.display());

        let (mut watcher, _changes) = Watcher::spawn(Backend::Polling, Instant::now);
        watcher.set_folders(root, BTreeSet::new());
        assert!(!watcher.sees_work_tree(), "{}", root.display());
    }
}

/// A repo at `root` that ignores `build/`, with folders in it and beside it.
fn repo_with_folders(root: &Path) {
    fs::create_dir_all(root.join("src/deep")).unwrap();
    fs::create_dir_all(root.join("build/out")).unwrap();
    fs::write(root.join(".gitignore"), "build/\n").unwrap();
    two_commits(root);
}

/// Whether writing files into `folder` names it.
fn writing_names(changes: &Receiver<Changes>, folder: &Path) -> bool {
    repeat_until(
        changes,
        |attempt| fs::write(folder.join(format!("written-{attempt}")), "x").unwrap(),
        |batch| batch.folders().contains(folder),
    )
}

#[test]
fn a_change_in_a_folder_that_does_not_show_names_it() {
    let (_dir, root) = canonical_tempdir();
    repo_with_folders(&root);
    let (_watcher, changes) = watching(Backend::Native, &root, &[]);

    assert!(writing_names(&changes, &root.join("src/deep")));
}

#[test]
fn a_folder_that_comes_later_is_watched_with_those_in_it() {
    let (_dir, holder) = canonical_tempdir();
    let root = holder.join("root");
    repo_with_folders(&root);
    let elsewhere = holder.join("elsewhere");
    fs::create_dir_all(elsewhere.join("inner")).unwrap();
    let (_watcher, changes) = watching(Backend::Native, &root, &[]);
    settle(&changes);

    fs::create_dir_all(root.join("src/made/inner")).unwrap();
    fs::rename(&elsewhere, root.join("src/moved")).unwrap();
    settle(&changes);

    for folder in ["src/made/inner", "src/moved/inner"] {
        assert!(writing_names(&changes, &root.join(folder)), "{folder}");
    }
}

#[test]
fn a_renamed_folder_is_named_by_its_new_path_alone() {
    let (_dir, root) = canonical_tempdir();
    repo_with_folders(&root);
    let (_watcher, changes) = watching(Backend::Native, &root, &[]);
    settle(&changes);

    fs::rename(root.join("src"), root.join("lib")).unwrap();
    settle(&changes);

    let mut named = BTreeSet::new();
    let deep = root.join("lib/deep");
    let arrived = repeat_until(
        &changes,
        |attempt| fs::write(deep.join(format!("written-{attempt}")), "x").unwrap(),
        |batch| {
            named.extend(batch.folders());
            batch.folders().contains(&deep)
        },
    );
    assert!(arrived, "{named:?}");
    assert!(!named.contains(&root.join("src/deep")), "{named:?}");
}

#[test]
fn a_folder_that_git_stops_ignoring_is_watched() {
    let (_dir, root) = canonical_tempdir();
    repo_with_folders(&root);
    let (_watcher, changes) = watching(Backend::Native, &root, &[]);
    settle(&changes);

    fs::write(root.join(".gitignore"), "").unwrap();
    settle(&changes);

    assert!(writing_names(&changes, &root.join("build/out")));
}

/// What changed in the work tree while its folders were not all watched yet had no event.
#[cfg(target_os = "linux")]
#[test]
fn a_root_is_named_once_its_whole_work_tree_is_watched() {
    let (_dir, root) = canonical_tempdir();
    repo_with_folders(&root);
    let (mut watcher, changes) = Watcher::spawn(Backend::Native, Instant::now);

    watcher.set_folders(&root, BTreeSet::new());

    assert!(batch_where(&changes, ARRIVAL, |batch| {
        batch.paths.contains(&root)
    }));
    assert!(watcher.sees_work_tree());
}

/// `FSEvents` reports every folder below the root, and costs the same for any number of them.
#[cfg(target_os = "linux")]
#[test]
fn a_folder_that_git_ignores_takes_no_watch() {
    let (_dir, root) = canonical_tempdir();
    repo_with_folders(&root);
    let (_watcher, changes) = watching(Backend::Native, &root, &[]);
    settle(&changes);

    fs::write(root.join("build/out/a.o"), "x").unwrap();
    fs::create_dir(root.join("build/more")).unwrap();

    assert!(!batch_where(&changes, WINDOW * 3, |_| true));
}

/// `FSEvents` holds one watch however many folders git ignores.
#[cfg(target_os = "linux")]
#[test]
fn a_folder_that_git_comes_to_ignore_gives_its_watch_back() {
    let (_dir, root) = canonical_tempdir();
    repo_with_folders(&root);
    let (_watcher, changes) = watching(Backend::Native, &root, &[]);
    settle(&changes);
    let held = watches_held();

    fs::write(root.join(".gitignore"), "build/\ndeep/\n").unwrap();
    settle(&changes);

    assert_eq!(watches_held(), held - 1);
}

#[cfg(target_os = "linux")]
#[test]
fn a_folder_that_shows_takes_a_watch_back_from_those_that_do_not() {
    if !is_in_own_namespace("watch::a_folder_that_shows_takes_a_watch_back_from_those_that_do_not")
    {
        return;
    }
    let (_dir, root) = canonical_tempdir();
    repo_with_folders(&root);
    let src = root.join("src");
    let (mut watcher, changes) = watching(Backend::Native, &root, &[]);
    settle(&changes);
    let held = watches_held();
    fs::write("/proc/sys/user/max_inotify_watches", held.to_string()).unwrap();

    watcher.set_folders(&root, set(&[&src]));

    assert!((1..held).contains(&watches_held()), "polls, or kept all");
    assert!(!watcher.sees_work_tree());
    assert!(writing_names(&changes, &src));
}

/// How many inotify watches this process holds.
#[cfg(target_os = "linux")]
fn watches_held() -> usize {
    let open_files = fs::read_dir("/proc/self/fdinfo").unwrap();
    open_files
        .filter_map(|file| fs::read_to_string(file.unwrap().path()).ok())
        .map(|info| info.matches("inotify wd:").count())
        .sum()
}

/// Runs the test called `name` again as the root of a user namespace, whose limit on watches it
/// may set, and returns whether this is that run. Skips the test where the kernel refuses one.
#[cfg(target_os = "linux")]
fn is_in_own_namespace(name: &str) -> bool {
    const MARK: &str = "AGENT_FILETREE_OWN_NAMESPACE";
    if std::env::var_os(MARK).is_some() {
        return true;
    }

    let in_namespace = |program: &Path, args: &[&str]| {
        std::process::Command::new("unshare")
            .args(["--user", "--map-root-user"])
            .arg(program)
            .args(args)
            .env(MARK, "1")
            .status()
            .is_ok_and(|status| status.success())
    };
    if !in_namespace(Path::new("true"), &[]) {
        eprintln!("skipped {name}: the kernel refuses a user namespace");
        return false;
    }
    let tests = std::env::current_exe().unwrap();
    assert!(in_namespace(&tests, &[name, "--exact", "--nocapture"]));

    false
}

#[test]
fn git_dir_finds_dot_git_above_the_root() {
    let repo = fixture_repo();
    let root = fs::canonicalize(repo.path()).unwrap();
    let (_plain, plain) = canonical_tempdir();

    let git_dir_of_src = git_dir(&root.join("src"), &RealFs);
    assert_eq!(git_dir_of_src, Some(root.join(".git")));
    assert_eq!(git_dir(&plain, &RealFs), None);
}

/// Adds a worktree of the repo at `root`, named `linked`, under `holder`.
fn add_worktree(root: &Path, holder: &Path) -> PathBuf {
    let worktree = holder.join("linked");
    let added = git(
        root,
        &["worktree", "add", "-q", worktree.to_str().unwrap(), "HEAD"],
    );
    assert!(added.status.success(), "{added:?}");

    worktree
}

#[test]
fn git_dir_follows_a_linked_worktrees_gitdir_file() {
    let repo = fixture_repo();
    let root = fs::canonicalize(repo.path()).unwrap();
    let (_holder, holder) = canonical_tempdir();
    let worktree = add_worktree(&root, &holder);

    assert_eq!(
        git_dir(&worktree, &RealFs),
        Some(root.join(".git/worktrees/linked"))
    );
}

#[test]
fn common_dir_is_shared_by_a_repositorys_worktrees() {
    let repo = fixture_repo();
    let root = fs::canonicalize(repo.path()).unwrap();
    let (_holder, holder) = canonical_tempdir();
    let worktree = add_worktree(&root, &holder);

    for folder in [&root, &worktree] {
        let git_dir = git_dir(folder, &RealFs).unwrap();
        assert_eq!(
            common_dir(&git_dir, &RealFs),
            Some(root.join(".git")),
            "{}",
            folder.display()
        );
    }
}
