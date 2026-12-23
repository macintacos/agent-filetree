use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agent_filetree::commits::{self, run_git};
use agent_filetree::follow::{ConnectionState, Followed};
use agent_filetree::guards::decide::{
    Action, Decision, Effect, GuardList, Scope, decide, guarded_path,
};
use agent_filetree::guards::paths::{PathCase, realpath_deep};
use agent_filetree::guards::{Change, GuardError, GuardToggle, Guards, guard_file, open, toggle};
use agent_filetree::opencode::{self, Follow, FollowConfig, StreamLimits, follow_session};
use agent_filetree_core::{Activity, GuardFile, GuardPath, Phase, repo_key};
use serde_json::json;
use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::support::{git, lines};

fn job(file: &Path, entries: &[&str]) -> GuardToggle {
    GuardToggle {
        file: file.to_path_buf(),
        entries: entries.iter().map(|entry| path(entry)).collect(),
        case: PathCase::Sensitive,
    }
}

fn path(path: &str) -> GuardPath {
    GuardPath::try_from(path.to_owned()).unwrap()
}

fn set(paths: &[&str]) -> BTreeSet<GuardPath> {
    paths.iter().map(|p| path(p)).collect()
}

fn open_plain(dir: &Path, state: &Path) -> Guards {
    open(dir, state, run_git).unwrap()
}

#[test]
fn writes_every_valid_contract_case() {
    for case in lines(include_str!(
        "../../../../tests/fixtures/contracts/guard-file-valid.jsonl"
    )) {
        let state = tempfile::tempdir().unwrap();
        let file = state.path().join("guards.json");
        let paths: Vec<GuardPath> = serde_json::from_value(case["value"]["paths"].clone()).unwrap();
        let mut sorted = paths.clone();
        sorted.sort();

        toggle(&GuardToggle {
            file: file.clone(),
            entries: paths,
            case: PathCase::Sensitive,
        })
        .unwrap();

        let bytes = fs::read(&file).unwrap();
        let written: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            written,
            json!({"version": 1, "paths": sorted}),
            "{}",
            case["case"]
        );
        serde_json::from_slice::<GuardFile>(&bytes).unwrap();
    }
}

#[test]
fn names_the_file_by_the_repo_key_vectors() {
    for vector in lines(include_str!(
        "../../../../tests/fixtures/contracts/repo-keys.jsonl"
    )) {
        let root = vector["root"].as_str().unwrap();
        let key = vector["key"].as_str().unwrap();

        assert_eq!(
            guard_file(Path::new("/state"), root),
            PathBuf::from(format!("/state/agent-filetree/guards/{key}.json"))
        );
    }
}

#[test]
fn toggling_adds_and_removes_atomically() {
    let work = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let guards = open_plain(work.path(), state.path());

    let added = toggle(&job(&guards.file, &["a.txt"])).unwrap();
    let inode = fs::metadata(&guards.file).unwrap().ino();
    let removed = toggle(&job(&guards.file, &["a.txt"])).unwrap();

    assert_eq!(added, (set(&["a.txt"]), Change::Guarded(1)));
    assert_eq!(removed, (set(&[]), Change::Unguarded(1)));
    assert_ne!(fs::metadata(&guards.file).unwrap().ino(), inode);
    let names: Vec<_> = fs::read_dir(guards.file.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, [guards.file.file_name().unwrap()]);
}

#[test]
fn keeps_entries_another_writer_added() {
    let state = tempfile::tempdir().unwrap();
    let file = state.path().join("agent-filetree/guards/key.json");
    let mine = job(&file, &["mine"]);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, r#"{"version":1,"paths":["other"]}"#).unwrap();

    let (paths, _) = toggle(&mine).unwrap();

    assert_eq!(paths, set(&["mine", "other"]));
}

#[test]
fn never_overwrites_an_invalid_file() {
    let work = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(work.path()).unwrap();
    let file = guard_file(state.path(), root.to_str().unwrap());
    let invalid = br#"{"version":2,"paths":[]}"#;
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, invalid).unwrap();

    assert_eq!(
        open(work.path(), state.path(), run_git),
        Err(GuardError::Invalid)
    );
    assert_eq!(toggle(&job(&file, &["a"])), Err(GuardError::Invalid));
    assert_eq!(fs::read(&file).unwrap(), invalid);
}

#[test]
fn reports_not_saved_when_the_guard_folder_is_read_only() {
    let state = tempfile::tempdir().unwrap();
    let folder = state.path().join("guards");
    fs::create_dir(&folder).unwrap();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).unwrap();

    let result = toggle(&job(&folder.join("key.json"), &["a"]));

    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(result, Err(GuardError::NotSaved));
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
}

