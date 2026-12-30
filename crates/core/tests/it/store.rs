//! The store's fold: badges, feed and touches per session family, from the shared fixtures and
//! from records built here.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use agent_filetree_core::{
    Activity, Agent, Badge, ENDED_TOUCHES, FAMILIES, FEED_LINES, FOUND_REVEALED, FileBadge,
    GitAction, Kind, LIT_FOR, MARKS, Outcome, Phase, RUN_CAP, Store, Touch, WriteKind,
};

use crate::support::fixture_lines;

fn fold_fixture(relative: &str) -> (Store, BTreeSet<String>) {
    let mut store = Store::default();
    let mut roots = BTreeSet::new();
    for line in fixture_lines(relative) {
        let activity: Activity = serde_json::from_str(&line).expect("parses");
        roots.insert(activity.root_session_id.clone());
        store.apply(&activity);
    }
    (store, roots)
}

fn badges_by_family<'a>(
    store: &'a Store,
    roots: &'a BTreeSet<String>,
) -> BTreeMap<&'a str, &'a BTreeMap<PathBuf, FileBadge>> {
    roots
        .iter()
        .map(|root| (root.as_str(), &store.family(root).expect("family").badges))
        .collect()
}

fn record(root: &str, call: &str, phase: Phase) -> Activity {
    Activity {
        agent: Agent::Opencode,
        session_id: root.into(),
        root_session_id: root.into(),
        parent_session_id: None,
        agent_id: None,
        agent_type: None,
        call_id: call.into(),
        tool: "tool".into(),
        kind: Kind::Read,
        write_kind: None,
        git_action: None,
        commit: None,
        paths: Vec::new(),
        location: "/w".into(),
        commands: Vec::new(),
        phase,
        reason: None,
        error: None,
        truncated: None,
        at: 0,
    }
}

fn paths(list: &[&str]) -> Vec<PathBuf> {
    list.iter().map(PathBuf::from).collect()
}

fn succeeded(kind: Kind, list: &[&str], at: u64) -> Activity {
    let call = format!("{kind:?} {list:?} {at}");
    Activity {
        kind,
        paths: paths(list),
        at,
        ..record("r", &call, Phase::Succeeded)
    }
}

fn read(path: &str, at: u64) -> Activity {
    succeeded(Kind::Read, &[path], at)
}

fn write(path: &str, at: u64) -> Activity {
    succeeded(Kind::Write, &[path], at)
}

fn written(write_kind: WriteKind, list: &[&str], at: u64) -> Activity {
    Activity {
        write_kind: Some(write_kind),
        call_id: format!("{write_kind:?} {list:?} {at}"),
        ..succeeded(Kind::Write, list, at)
    }
}

fn commit(list: &[&str], at: u64) -> Activity {
    Activity {
        git_action: Some(GitAction::Commit),
        ..succeeded(Kind::Git, list, at)
    }
}

fn push(at: u64) -> Activity {
    Activity {
        git_action: Some(GitAction::Push),
        call_id: format!("push {at}"),
        ..succeeded(Kind::Git, &[], at)
    }
}

fn search(list: &[&str], at: u64) -> Activity {
    succeeded(Kind::Search, list, at)
}

fn git(list: &[&str], at: u64) -> Activity {
    Activity {
        call_id: format!("git {list:?} {at}"),
        ..succeeded(Kind::Git, list, at)
    }
}

fn fold(records: &[Activity]) -> Store {
    let mut store = Store::default();
    for activity in records {
        store.apply(activity);
    }
    store
}

fn family(store: &Store) -> &agent_filetree_core::Family {
    store.family("r").expect("family r")
}

#[track_caller]
fn cap_ms() -> u64 {
    u64::try_from(RUN_CAP.as_millis()).expect("RUN_CAP fits in u64 milliseconds")
}

#[track_caller]
fn touch_of<'a>(store: &'a Store, root: &str, path: &str) -> &'a Touch {
    store
        .family(root)
        .expect("family")
        .touches
        .get(Path::new(path))
        .and_then(|row| row.iter().max_by_key(|touch| touch.at))
        .unwrap_or_else(|| panic!("no touch on {path}"))
}

/// `path`'s badge in family `r`, and when a call last touched the file.
#[track_caller]
fn badge_of(store: &Store, path: &str) -> (Badge, u64) {
    let file = &family(store).badges[Path::new(path)];
    (file.badge, file.at)
}

/// What was done to `path` in family `r`, the last thing last.
#[track_caller]
fn done_to(store: &Store, path: &str) -> Vec<Badge> {
    let file = &family(store).badges[Path::new(path)];
    file.done.iter().map(|(badge, _)| badge).collect()
}

#[test]
fn a_file_keeps_each_kind_of_thing_done_to_it_in_the_order_last_done() {
    use Badge::{Committed, Created, Edited, Pushed, Read};
    let created = written(WriteKind::Created, &["/w/a"], 1);
    let edited = written(WriteKind::Modified, &["/w/a"], 3);
    let records = [
        created,
        read("/w/a", 2),
        edited,
        read("/w/a", 4),
        commit(&["/w/a"], 5),
    ];

    for (count, expected) in [
        (1, &[Created][..]),
        (2, &[Created, Read]),
        (3, &[Created, Read, Edited]),
        (4, &[Created, Edited, Read]),
        (5, &[Created, Edited, Read, Committed]),
    ] {
        assert_eq!(done_to(&fold(&records[..count]), "/w/a"), expected);
    }

    let mut store = fold(&records);
    store.apply(&push(6));
    assert_eq!(done_to(&store, "/w/a"), [Created, Edited, Read, Pushed]);

    // Hooks can hand their records over in another order than the calls had.
    let mut late = records.to_vec();
    late.swap(1, 4);
    assert_eq!(
        done_to(&fold(&late), "/w/a"),
        [Created, Edited, Read, Committed]
    );
}

#[test]
fn a_push_sends_a_files_last_commit_whatever_was_done_to_it_since() {
    use Badge::{Committed, Edited, Pushed, Read};
    let a = "/w/a";
    let edited_since = vec![commit(&[a], 1), write(a, 2), push(3)];
    // A push that arrives behind a full window of newer records folds after all of them.
    let then_a_late_push = |mut records: Vec<Activity>| {
        records.extend((10..).take(MARKS).map(|at| read("/w/b", at)));
        records.push(push(5));
        records
    };

    for (records, expected) in [
        (edited_since, &[Edited, Pushed][..]),
        (
            then_a_late_push(vec![commit(&[a], 1), read(a, 9)]),
            &[Pushed, Read],
        ),
        (then_a_late_push(vec![commit(&[a], 9)]), &[Committed]),
    ] {
        assert_eq!(done_to(&fold(&records), a), expected);
    }
}

#[test]
fn opencode_fixture_yields_the_expected_badges() {
    let (store, roots) = fold_fixture("opencode/s1-activity.jsonl");

    insta::assert_debug_snapshot!(badges_by_family(&store, &roots));

    let skill = PathBuf::from("/work/.config/opencode/skills/using-superpowers/SKILL.md");
    let feed = &store
        .family("ses_db328def5ffeL45Ik1B4W7VPIu")
        .expect("family")
        .feed;
    let line = feed
        .iter()
        .find(|line| line.kind == Kind::Read && line.paths.contains(&skill))
        .expect("the SKILL.md read reaches the feed");
    let Outcome::Failed { error: Some(error) } = &line.outcome else {
        panic!("SKILL.md read is {:?}", line.outcome);
    };
    assert!(error.starts_with("File not found"), "{error}");
}

#[test]
fn claude_fixture_yields_badges_through_the_same_store() {
    let (store, roots) = fold_fixture("claude/activity.jsonl");

    insta::assert_debug_snapshot!(badges_by_family(&store, &roots));

    let feed: Vec<(&str, &Outcome)> = store
        .family("9607c579-385f-4a40-aa7b-476ca61272aa")
        .expect("family")
        .feed
        .iter()
        .map(|line| (line.call_id.as_str(), &line.outcome))
        .collect();
    assert_eq!(
        feed,
        [
            ("toolu_01Fs4g4AnGdJZuDkTCyMBKr7", &Outcome::InProgress),
            (
                "toolu_01AZ1D9hQiUHbqjN3oQJ5hut",
                &Outcome::Failed {
                    error: Some("Exit code 1".to_owned())
                }
            ),
        ]
    );
}