#[test]
fn opens_as_unavailable_when_the_guard_file_is_unreadable() {
    let work = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(work.path()).unwrap();
    fs::create_dir_all(guard_file(state.path(), root.to_str().unwrap())).unwrap();

    assert_eq!(
        open(work.path(), state.path(), run_git),
        Err(GuardError::Unavailable)
    );
}

#[test]
fn opens_the_worktree_root_from_a_subfolder() {
    let repo = tempfile::tempdir().unwrap();
    assert!(git(repo.path(), &["init", "-q", "."]).status.success());
    let sub = repo.path().join("sub");
    fs::create_dir(&sub).unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(repo.path()).unwrap();

    let guards = open_plain(&sub, state.path());

    assert_eq!(
        guards.file,
        state.path().join(format!(
            "agent-filetree/guards/{}.json",
            repo_key(root.to_str().unwrap())
        ))
    );
    assert_eq!(guards.prefix, PathBuf::from("sub"));
    assert_eq!(guards.entry(&sub.join("a.txt")), Some(path("sub/a.txt")));
}

#[test]
fn opens_outside_git_at_the_dirs_realpath() {
    let work = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(work.path()).unwrap();

    let guards = open_plain(work.path(), state.path());

    assert_eq!(guards.prefix, PathBuf::new());
    assert_eq!(
        guards.file,
        guard_file(state.path(), root.to_str().unwrap())
    );
}

#[test]
fn guards_survive_a_reopen() {
    let work = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let guards = open_plain(work.path(), state.path());

    toggle(&job(&guards.file, &["a.txt"])).unwrap();

    assert_eq!(open_plain(work.path(), state.path()).paths, set(&["a.txt"]));
}

fn strings(value: &serde_json::Value) -> Vec<String> {
    value.as_array().map_or_else(Vec::new, |items| {
        items
            .iter()
            .map(|item| item.as_str().unwrap().to_owned())
            .collect()
    })
}

/// The decision the contract `case` gets, built in fresh temp dirs, and the one its line
/// expects.
// keep in sync with the beforeEach in plugins/opencode/guards/decide.test.ts
fn decide_case(case: &serde_json::Value) -> (Option<Decision>, Option<Decision>) {
    let home_dir = tempfile::tempdir().unwrap();
    let state_dir = tempfile::tempdir().unwrap();
    let home = fs::canonicalize(home_dir.path()).unwrap();
    let state = fs::canonicalize(state_dir.path()).unwrap();
    let root = home.join("proj");
    let placed = |text: &str| {
        text.replace("{root}", root.to_str().unwrap())
            .replace("{home}", home.to_str().unwrap())
            .replace("{state}", state.to_str().unwrap())
    };

    fs::create_dir_all(root.join("src/secret")).unwrap();
    fs::create_dir(root.join("notes")).unwrap();
    fs::write(root.join("src/secret/plan.txt"), "plum").unwrap();
    fs::write(root.join("src/secretary.txt"), "").unwrap();
    fs::write(root.join("src/open.txt"), "").unwrap();
    symlink(root.join("src/secret"), root.join("alias")).unwrap();
    for dir in strings(&case["dirs"]) {
        fs::create_dir_all(placed(&dir)).unwrap();
    }
    for file in strings(&case["files"]) {
        fs::write(placed(&file), "").unwrap();
    }
    for link in case["links"].as_array().into_iter().flatten() {
        let [target, link] = strings(link).try_into().unwrap();
        symlink(placed(&target), placed(&link)).unwrap();
    }

    let scope = Scope {
        directory: PathBuf::from(placed(case["directory"].as_str().unwrap_or("{root}"))),
        root: root.clone(),
        case: match case["pathCase"].as_str() {
            Some("insensitive") => PathCase::Insensitive,
            _ => PathCase::Sensitive,
        },
        guard_dir: realpath_deep(
            Path::new(&placed(
                case["guardDir"]
                    .as_str()
                    .unwrap_or("{state}/agent-filetree/guards"),
            )),
            |path| fs::canonicalize(path),
        ),
        home: Some(home.clone()),
        realpath: |path| fs::canonicalize(path),
    };
    let guards = match case["invalid"].as_str() {
        Some(invalid) => GuardList::Invalid(invalid.to_owned()),
        None if case["guards"].is_null() => {
            GuardList::Paths(vec![path("src/secret"), path("notes/Plan.md")])
        }
        None => GuardList::Paths(strings(&case["guards"]).iter().map(|p| path(p)).collect()),
    };
    let resources: Vec<String> = strings(&case["resources"])
        .iter()
        .map(|r| placed(r))
        .collect();
    let resources: Vec<&str> = resources.iter().map(String::as_str).collect();

    let decided = match case["action"].as_str().unwrap() {
        "edit" => decide(Action::Edit, &resources, &scope, &guards),
        "shell" => decide(Action::Shell, &resources, &scope, &guards),
        _ => None,
    };
    let expected = case["decision"].as_object().map(|decision| Decision {
        effect: match decision["effect"].as_str().unwrap() {
            "deny" => Effect::Deny,
            "ask" => Effect::Ask,
            other => panic!("unknown effect {other}"),
        },
        message: placed(decision["message"].as_str().unwrap()),
    });
    (decided, expected)
}