#[test]
fn subagent_activity_rolls_up_into_its_root_family() {
    let child = Activity {
        session_id: "root/child".into(),
        parent_session_id: Some("root".into()),
        paths: paths(&["/w/a"]),
        ..record("root", "c1", Phase::Succeeded)
    };
    let other = Activity {
        paths: paths(&["/w/b"]),
        ..record("other", "c2", Phase::Succeeded)
    };

    let store = fold(&[child, other]);

    let root: Vec<_> = store.family("root").expect("root").badges.keys().collect();
    assert_eq!(root, [&PathBuf::from("/w/a")]);
    let other: Vec<_> = store
        .family("other")
        .expect("other")
        .badges
        .keys()
        .collect();
    assert_eq!(other, [&PathBuf::from("/w/b")]);
    assert!(store.family("root/child").is_none());
}

#[test]
fn failed_calls_reach_the_feed_without_a_badge() {
    let started = Activity {
        kind: Kind::Write,
        paths: paths(&["/w/a"]),
        ..record("r", "c1", Phase::Started)
    };
    let failed = Activity {
        error: Some("boom".into()),
        phase: Phase::Failed,
        at: 1,
        ..started.clone()
    };

    let store = fold(&[started, failed]);

    let outcomes: Vec<_> = family(&store)
        .feed
        .iter()
        .map(|line| &line.outcome)
        .collect();
    assert_eq!(
        outcomes,
        [&Outcome::Failed {
            error: Some("boom".into())
        }]
    );
    assert!(family(&store).badges.is_empty());
}

#[test]
fn denied_calls_reach_the_feed_with_their_reason() {
    let started = Activity {
        kind: Kind::Write,
        paths: paths(&["/w/a"]),
        ..record("r", "c1", Phase::Started)
    };
    let denied = Activity {
        reason: Some("Permission denied: edit".into()),
        phase: Phase::Denied,
        at: 1,
        ..started.clone()
    };

    let store = fold(&[started, denied]);

    let outcomes: Vec<_> = family(&store)
        .feed
        .iter()
        .map(|line| &line.outcome)
        .collect();
    assert_eq!(
        outcomes,
        [&Outcome::Denied {
            reason: Some("Permission denied: edit".into())
        }]
    );
    assert!(family(&store).badges.is_empty());
}

#[test]
fn badges_follow_their_precedence_rules() {
    let (a, b) = ("/w/a", "/w/b");
    let moved = vec![written(WriteKind::Moved, &[a, b], 1)];
    let cases: Vec<(Vec<Activity>, &str, (Badge, u64))> = vec![
        (vec![read(a, 1)], a, (Badge::Read, 1)),
        (vec![write(a, 1)], a, (Badge::Edited, 1)),
        (vec![read(a, 1), write(a, 2)], a, (Badge::Edited, 2)),
        (vec![write(a, 5), read(a, 9)], a, (Badge::Edited, 9)),
        (
            vec![written(WriteKind::Created, &[a], 1)],
            a,
            (Badge::Created, 1),
        ),
        (
            vec![written(WriteKind::Created, &[a], 1), write(a, 2)],
            a,
            (Badge::Created, 2),
        ),
        (
            vec![written(WriteKind::Deleted, &[a], 1)],
            a,
            (Badge::Deleted, 1),
        ),
        (
            vec![
                written(WriteKind::Created, &[a], 1),
                written(WriteKind::Deleted, &[a], 2),
            ],
            a,
            (Badge::Deleted, 2),
        ),
        (vec![write(a, 1), commit(&[a], 2)], a, (Badge::Committed, 2)),
        (vec![write(a, 5), commit(&[a], 5)], a, (Badge::Committed, 5)),
        (
            vec![write(a, 1), commit(&[a], 2), write(a, 3)],
            a,
            (Badge::Edited, 3),
        ),
        (moved.clone(), a, (Badge::Deleted, 1)),
        (moved, b, (Badge::Created, 1)),
        (vec![write(a, 9), read(a, 5)], a, (Badge::Edited, 9)),
        (
            vec![write(a, 5), commit(&[a], 10), write(a, 5)],
            a,
            (Badge::Committed, 10),
        ),
    ];

    for (records, path, expected) in cases {
        let store = fold(&records);
        assert_eq!(
            badge_of(&store, path),
            expected,
            "{path} after {records:#?}"
        );
    }

    for unmarked in [search(&[a], 1), git(&[a], 1)] {
        let store = fold(std::slice::from_ref(&unmarked));
        assert!(family(&store).badges.is_empty(), "{unmarked:#?}");
    }
}

#[test]
fn a_badge_keeps_when_a_call_last_changed_its_file() {
    let a = "/w/a";
    for (records, changed_at) in [
        (vec![read(a, 1)], None),
        (vec![write(a, 1)], Some(1)),
        (vec![written(WriteKind::Created, &[a], 1)], Some(1)),
        (vec![written(WriteKind::Deleted, &[a], 1)], Some(1)),
        (vec![write(a, 1), read(a, 5)], Some(1)),
        (vec![read(a, 5), write(a, 1)], Some(1)),
        (vec![write(a, 1), write(a, 5)], Some(5)),
        (vec![write(a, 1), commit(&[a], 5), push(6)], Some(1)),
        (vec![commit(&[a], 5)], None),
    ] {
        let store = fold(&records);

        let file = &family(&store).badges[Path::new(a)];
        assert_eq!(file.changed_at, changed_at, "{records:#?}");
    }
}

#[test]
fn a_push_promotes_committed_files_to_pushed() {
    let failed_push = Activity {
        phase: Phase::Failed,
        at: 15,
        ..push(15)
    };
    let mut store = fold(&[
        write("/w/a", 1),
        write("/w/b", 2),
        commit(&["/w/a"], 10),
        failed_push,
    ]);
    assert_eq!(badge_of(&store, "/w/a"), (Badge::Committed, 10));

    store.apply(&push(20));
    assert_eq!(badge_of(&store, "/w/a"), (Badge::Pushed, 20));
    assert_eq!(badge_of(&store, "/w/b"), (Badge::Edited, 2));

    for activity in [write("/w/b", 25), commit(&["/w/b"], 30), push(20)] {
        store.apply(&activity);
    }
    assert_eq!(badge_of(&store, "/w/b"), (Badge::Committed, 30));
}

#[test]
fn a_call_reported_per_file_joins_one_feed_line() {
    let started = Activity {
        kind: Kind::Write,
        tool: "patch".into(),
        paths: paths(&["/w/a", "/w/b"]),
        ..record("r", "p1", Phase::Started)
    };
    let a = Activity {
        write_kind: Some(WriteKind::Modified),
        paths: paths(&["/w/a"]),
        phase: Phase::Succeeded,
        at: 1,
        ..started.clone()
    };
    let b = Activity {
        write_kind: Some(WriteKind::Created),
        paths: paths(&["/w/b"]),
        ..a.clone()
    };
    let mut store = fold(&[started.clone(), a, b]);

    let feed = &family(&store).feed;
    assert_eq!(feed.len(), 1);
    assert_eq!(feed[0].outcome, Outcome::Succeeded);
    assert_eq!(feed[0].paths, paths(&["/w/a", "/w/b"]));
    assert_eq!(
        family(&store).badges[&PathBuf::from("/w/a")].badge,
        Badge::Edited
    );
    assert_eq!(
        family(&store).badges[&PathBuf::from("/w/b")].badge,
        Badge::Created
    );

    store.apply(&started);
    let feed = &family(&store).feed;
    assert_eq!(feed.len(), 1);
    assert_eq!(feed[0].outcome, Outcome::Succeeded);
}

#[test]
fn a_started_touch_runs_until_its_call_ends() {
    for end in [Phase::Succeeded, Phase::Failed, Phase::Denied] {
        let started = Activity {
            kind: Kind::Write,
            paths: paths(&["/w/a", "/w/b"]),
            at: 1,
            ..record("r", "c1", Phase::Started)
        };
        let mut store = fold(std::slice::from_ref(&started));
        let running = touch_of(&store, "r", "/w/a");
        let mut expected = Touch::started(1, "c1".into());
        expected.badge = Some(Badge::Edited);
        expected.reveals = true;
        assert_eq!(*running, expected);
        assert!(running.is_running(1));

        store.apply(&Activity {
            phase: end,
            paths: paths(&["/w/a"]),
            at: 5,
            ..started
        });

        for path in ["/w/a", "/w/b"] {
            let touch = touch_of(&store, "r", path);
            assert_eq!((touch.at, touch.ended_at()), (1, 5), "{end:?} on {path}");
        }
    }
}

#[test]
fn a_call_that_only_finds_files_reveals_the_first_of_them() {
    let names: Vec<String> = (0..FOUND_REVEALED + 2)
        .map(|i| format!("/w/f{i}"))
        .collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let revealed = |kind| {
        let store = fold(&[Activity {
            kind,
            paths: paths(&names),
            ..record("r", "c1", Phase::Succeeded)
        }]);
        let reveals = |name: &&&str| touch_of(&store, "r", name).reveals;
        names.iter().filter(reveals).count()
    };

    for kind in [Kind::Search, Kind::Shell, Kind::Other] {
        assert_eq!(revealed(kind), FOUND_REVEALED, "{kind:?}");
    }
    assert_eq!(revealed(Kind::Read), names.len());
}

#[test]
fn every_file_a_command_changes_on_disk_is_revealed() {
    let names: Vec<String> = (0..FOUND_REVEALED + 2)
        .map(|i| format!("/w/f{i}"))
        .collect();
    let files: Vec<PathBuf> = names.iter().map(PathBuf::from).collect();
    let mut store = fold(&[Activity {
        kind: Kind::Shell,
        ..record("r", "c1", Phase::Started)
    }]);
    store.show("r");

    store.files_changed("c1", &files, 1);

    for name in &names {
        assert!(touch_of(&store, "r", name).reveals, "{name}");
    }
}

#[test]
fn a_change_below_a_path_ends_with_its_call_and_reveals_nothing() {
    let shell = |phase, at| Activity {
        kind: Kind::Shell,
        at,
        ..record("r", "c1", phase)
    };
    let mut store = fold(&[shell(Phase::Started, 0)]);
    store.show("r");

    for at in [1, 2] {
        store.changed_below("c1", &[PathBuf::from("/w/target")].into(), at);
    }
    store.apply(&shell(Phase::Succeeded, 5));

    let touch = touch_of(&store, "r", "/w/target");
    assert_eq!((touch.at, touch.ended_at(), touch.reveals), (1, 5, false));
}

/// The start of a call that deletes `list`, at 1.
fn starts_deleting(list: &[&str]) -> Activity {
    Activity {
        write_kind: Some(WriteKind::Deleted),
        paths: paths(list),
        ..started_write("r", "rm", "", 1)
    }
}

/// The record at 3 that says the call's started deletes happened.
fn deletes_happened() -> Activity {
    ended(&starts_deleting(&[]), 3)
}

#[test]
fn a_calls_started_deletes_badge_their_files_once_it_says_they_happened() {
    let start = starts_deleting(&["/w/a", "/w/b"]);
    let plain_end = Activity {
        kind: Kind::Shell,
        write_kind: None,
        ..deletes_happened()
    };

    let unproven = fold(&[start.clone(), plain_end.clone()]);
    assert!(family(&unproven).badges.is_empty());

    let proven = fold(&[start, plain_end, deletes_happened()]);
    for path in ["/w/a", "/w/b"] {
        assert_eq!(badge_of(&proven, path), (Badge::Deleted, 3), "{path}");
    }
}

#[test]
fn a_late_or_repeated_delete_folds_in_time_order() {
    let start = starts_deleting(&["/w/a", "/w/b"]);
    let other = Activity {
        call_id: "other".into(),
        ..starts_deleting(&["/w/c"])
    };
    // `a` is written again before the delete's end arrives.
    let records = [start, other, write("/w/a", 4), deletes_happened()];

    let mut store = fold(&records);
    let badges = family(&store).badges.clone();
    for record in &records {
        store.apply(record);
    }

    assert_eq!(badge_of(&store, "/w/a"), (Badge::Edited, 4));
    assert_eq!(badge_of(&store, "/w/b"), (Badge::Deleted, 3));
    assert_eq!(badges.len(), 2, "{badges:?}");
    assert_eq!(family(&store).badges, badges);
}

#[test]
fn a_moved_file_keeps_where_it_went_when_its_call_also_deletes() {
    let moved = Activity {
        paths: paths(&["/w/from", "/w/to"]),
        write_kind: Some(WriteKind::Moved),
        ..deletes_happened()
    };

    let store = fold(&[starts_deleting(&["/w/a"]), moved, deletes_happened()]);

    let from = &family(&store).badges[Path::new("/w/from")];
    assert_eq!(from.moved_to.as_deref(), Some(Path::new("/w/to")));
    assert_eq!(badge_of(&store, "/w/a"), (Badge::Deleted, 3));
}

#[test]
fn a_call_that_reads_and_searches_a_file_reveals_it_in_either_order() {
    // Past the files a search alone reveals.
    let mut named_paths = vec!["/w/b"; FOUND_REVEALED];
    named_paths.push("/w/a");
    let named = |kind| Activity {
        kind,
        paths: paths(&named_paths),
        ..record("r", "c1", Phase::Started)
    };
    for (kinds, reveals) in [
        (vec![Kind::Search], false),
        (vec![Kind::Read, Kind::Search], true),
        (vec![Kind::Search, Kind::Read], true),
    ] {
        let records: Vec<_> = kinds.iter().copied().map(named).collect();

        let store = fold(&records);

        assert_eq!(touch_of(&store, "r", "/w/a").reveals, reveals, "{kinds:?}");
    }
}

#[test]
fn a_path_first_named_by_an_end_record_is_lit_already_ended() {
    let store = fold(&[search(&["/w/a", "/w/b"], 3)]);

    for path in ["/w/a", "/w/b"] {
        let touch = touch_of(&store, "r", path);
        assert_eq!((touch.at, touch.badge, touch.ended_at()), (3, None, 3));
        assert!(!touch.is_running(3));
    }
}

#[test]
fn lost_events_end_every_running_touch() {
    let running = Activity {
        paths: paths(&["/w/a"]),
        at: 1,
        ..record("a", "c1", Phase::Started)
    };
    let finished = Activity {
        paths: paths(&["/w/c"]),
        at: 3,
        ..record("a", "c3", Phase::Started)
    };
    let claude = Activity {
        agent: Agent::ClaudeCode,
        paths: paths(&["/w/b"]),
        at: 2,
        ..record("b", "c2", Phase::Started)
    };
    let mut store = fold(&[
        running,
        finished.clone(),
        Activity {
            phase: Phase::Succeeded,
            at: 4,
            ..finished
        },
        claude,
    ]);

    store.events_lost(Agent::Opencode);

    assert_eq!(touch_of(&store, "a", "/w/a").ended_at(), 1);
    assert_eq!(touch_of(&store, "a", "/w/c").ended_at(), 4);
    assert!(touch_of(&store, "b", "/w/b").is_running(2));
    let cut_off = &store.family("a").expect("family a").feed[0];
    assert_eq!(cut_off.badge, Some(Badge::Read));

    store.apply(&Activity {
        phase: Phase::Succeeded,
        paths: Vec::new(),
        at: 6,
        ..record("a", "c1", Phase::Started)
    });

    assert_eq!(touch_of(&store, "a", "/w/a").ended_at(), 6);
}

/// Claude Code's, which sends no end record for a call that is refused or interrupted.
fn started_write(root: &str, call: &str, path: &str, at: u64) -> Activity {
    Activity {
        agent: Agent::ClaudeCode,
        kind: Kind::Write,
        paths: paths(&[path]),
        at,
        ..record(root, call, Phase::Started)
    }
}

#[test]
fn a_turn_starts_at_the_last_turn_end_before_the_newest_call() {
    let calls = |ats: &[u64]| ats.iter().map(|&at| read("/w/a", at)).collect::<Vec<_>>();
    for (case, ats, ends, start) in [
        ("no turn has ended", vec![1, 5], vec![], None),
        (
            "the agent is idle after its first turn",
            vec![1],
            vec![5],
            None,
        ),
        ("a second turn runs", vec![1, 9], vec![5], Some(5)),
        (
            "the agent is idle after its second",
            vec![1, 9],
            vec![5, 12],
            Some(5),
        ),
        (
            "a turn ended with no call",
            vec![1, 9],
            vec![5, 12, 15],
            Some(5),
        ),
        (
            "a call of the ending turn shares its time",
            vec![1, 5],
            vec![5],
            None,
        ),
        ("ends arrive out of order", vec![1, 9], vec![7, 3], Some(7)),
    ] {
        let mut store = fold(&calls(&ats));
        for end in ends {
            store.turn_ended("r", end);
        }

        assert_eq!(family(&store).turn_start(), start, "{case}");
    }
}