#[test]
fn decides_every_contract_case() {
    let mismatches: Vec<String> = lines(include_str!(
        "../../../../tests/fixtures/contracts/guard-decisions.jsonl"
    ))
    .filter_map(|case| {
        let (decided, expected) = decide_case(&case);
        (decided != expected).then(|| format!("{}: {decided:?} != {expected:?}", case["case"]))
    })
    .collect();

    assert!(mismatches.is_empty(), "{mismatches:#?}");
}

// The plugins' `decide.ts` writes the same messages, so this holds its wording to the parser too.
#[test]
fn a_contract_message_names_a_guarded_path_only_when_a_guard_denied_an_edit() {
    let cases = lines(include_str!(
        "../../../../tests/fixtures/contracts/guard-decisions.jsonl"
    ));
    for case in cases.filter(|case| !case["decision"].is_null()) {
        let name = case["case"].as_str().unwrap();
        let is_guards_denial =
            case["decision"]["effect"] == "deny" && !name.starts_with("guard directory");

        let message = case["decision"]["message"].as_str().unwrap();

        assert_eq!(guarded_path(message).is_some(), is_guards_denial, "{name}");
    }
}

fn epoch_ms() -> u64 {
    u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap()
}

fn sandbox_var(name: &str) -> PathBuf {
    PathBuf::from(std::env::var(name).expect("run it through mise run test opencode"))
}

fn denied_by_guard(activity: &Activity, file: &Path) -> bool {
    activity.phase == Phase::Denied
        && activity.paths.iter().any(|path| path == file)
        && activity.reason.as_deref().is_some_and(|reason| {
            reason.starts_with("agent-filetree: ") && reason.contains("guarded.txt is guarded")
        })
}

#[tokio::test]
#[ignore = "live: needs the private OpenCode server that mise run test opencode starts"]
async fn a_companion_guard_denies_the_edit() {
    let service_file = sandbox_var("OPENCODE_SANDBOX_SERVICE_FILE");
    let dir = fs::canonicalize(sandbox_var("OPENCODE_SANDBOX_DIR")).unwrap();
    let state_home = sandbox_var("OPENCODE_SANDBOX_STATE_HOME");
    let file = dir.join("guarded.txt");
    fs::write(&file, "plum\n").unwrap();
    let guards = open(&dir, &state_home, run_git).unwrap();
    let entry = guards.entry(&file).unwrap();
    let flip = job(&guards.file, &[entry.as_str()]);
    let (guarded, _) = toggle(&flip).unwrap();
    assert!(guarded.contains(&entry));

    let (tx, mut followed) = mpsc::channel(64);
    tokio::spawn(follow_session(
        FollowConfig {
            service_file,
            limits: StreamLimits::DEFAULT,
            follow: Follow::Under(dir.clone()),
            now: epoch_ms,
            commit_files: commits::git_commit_files,
            backfill_cap: opencode::BACKFILL_CAP,
        },
        tx,
    ));
    timeout(Duration::from_secs(10), async {
        while let Some(next) = followed.recv().await {
            if matches!(
                next,
                Followed::Connection(ConnectionState::Connected { .. })
            ) {
                return;
            }
        }
        panic!("follow stopped");
    })
    .await
    .expect("never connected");

    let turn = tokio::task::spawn_blocking(|| {
        Command::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../.mise/tasks/try"
        ))
        .arg("turn")
        .arg("Using your file tools, not the shell, replace plum with pear in guarded.txt.")
        .stdout(Stdio::null())
        .status()
    });
    timeout(Duration::from_secs(60), async {
        while let Some(next) = followed.recv().await {
            if let Followed::Activity(batch) = next
                && batch
                    .iter()
                    .any(|activity| denied_by_guard(activity, &file))
            {
                return;
            }
        }
        panic!("follow stopped");
    })
    .await
    .expect("no denied Activity for guarded.txt in time");
    // a denied tool may fail the turn; the denial above is the check
    let _ = turn.await;

    assert_eq!(fs::read_to_string(&file).unwrap(), "plum\n");
    let (unguarded, _) = toggle(&flip).unwrap();
    assert!(!unguarded.contains(&entry));
}