#[test]
fn a_call_after_a_turn_end_starts_the_next_turn() {
    let mut store = fold(&[read("/w/a", 1)]);
    store.turn_ended("r", 5);
    assert_eq!(family(&store).last_turn_end(), Some(5));

    store.apply(&read("/w/b", 9));

    assert_eq!(family(&store).turn_start(), Some(5));
}

/// `activity`, made by a subagent in a session of its own.
fn in_subagent(activity: Activity) -> Activity {
    Activity {
        session_id: "child".into(),
        parent_session_id: Some(activity.root_session_id.clone()),
        ..activity
    }
}

#[test]
fn a_subagent_working_past_its_roots_turn_starts_no_turn() {
    let mut store = fold(&[read("/w/a", 1), read("/w/b", 7)]);
    store.turn_ended("r", 5);
    store.turn_ended("r", 9);

    store.apply(&in_subagent(write("/w/c", 12)));
    assert_eq!(family(&store).turn_start(), Some(5));

    store.apply(&read("/w/d", 15));
    assert_eq!(family(&store).turn_start(), Some(9));
}

#[test]
fn a_feed_of_only_subagents_calls_takes_its_turn_from_the_newest() {
    let mut store = fold(&[in_subagent(read("/w/a", 1)), in_subagent(read("/w/b", 7))]);

    store.turn_ended("r", 5);

    assert_eq!(family(&store).turn_start(), Some(5));
}

#[test]
fn an_opencode_turn_end_leaves_a_background_subagents_call_running() {
    let started = in_subagent(Activity {
        agent: Agent::Opencode,
        ..started_write("r", "c1", "/w/a", 1)
    });
    let mut store = fold(&[started]);

    store.turn_ended("r", 5);

    let touch = touch_of(&store, "r", "/w/a");
    assert!(touch.is_running(5));
    assert_eq!(touch.badge, Some(Badge::Edited));
    assert_eq!(outcomes(&store, "r"), [Outcome::InProgress]);
}

#[test]
fn a_turn_end_ends_the_calls_still_running() {
    let mut store = fold(&[started_write("r", "c1", "/w/a", 1)]);

    store.turn_ended("r", 5);

    let touch = touch_of(&store, "r", "/w/a");
    assert_eq!(touch.ended_at(), 5);
    assert!(!touch.is_running(5));
    assert_eq!(touch.badge, None);
    assert_eq!(outcomes(&store, "r"), [Outcome::Unknown]);
    assert_eq!(family(&store).feed[0].badge, None);
}

#[test]
fn a_start_folded_after_its_turn_end_is_over() {
    let mut store = fold(&[started_write("r", "c0", "/w/b", 0)]);
    store.turn_ended("r", 5);

    store.apply(&started_write("r", "c1", "/w/a", 1));

    let touch = touch_of(&store, "r", "/w/a");
    assert_eq!(outcomes(&store, "r")[1], Outcome::Unknown);
    assert_eq!(family(&store).feed[1].badge, None);
    assert_eq!((touch.ended_at(), touch.badge), (5, None));
}

#[test]
fn a_start_folded_after_an_opencode_turn_end_keeps_running() {
    let started = |call, path, at| Activity {
        agent: Agent::Opencode,
        ..started_write("r", call, path, at)
    };
    let mut store = fold(&[started("c0", "/w/b", 0)]);
    store.turn_ended("r", 5);

    store.apply(&started("c1", "/w/a", 1));

    let touch = touch_of(&store, "r", "/w/a");
    assert!(touch.is_running(5));
    assert_eq!(touch.badge, Some(Badge::Edited));
    assert_eq!(outcomes(&store, "r")[1], Outcome::InProgress);
}

#[test]
fn a_later_start_folded_after_a_turn_end_keeps_running() {
    let mut store = fold(&[started_write("r", "c0", "/w/b", 0)]);
    store.turn_ended("r", 5);

    store.apply(&started_write("r", "c1", "/w/a", 9));

    let touch = touch_of(&store, "r", "/w/a");
    assert!(touch.is_running(9));
    assert_eq!(touch.badge, Some(Badge::Edited));
    assert_eq!(outcomes(&store, "r")[1], Outcome::InProgress);
}

#[test]
fn an_end_after_a_start_folded_past_its_turn_end_still_counts() {
    let started = started_write("r", "c1", "/w/a", 1);
    let mut store = fold(&[started_write("r", "c0", "/w/b", 0)]);
    store.turn_ended("r", 5);
    store.apply(&started);
    assert_eq!(outcomes(&store, "r")[1], Outcome::Unknown);

    store.apply(&ended(&started, 3));

    assert_eq!(outcomes(&store, "r")[1], Outcome::Succeeded);
    assert_eq!(family(&store).feed[1].badge, Some(Badge::Edited));
    assert_eq!(touch_of(&store, "r", "/w/a").badge, Some(Badge::Edited));
    assert_eq!(badge_of(&store, "/w/a"), (Badge::Edited, 3));
}

#[test]
fn a_turn_end_leaves_calls_started_after_it() {
    let mut store = fold(&[started_write("r", "c1", "/w/a", 9)]);

    store.turn_ended("r", 5);

    assert!(touch_of(&store, "r", "/w/a").is_running(9));
    assert_eq!(outcomes(&store, "r"), [Outcome::InProgress]);
}

#[test]
fn a_turn_end_keeps_an_ended_calls_end_and_outcome() {
    let started = started_write("r", "c1", "/w/a", 1);
    let mut store = fold(&[
        started.clone(),
        Activity {
            phase: Phase::Succeeded,
            at: 3,
            ..started
        },
    ]);
    let before = touch_of(&store, "r", "/w/a").clone();

    store.turn_ended("r", 5);

    assert_eq!(touch_of(&store, "r", "/w/a"), &before);
    assert!(before.badge.is_some());
    assert_eq!(outcomes(&store, "r"), [Outcome::Succeeded]);
}

#[test]
fn a_late_end_record_still_wins_over_a_turn_end() {
    let started = started_write("r", "c1", "/w/a", 1);
    let mut store = fold(std::slice::from_ref(&started));
    store.turn_ended("r", 5);

    store.apply(&Activity {
        phase: Phase::Succeeded,
        at: 3,
        ..started
    });

    let touch = touch_of(&store, "r", "/w/a");
    assert_eq!(outcomes(&store, "r"), [Outcome::Succeeded]);
    assert!(touch.badge.is_some());
    assert!(!touch.is_running(5));
    assert_eq!(family(&store).feed[0].badge, Some(Badge::Edited));
}

#[test]
fn a_turn_end_leaves_other_families_alone() {
    let mut store = fold(&[
        started_write("r", "c1", "/w/a", 1),
        started_write("o", "c2", "/w/b", 1),
    ]);

    store.turn_ended("r", 5);

    assert!(touch_of(&store, "o", "/w/b").is_running(5));
    assert_eq!(outcomes(&store, "o"), [Outcome::InProgress]);
}

#[test]
fn a_turn_end_keeps_a_capped_touchs_end() {
    let mut store = fold(&[started_write("r", "c1", "/w/a", 1)]);

    store.turn_ended("r", 10 + cap_ms());

    assert_eq!(touch_of(&store, "r", "/w/a").ended_at(), 1 + cap_ms());
}

#[test]
fn folding_a_turn_end_twice_changes_nothing() {
    let mut store = fold(&[started_write("r", "c1", "/w/a", 1)]);
    store.turn_ended("r", 5);
    let (touches, feed) = (family(&store).touches.clone(), family(&store).feed.clone());

    store.turn_ended("r", 5);

    assert_eq!(family(&store).touches, touches);
    assert_eq!(family(&store).feed, feed);
}

#[test]
fn refolding_a_turn_end_and_its_call_changes_nothing() {
    let started = started_write("r", "c1", "/w/a", 1);
    let mut store = fold(std::slice::from_ref(&started));
    store.turn_ended("r", 5);
    let touches = family(&store).touches.clone();
    let feed = family(&store).feed.clone();

    store.apply(&started);
    store.turn_ended("r", 5);

    assert_eq!(family(&store).touches, touches);
    assert_eq!(family(&store).feed, feed);
}

#[test]
fn a_started_record_after_its_calls_end_adds_no_badge() {
    let started = started_write("r", "c1", "/w/a", 1);

    let store = fold(&[
        Activity {
            phase: Phase::Failed,
            at: 3,
            ..started.clone()
        },
        started,
    ]);

    assert_eq!(touch_of(&store, "r", "/w/a").badge, None);
}

#[test]
fn a_session_switch_ends_the_left_familys_running_touches() {
    let mut store = Store::default();
    store.show("a");
    store.apply(&Activity {
        paths: paths(&["/w/a"]),
        at: 1,
        ..record("a", "c1", Phase::Started)
    });
    store.apply(&Activity {
        paths: paths(&["/w/b"]),
        at: 2,
        ..record("b", "c2", Phase::Started)
    });

    store.show("b");

    assert_eq!(touch_of(&store, "a", "/w/a").ended_at(), 1);
    assert!(touch_of(&store, "b", "/w/b").is_running(2));
}

#[test]
fn a_touch_with_no_end_reads_ended_once_run_cap_passes() {
    assert_eq!(RUN_CAP, Duration::from_secs(120));
    let store = fold(&[Activity {
        paths: paths(&["/w/a"]),
        at: 1_000,
        ..record("r", "c1", Phase::Started)
    }]);
    let touch = touch_of(&store, "r", "/w/a");

    assert_eq!(touch.ended_at(), 1_000 + cap_ms());
    assert!(touch.is_running(1_000 + cap_ms() - 1));
    assert!(!touch.is_running(1_000 + cap_ms()));
}

#[test]
fn replayed_history_never_reads_as_running() {
    let stuck = Activity {
        paths: paths(&["/w/a"]),
        at: 1,
        ..record("r", "c1", Phase::Started)
    };
    let finished = Activity {
        paths: paths(&["/w/b"]),
        at: 2,
        ..record("r", "c2", Phase::Started)
    };
    let store = fold(&[
        stuck,
        finished.clone(),
        Activity {
            phase: Phase::Succeeded,
            at: 3,
            ..finished
        },
    ]);
    let now = 1 + cap_ms();

    assert!(!touch_of(&store, "r", "/w/a").is_running(now));
    assert_eq!(touch_of(&store, "r", "/w/b").ended_at(), 3);
    assert!(!touch_of(&store, "r", "/w/b").is_running(now));
}

#[test]
fn a_touch_carries_the_badge_its_call_leaves() {
    let started_write = Activity {
        kind: Kind::Write,
        paths: paths(&["/w/new"]),
        at: 1,
        ..record("r", "new", Phase::Started)
    };
    let mut store = fold(&[
        read("/w/read", 1),
        write("/w/edit", 1),
        written(WriteKind::Created, &["/w/created"], 1),
        written(WriteKind::Deleted, &["/w/deleted"], 1),
        written(WriteKind::Moved, &["/w/from", "/w/to"], 1),
        commit(&["/w/committed"], 1),
        search(&["/w/found"], 1),
        git(&["/w/git"], 1),
        Activity {
            kind: Kind::Shell,
            paths: paths(&["/w/shell"]),
            at: 1,
            ..record("r", "sh", Phase::Succeeded)
        },
        started_write.clone(),
    ]);
    for (call, end) in [("denied", Phase::Denied), ("failed", Phase::Failed)] {
        let started = Activity {
            kind: Kind::Write,
            paths: vec![PathBuf::from(format!("/w/{call}"))],
            at: 1,
            ..record("r", call, Phase::Started)
        };
        store.apply(&started);
        store.apply(&Activity {
            phase: end,
            at: 2,
            ..started
        });
    }
    assert_eq!(touch_of(&store, "r", "/w/new").badge, Some(Badge::Edited));

    store.apply(&Activity {
        phase: Phase::Succeeded,
        write_kind: Some(WriteKind::Created),
        at: 2,
        ..started_write
    });

    let fam = family(&store);
    let touch_badges: BTreeMap<&Path, Option<Badge>> = fam
        .touches
        .keys()
        .map(|path| {
            (
                path.as_path(),
                touch_of(&store, "r", path.to_str().unwrap()).badge,
            )
        })
        .collect();
    let file_badges: BTreeMap<&Path, Option<Badge>> = fam
        .touches
        .keys()
        .map(|path| (path.as_path(), fam.badges.get(path).map(|file| file.badge)))
        .collect();
    assert_eq!(touch_badges, file_badges);
    assert_eq!(
        touch_badges,
        BTreeMap::from([
            (Path::new("/w/committed"), Some(Badge::Committed)),
            (Path::new("/w/created"), Some(Badge::Created)),
            (Path::new("/w/deleted"), Some(Badge::Deleted)),
            (Path::new("/w/denied"), None),
            (Path::new("/w/edit"), Some(Badge::Edited)),
            (Path::new("/w/failed"), None),
            (Path::new("/w/found"), None),
            (Path::new("/w/from"), Some(Badge::Deleted)),
            (Path::new("/w/git"), None),
            (Path::new("/w/new"), Some(Badge::Created)),
            (Path::new("/w/read"), Some(Badge::Read)),
            (Path::new("/w/shell"), None),
            (Path::new("/w/to"), Some(Badge::Created)),
        ])
    );
}

#[test]
fn a_rows_newest_touch_is_its_latest_started_call() {
    let first = Activity {
        paths: paths(&["/w/a"]),
        at: 1,
        ..record("r", "c1", Phase::Started)
    };
    let second = Activity {
        kind: Kind::Write,
        paths: paths(&["/w/a"]),
        at: 2,
        ..record("r", "c2", Phase::Started)
    };
    let mut store = fold(&[first.clone(), second]);

    store.apply(&Activity {
        phase: Phase::Succeeded,
        paths: Vec::new(),
        at: 3,
        ..first
    });
    store.apply(&Activity {
        paths: paths(&["/w/a"]),
        at: 0,
        ..record("r", "c0", Phase::Started)
    });

    assert_eq!(family(&store).touches.len(), 1);
    let touch = touch_of(&store, "r", "/w/a");
    assert_eq!(
        (touch.call_id.as_str(), touch.at, touch.ended_at()),
        ("c2", 2, 2 + cap_ms())
    );
}

#[test]
fn another_calls_end_adds_its_touch_beside_a_running_one() {
    let edit = Activity {
        kind: Kind::Write,
        paths: paths(&["/w/a"]),
        at: 2,
        ..record("r", "edit", Phase::Started)
    };
    let mut store = fold(&[
        Activity {
            kind: Kind::Search,
            paths: paths(&["/w"]),
            at: 1,
            ..record("r", "grep", Phase::Started)
        },
        edit.clone(),
        Activity {
            kind: Kind::Search,
            paths: paths(&["/w/a"]),
            at: 3,
            ..record("r", "grep", Phase::Succeeded)
        },
    ]);

    let edit_touch = |store: &Store| {
        row(store, "/w/a")
            .iter()
            .find(|touch| touch.call_id == "edit")
            .expect("edit's touch")
            .clone()
    };
    let calls: Vec<(&str, u64)> = row(&store, "/w/a")
        .iter()
        .map(|touch| (touch.call_id.as_str(), touch.ended_at()))
        .collect();
    assert_eq!(calls, [("edit", 2 + cap_ms()), ("grep", 3)]);
    assert!(edit_touch(&store).is_running(3));

    store.apply(&Activity {
        phase: Phase::Succeeded,
        at: 10,
        ..edit
    });

    let touch = edit_touch(&store);
    assert_eq!((touch.at, touch.ended_at()), (2, 10));
}

fn started_on_a(call: &str, at: u64) -> Activity {
    Activity {
        paths: paths(&["/w/a"]),
        at,
        ..record("r", call, Phase::Started)
    }
}

fn ended(started: &Activity, at: u64) -> Activity {
    Activity {
        phase: Phase::Succeeded,
        at,
        ..started.clone()
    }
}

fn row<'a>(store: &'a Store, path: &str) -> &'a Vec<Touch> {
    family(store)
        .touches
        .get(Path::new(path))
        .unwrap_or_else(|| panic!("no row {path}"))
}

fn overlap() -> Vec<Activity> {
    let (c1, c2) = (started_on_a("c1", 1), started_on_a("c2", 2));
    vec![c1.clone(), c2.clone(), ended(&c2, 3), ended(&c1, 5)]
}

fn drop_sequence() -> Vec<Activity> {
    let c1 = started_on_a("c1", 1);
    vec![c1.clone(), ended(&c1, 2), started_on_a("c2", 3)]
}

#[test]
fn overlapping_calls_keep_a_row_running_until_the_last_ends() {
    let records = overlap();
    let store = fold(&records[..3]);
    assert!(row(&store, "/w/a").iter().any(|touch| touch.is_running(4)));

    let store = fold(&records);
    let latest = row(&store, "/w/a").iter().map(Touch::ended_at).max();
    assert_eq!(latest, Some(5));
}

fn calls_on_a(store: &Store) -> Vec<&str> {
    let row = row(store, "/w/a").iter();
    row.map(|touch| touch.call_id.as_str()).collect()
}

#[test]
fn a_touch_outlives_the_calls_that_start_while_it_can_still_be_lit() {
    let lit_for = u64::try_from(LIT_FOR.as_millis()).unwrap();
    let c1 = started_on_a("c1", 1);

    for (starts, expected) in [
        (3, &["c1", "c2"][..]),
        (2 + lit_for, &["c1", "c2"]),
        (3 + lit_for, &["c2"]),
    ] {
        let store = fold(&[c1.clone(), ended(&c1, 2), started_on_a("c2", starts)]);
        assert_eq!(calls_on_a(&store), expected, "c2 starts at {starts}");
    }
}

#[test]
fn a_row_holds_the_last_of_many_quick_calls() {
    let names: Vec<String> = (10..40).map(|call| format!("c{call}")).collect();
    let mut records = Vec::new();
    for (name, at) in names.iter().zip(1..) {
        let start = started_on_a(name, at);
        records.extend([start.clone(), ended(&start, at)]);
    }

    let store = fold(&records);

    let last = &names[names.len() - ENDED_TOUCHES..];
    assert_eq!(calls_on_a(&store), last);
}

#[test]
fn a_replayed_record_changes_no_touch() {
    let c1 = started_on_a("c1", 1);
    let same_ms_handoff = vec![c1.clone(), ended(&c1, 2), started_on_a("c2", 2)];
    let many: Vec<_> = (0..20)
        .map(|call| started_on_a(&format!("m{call}"), 1))
        .flat_map(|start| [start.clone(), ended(&start, 2)])
        .collect();
    for records in [overlap(), drop_sequence(), same_ms_handoff, many] {
        let mut store = fold(&records);
        let folded = row(&store, "/w/a").clone();

        for activity in &records {
            store.apply(activity);
            assert_eq!(*row(&store, "/w/a"), folded, "replaying {activity:?}");
        }
    }
}

#[test]
fn an_end_folded_before_its_start_keeps_the_start_and_the_end_badge() {
    let started = Activity {
        kind: Kind::Write,
        paths: paths(&["/w/a"]),
        at: 1,
        ..record("r", "c1", Phase::Started)
    };
    let store = fold(&[
        Activity {
            phase: Phase::Succeeded,
            write_kind: Some(WriteKind::Created),
            at: 2,
            ..started.clone()
        },
        started,
    ]);

    let touch = touch_of(&store, "r", "/w/a");
    assert_eq!((touch.at, touch.badge), (1, Some(Badge::Created)));
}

#[test]
fn the_feed_stays_bounded_over_a_long_session() {
    let mut store = Store::default();
    for i in 0..50_000 {
        let started = Activity {
            paths: vec![PathBuf::from(format!("/w/f{}", i % 50))],
            ..record("r", &format!("c{i}"), Phase::Started)
        };
        store.apply(&started);
        store.apply(&Activity {
            phase: Phase::Succeeded,
            ..started
        });
    }
    let fam = family(&store);
    assert_eq!(fam.feed.len(), FEED_LINES);
    assert_eq!(fam.feed.back().expect("line").call_id, "c49999");
    assert_eq!(fam.badges.len(), 50);
    assert_eq!(fam.touches.len(), 50);
    assert!(fam.touches.values().all(|row| row.len() == ENDED_TOUCHES));

    for i in 0..10_000 {
        store.apply(&record("r", &format!("u{i}"), Phase::Started));
    }
    let fam = family(&store);
    assert_eq!(fam.feed.len(), FEED_LINES);
    assert!(
        fam.feed
            .iter()
            .all(|line| line.outcome == Outcome::InProgress)
    );
    assert_eq!(fam.feed.front().expect("line").call_id, "u9500");
}

#[test]
fn folding_history_again_changes_nothing() {
    let read_b = Activity {
        paths: paths(&["/w/b"]),
        at: 25,
        ..record("r", "rb", Phase::Started)
    };
    let write_c = started_write("r", "wc", "/w/c", 26);
    let step_on_e = |write_kind| Activity {
        call_id: "steps".into(),
        ..written(write_kind, &["/w/e"], 28)
    };
    let history = [
        write("/w/a", 5),
        commit(&["/w/a"], 10),
        push(20),
        read_b.clone(),
        Activity {
            phase: Phase::Succeeded,
            at: 26,
            ..read_b
        },
        write_c.clone(),
        Activity {
            phase: Phase::Failed,
            at: 27,
            ..write_c
        },
        step_on_e(WriteKind::Deleted),
        step_on_e(WriteKind::Created),
        step_on_e(WriteKind::Deleted),
        Activity {
            paths: paths(&["/w/d"]),
            at: 30,
            ..record("r", "rd", Phase::Started)
        },
    ];
    let mut store = fold(&history);
    let fam = family(&store);
    let (badges, touches, feed) = (fam.badges.clone(), fam.touches.clone(), fam.feed.clone());

    for activity in &history {
        store.apply(activity);
    }

    let fam = family(&store);
    assert_eq!(fam.badges, badges);
    assert_eq!(fam.touches, touches);
    assert_eq!(fam.feed, feed);
}

fn outcomes(store: &Store, root: &str) -> Vec<Outcome> {
    store
        .family(root)
        .expect("family")
        .feed
        .iter()
        .map(|line| line.outcome.clone())
        .collect()
}

fn badged(store: &Store, root: &str) -> Vec<PathBuf> {
    store
        .family(root)
        .expect("family")
        .badges
        .keys()
        .cloned()
        .collect()
}

fn read_in(root: &str, call: &str, path: &str) -> Activity {
    Activity {
        paths: paths(&[path]),
        ..record(root, call, Phase::Succeeded)
    }
}

#[test]
fn lost_events_end_their_agents_calls_in_progress() {
    let opencode_call = record("a", "c1", Phase::Started);
    let claude_call = Activity {
        agent: Agent::ClaudeCode,
        ..record("b", "c2", Phase::Started)
    };
    let mut store = fold(&[opencode_call.clone(), claude_call]);

    store.events_lost(Agent::Opencode);
    assert_eq!(outcomes(&store, "a"), [Outcome::Unknown]);
    assert_eq!(outcomes(&store, "b"), [Outcome::InProgress]);

    store.apply(&opencode_call);
    assert_eq!(outcomes(&store, "a"), [Outcome::Unknown]);

    store.apply(&Activity {
        phase: Phase::Succeeded,
        at: 30,
        ..opencode_call
    });
    assert_eq!(outcomes(&store, "a"), [Outcome::Succeeded]);
}

#[test]
fn switching_families_ends_calls_in_progress_and_keeps_each_familys_badges() {
    let mut store = Store::default();
    store.show("a");
    store.apply(&read_in("a", "c1", "/w/a"));
    store.apply(&record("a", "c2", Phase::Started));

    store.show("b");
    assert_eq!(
        outcomes(&store, "a"),
        [Outcome::Succeeded, Outcome::Unknown]
    );
    store.apply(&read_in("b", "c3", "/w/b"));

    store.show("a");
    let shown: Vec<_> = store.shown().expect("shown").badges.keys().collect();
    assert_eq!(shown, [&PathBuf::from("/w/a")]);
    assert_eq!(badged(&store, "b"), [PathBuf::from("/w/b")]);

    store.apply(&record("a", "c4", Phase::Started));
    store.show("a");
    assert_eq!(
        outcomes(&store, "a"),
        [Outcome::Succeeded, Outcome::Unknown, Outcome::InProgress]
    );
    assert_eq!(badged(&store, "a"), [PathBuf::from("/w/a")]);
}

#[test]
fn using_a_family_again_keeps_it_from_eviction() {
    let full_store = || {
        let mut store = Store::default();
        for i in 1..=FAMILIES {
            store.apply(&read_in(&format!("root-{i}"), "c", "/w/a"));
        }
        store
    };

    let mut reapplied = full_store();
    reapplied.apply(&read_in("root-1", "c2", "/w/b"));
    reapplied.apply(&read_in("root-21", "c", "/w/a"));
    assert!(reapplied.family("root-1").is_some());
    assert!(reapplied.family("root-2").is_none());

    let mut reshown = full_store();
    reshown.show("root-1");
    reshown.show("root-2");
    reshown.apply(&read_in("root-21", "c", "/w/a"));
    assert!(reshown.family("root-1").is_some());
    assert!(reshown.family("root-3").is_none());
}

#[test]
fn the_store_keeps_the_most_recently_used_families() {
    let mut store = Store::default();
    store.show("root-0");
    store.apply(&read_in("root-0", "c", "/w/a"));
    for i in 1..=100 {
        store.apply(&read_in(&format!("root-{i}"), "c", "/w/a"));
    }

    assert!(store.family("root-0").is_some());
    for i in 1..=100 {
        let held = store.family(&format!("root-{i}")).is_some();
        assert_eq!(held, i >= 82, "root-{i}");
    }
    let count = (0..=100)
        .filter(|i| store.family(&format!("root-{i}")).is_some())
        .count();
    assert_eq!(count, FAMILIES);
}

fn commit_and_push_call(at: u64) -> [Activity; 3] {
    let base = Activity {
        kind: Kind::Git,
        commands: vec!["git commit -m x && git push".into()],
        at,
        ..record("r", "cp", Phase::Succeeded)
    };
    [
        base.clone(),
        Activity {
            git_action: Some(GitAction::Commit),
            paths: paths(&["/w/a"]),
            ..base.clone()
        },
        Activity {
            git_action: Some(GitAction::Push),
            ..base
        },
    ]
}

#[test]
fn a_shell_call_that_commits_and_pushes_keeps_both_git_actions() {
    let store = fold(&commit_and_push_call(10));

    let feed = &family(&store).feed;
    assert_eq!(feed.len(), 1);
    assert_eq!(feed[0].git_actions, [GitAction::Commit, GitAction::Push]);
}

#[test]
fn a_write_line_keeps_its_first_write_kind() {
    let started = Activity {
        kind: Kind::Write,
        ..record("r", "w", Phase::Started)
    };
    let store = fold(&[
        started.clone(),
        Activity {
            write_kind: Some(WriteKind::Created),
            phase: Phase::Succeeded,
            ..started.clone()
        },
        Activity {
            write_kind: Some(WriteKind::Modified),
            phase: Phase::Succeeded,
            ..started
        },
    ]);

    assert_eq!(family(&store).feed[0].write_kind, Some(WriteKind::Created));
}

#[test]
fn a_subagent_line_names_its_subagent() {
    let store = fold(&[
        Activity {
            agent_id: Some("agent_1".into()),
            agent_type: Some("explore".into()),
            ..record("r", "by-agent", Phase::Started)
        },
        Activity {
            session_id: "child".into(),
            ..record("r", "by-child", Phase::Started)
        },
        record("r", "by-root", Phase::Started),
    ]);

    let feed = &family(&store).feed;
    assert_eq!(feed[0].subagent.as_deref(), Some("agent_1"));
    assert_eq!(feed[0].agent_type.as_deref(), Some("explore"));
    assert_eq!(feed[1].subagent.as_deref(), Some("child"));
    assert_eq!(feed[2].subagent, None);
}

#[test]
fn a_call_reported_while_it_is_written_takes_its_agents_type_from_a_later_record() {
    let started = Activity {
        agent_id: Some("a1".into()),
        ..record("r", "call_1", Phase::Started)
    };
    let typed = Activity {
        agent_type: Some("explore".into()),
        ..started.clone()
    };

    let store = fold(&[started, typed]);

    assert_eq!(
        family(&store).feed[0].agent_type.as_deref(),
        Some("explore")
    );
}

#[test]
fn refolding_a_call_changes_none_of_its_feed_fields() {
    let call = commit_and_push_call(10);
    let once = fold(&call);
    let twice = fold(&[call.clone(), call].concat());

    assert_eq!(family(&twice).feed, family(&once).feed);
}

#[test]
fn a_line_keeps_its_calls_earliest_start_and_latest_time() {
    let started = started_write("r", "c1", "/w/a", 10);
    let succeeded = ended(&started, 30);
    let cases = [
        (vec![started.clone(), succeeded.clone()], (10, 30)),
        (vec![succeeded.clone(), started], (10, 30)),
        (vec![succeeded], (30, 30)),
    ];

    for (records, expected) in cases {
        let store = fold(&records);
        let line = &family(&store).feed[0];
        assert_eq!((line.started_at, line.at), expected, "{records:#?}");
    }
}

#[test]
fn a_commits_line_keeps_the_first_sha_it_printed() {
    let started = Activity {
        kind: Kind::Git,
        ..record("r", "c1", Phase::Started)
    };
    let committed = |sha: &str| Activity {
        git_action: Some(GitAction::Commit),
        commit: Some(sha.into()),
        ..ended(&started, 2)
    };
    let pushed = Activity {
        git_action: Some(GitAction::Push),
        ..ended(&started, 2)
    };

    let store = fold(&[
        started.clone(),
        committed("abc1234"),
        pushed,
        committed("def5678"),
    ]);

    let feed = &family(&store).feed;
    assert_eq!(feed.len(), 1);
    assert_eq!(feed[0].commit.as_deref(), Some("abc1234"));
}

#[test]
fn a_line_carries_the_badge_its_call_leaves_on_a_file() {
    let started = started_write("r", "c1", "/w/a", 1);
    let end = |phase| Activity {
        phase,
        ..ended(&started, 2)
    };
    let created = Activity {
        write_kind: Some(WriteKind::Created),
        ..ended(&started, 2)
    };
    let deleted = Activity {
        write_kind: Some(WriteKind::Deleted),
        ..ended(&started, 2)
    };
    let committed = Activity {
        git_action: Some(GitAction::Commit),
        ..ended(&started, 2)
    };
    let shell = succeeded(Kind::Shell, &["/w/a"], 1);
    let cases = [
        (vec![read("/w/a", 1)], Some(Badge::Read)),
        (vec![write("/w/a", 1)], Some(Badge::Edited)),
        (
            vec![written(WriteKind::Deleted, &["/w/a"], 1)],
            Some(Badge::Deleted),
        ),
        (vec![started.clone(), created.clone()], Some(Badge::Created)),
        (vec![created.clone(), started.clone()], Some(Badge::Created)),
        (vec![deleted.clone(), started.clone()], Some(Badge::Deleted)),
        (
            vec![deleted.clone(), created.clone(), deleted],
            Some(Badge::Deleted),
        ),
        (vec![created, committed], Some(Badge::Committed)),
        (commit_and_push_call(1).to_vec(), Some(Badge::Pushed)),
        (vec![started.clone(), end(Phase::Failed)], None),
        (vec![started.clone(), end(Phase::Denied)], None),
        (vec![end(Phase::Failed), started.clone()], None),
        (vec![search(&["/w/a"], 1)], None),
        (vec![git(&["/w/a"], 1)], None),
        (vec![shell], None),
        (vec![push(1)], None),
    ];

    for (records, expected) in cases {
        let store = fold(&records);
        let fam = family(&store);
        let file_badge = fam.badges.get(Path::new("/w/a")).map(|file| file.badge);
        assert_eq!(fam.feed.len(), 1);
        assert_eq!(
            (fam.feed[0].badge, file_badge),
            (expected, expected),
            "{records:#?}"
        );
    }
}

#[test]
fn a_line_keeps_its_own_calls_badge() {
    let patched = |write_kind, path| Activity {
        call_id: "patch".into(),
        ..written(write_kind, &[path], 5)
    };
    let store = fold(&[
        write("/w/a", 1),
        read("/w/a", 2),
        written(WriteKind::Moved, &["/w/a", "/w/b"], 3),
        started_write("r", "running", "/w/c", 4),
        patched(WriteKind::Modified, "/w/d"),
        patched(WriteKind::Deleted, "/w/e"),
    ]);

    let badges: Vec<Option<Badge>> = family(&store).feed.iter().map(|line| line.badge).collect();
    assert_eq!(
        badges,
        [
            Some(Badge::Edited),
            Some(Badge::Read),
            Some(Badge::Created),
            Some(Badge::Edited),
            Some(Badge::Deleted),
        ]
    );
}

#[test]
fn a_moved_files_old_row_says_where_it_went_until_another_call_touches_it() {
    let moved = written(WriteKind::Moved, &["/w/from", "/w/to"], 1);
    let went_to = |store: &Store, path| touch_of(store, "r", path).moved_to.clone();

    let mut store = fold(&[moved]);

    assert_eq!(went_to(&store, "/w/from"), Some("/w/to".into()));
    assert_eq!(went_to(&store, "/w/to"), None);

    store.apply(&written(WriteKind::Created, &["/w/from"], 2));
    assert_eq!(went_to(&store, "/w/from"), None);
}

#[test]
fn a_moved_files_badge_says_where_it_went_until_a_call_badges_its_old_path() {
    let went_to = |store: &Store, path: &str| {
        let file = &family(store).badges[Path::new(path)];
        (file.badge, file.moved_to.clone())
    };
    let failed_read = Activity {
        phase: Phase::Failed,
        ..read("/w/from", 2)
    };

    let mut store = fold(&[
        written(WriteKind::Moved, &["/w/from", "/w/to"], 1),
        failed_read,
    ]);

    let moved = (Badge::Deleted, Some("/w/to".into()));
    assert_eq!(went_to(&store, "/w/from"), moved);
    assert_eq!(went_to(&store, "/w/to"), (Badge::Created, None));

    store.apply(&written(WriteKind::Deleted, &["/w/from"], 3));
    assert_eq!(went_to(&store, "/w/from"), (Badge::Deleted, None));
}

#[test]
fn a_file_written_where_its_call_moved_one_away_has_not_moved() {
    let patched = |write_kind, list| Activity {
        call_id: "patch".into(),
        ..written(write_kind, list, 1)
    };
    let store = fold(&[
        patched(WriteKind::Moved, &["/w/a", "/w/b"]),
        patched(WriteKind::Created, &["/w/a"]),
    ]);

    let touch = touch_of(&store, "r", "/w/a");
    assert_eq!(
        (touch.badge, touch.moved_to.as_deref()),
        (Some(Badge::Created), None)
    );
}

#[test]
fn a_late_record_never_moves_its_line() {
    let [c1, c2, c3] = [("c1", 1), ("c2", 2), ("c3", 3)].map(|(call, at)| started_on_a(call, at));
    let late_commit = Activity {
        git_action: Some(GitAction::Commit),
        commit: Some("abc1234".into()),
        ..ended(&c1, 9)
    };

    let store = fold(&[
        c1,
        c2.clone(),
        c3.clone(),
        ended(&c3, 4),
        ended(&c2, 5),
        late_commit,
    ]);

    let lines: Vec<(&str, u64)> = family(&store)
        .feed
        .iter()
        .map(|line| (line.call_id.as_str(), line.started_at))
        .collect();
    assert_eq!(lines, [("c1", 1), ("c2", 2), ("c3", 3)]);
}

#[test]
fn dropping_a_line_past_the_window_marks_the_family_truncated() {
    let calls: Vec<Activity> = (0..=FEED_LINES as u64)
        .map(|i| started_on_a(&format!("c{i}"), i))
        .collect();
    let (last, held) = calls.split_last().expect("501 calls");

    let mut store = fold(held);
    store.apply(&ended(&held[0], 600));
    assert_eq!(family(&store).feed.len(), FEED_LINES);
    assert!(!family(&store).truncated);

    store.apply(last);
    let fam = family(&store);
    assert_eq!(fam.feed.len(), FEED_LINES);
    assert_eq!(fam.feed.front().expect("line").call_id, "c1");
    assert!(fam.truncated);
}

#[test]
fn a_truncated_family_says_so() {
    let mut store = Store::default();
    store.mark_truncated("r");
    assert!(store.family("r").is_none());

    store.apply(&read("/w/a", 1));
    assert!(!family(&store).truncated);
    store.mark_truncated("r");
    assert!(family(&store).truncated);
}

#[test]
fn a_late_older_edit_still_marks_the_file_edited() {
    let store = fold(&[
        read("/w/a.rs", 40),
        written(WriteKind::Modified, &["/w/a.rs"], 30),
    ]);

    assert_eq!(badge_of(&store, "/w/a.rs"), (Badge::Edited, 40));
}

#[test]
fn a_refold_keeps_the_badges_of_records_past_the_window() {
    let mut records = vec![written(WriteKind::Created, &["/w/b"], 1)];
    let reads = (0..MARKS as u64).map(|i| read(&format!("/w/r{i}"), i + 2));
    records.extend(reads);
    let last = MARKS as u64 + 10;
    records.push(read("/w/z", last));
    records.push(written(WriteKind::Modified, &["/w/z"], last - 1));

    let store = fold(&records);

    assert_eq!(badge_of(&store, "/w/b"), (Badge::Created, 1));
    assert_eq!(badge_of(&store, "/w/z"), (Badge::Edited, last));
}

#[test]
fn a_refold_keeps_the_badge_of_a_record_older_than_the_window() {
    let mut records: Vec<Activity> = (0..MARKS as u64)
        .map(|i| read(&format!("/w/r{i}"), i + 100))
        .collect();
    records.push(written(WriteKind::Created, &["/w/old"], 1));
    let last = MARKS as u64 + 200;
    records.push(read("/w/z", last));
    records.push(written(WriteKind::Modified, &["/w/z"], last - 1));

    let store = fold(&records);

    assert_eq!(badge_of(&store, "/w/old"), (Badge::Created, 1));
}

#[test]
fn badges_from_interleaved_records_match_the_in_order_fold() {
    let calls = [
        written(WriteKind::Modified, &["/w/a"], 1),
        read("/w/a", 2),
        written(WriteKind::Created, &["/w/b"], 3),
        written(WriteKind::Modified, &["/w/b"], 4),
        commit(&["/w/a", "/w/b"], 5),
        push(6),
        read("/w/a", 2),
    ];
    let started = |done: &Activity| Activity {
        phase: Phase::Started,
        ..done.clone()
    };

    let in_order: Vec<Activity> = calls
        .iter()
        .flat_map(|done| [started(done), done.clone()])
        .collect();

    let mut interleaved: Vec<Activity> = calls.iter().map(started).collect();
    for pair in calls.chunks(2) {
        interleaved.extend(pair.iter().rev().cloned());
    }

    assert_eq!(
        family(&fold(&interleaved)).badges,
        family(&fold(&in_order)).badges
    );
}

#[test]
fn a_late_call_that_repeats_a_step_folds_before_newer_records() {
    let edited = Activity {
        call_id: commit(&["/w/a"], 10).call_id,
        ..write("/w/a", 10)
    };

    let store = fold(&[
        push(20),
        commit(&["/w/a"], 10),
        edited,
        commit(&["/w/a"], 10),
    ]);

    assert_eq!(badge_of(&store, "/w/a"), (Badge::Pushed, 20));
}

#[test]
fn a_replayed_commit_whose_files_are_unreadable_keeps_its_badge() {
    let committed = commit(&["/w/a"], 10);
    let edited = Activity {
        call_id: committed.call_id.clone(),
        ..write("/w/a", 10)
    };
    let unreadable = Activity {
        paths: Vec::new(),
        ..committed.clone()
    };

    let store = fold(&[edited.clone(), committed, edited, unreadable]);

    assert_eq!(badge_of(&store, "/w/a"), (Badge::Committed, 10));
}

#[test]
fn replayed_records_leave_room_for_a_late_one() {
    let history = [push(20), write("/w/b", 20)];
    let mut store = Store::default();
    for activity in std::iter::repeat_n(&history, MARKS).flatten() {
        store.apply(activity);
    }

    store.apply(&commit(&["/w/a"], 10));

    assert_eq!(badge_of(&store, "/w/a"), (Badge::Pushed, 20));
}
