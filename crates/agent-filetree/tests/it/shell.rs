use std::path::{Component, Path, PathBuf};

use agent_filetree::shell::{Effect, SubCommand, commit_sha, parse};
use agent_filetree_core::{GitAction, WriteKind};
use proptest::prelude::*;

fn run(command: &str) -> Vec<SubCommand> {
    parse(command, Path::new("/w"))
}

fn git(action: GitAction, dir: Option<&str>) -> Effect {
    Effect::Git {
        action,
        dir: dir.map(PathBuf::from),
    }
}

fn write(kind: Option<WriteKind>, paths: &[&str]) -> Effect {
    Effect::Write {
        paths: paths.iter().map(PathBuf::from).collect(),
        kind,
    }
}

fn sub(text: &str, runs_git: bool, effects: Vec<Effect>) -> SubCommand {
    SubCommand {
        text: text.to_owned(),
        runs_git,
        proven_by_exit: true,
        effects,
    }
}

fn plain(text: &str) -> SubCommand {
    sub(text, false, vec![])
}

fn effects(subs: &[SubCommand]) -> Vec<Effect> {
    subs.iter().flat_map(|s| s.effects.clone()).collect()
}

fn texts(subs: &[SubCommand]) -> Vec<&str> {
    subs.iter().map(|s| s.text.as_str()).collect()
}

type Row = (&'static str, Vec<SubCommand>);

fn split_rows() -> Vec<Row> {
    use GitAction::Commit;
    vec![
        (
            r#"git commit -m "fix: a && b""#,
            vec![sub(
                r#"git commit -m "fix: a && b""#,
                true,
                vec![git(Commit, Some("/w"))],
            )],
        ),
        (
            r#"cd x && git commit -m "...""#,
            vec![
                plain("cd x"),
                sub(
                    r#"git commit -m "...""#,
                    true,
                    vec![git(Commit, Some("/w/x"))],
                ),
            ],
        ),
        (
            "cd x\ngit commit -m y",
            vec![
                SubCommand {
                    proven_by_exit: false,
                    ..plain("cd x")
                },
                sub("git commit -m y", true, vec![git(Commit, Some("/w/x"))]),
            ],
        ),
    ]
}

fn git_rows() -> Vec<Row> {
    use GitAction::{Checkout, Commit, PrCreate, PrMerge, Push, Switch};
    vec![
        (
            "git -C ../other commit -m x",
            vec![sub(
                "git -C ../other commit -m x",
                true,
                vec![git(Commit, Some("/other"))],
            )],
        ),
        (
            "git --git-dir=.git commit -m x",
            vec![sub(
                "git --git-dir=.git commit -m x",
                true,
                vec![git(Commit, None)],
            )],
        ),
        (
            "GIT_DIR=/x git commit -m y",
            vec![sub(
                "GIT_DIR=/x git commit -m y",
                true,
                vec![git(Commit, None)],
            )],
        ),
        (
            "GIT_DIR=/x git -C /abs commit",
            vec![sub(
                "GIT_DIR=/x git -C /abs commit",
                true,
                vec![git(Commit, None)],
            )],
        ),
        (
            "git --git-dir=x -C /abs commit",
            vec![sub(
                "git --git-dir=x -C /abs commit",
                true,
                vec![git(Commit, None)],
            )],
        ),
        (
            "git -c k=v commit",
            vec![sub(
                "git -c k=v commit",
                true,
                vec![git(Commit, Some("/w"))],
            )],
        ),
        (
            "git --no-pager commit",
            vec![sub(
                "git --no-pager commit",
                true,
                vec![git(Commit, Some("/w"))],
            )],
        ),
        (
            "git push",
            vec![sub("git push", true, vec![git(Push, Some("/w"))])],
        ),
        (
            "git push --dry-run",
            vec![sub("git push --dry-run", true, vec![])],
        ),
        (
            "git switch main",
            vec![sub("git switch main", true, vec![git(Switch, Some("/w"))])],
        ),
        (
            "git checkout -b f",
            vec![sub(
                "git checkout -b f",
                true,
                vec![git(Checkout, Some("/w"))],
            )],
        ),
        ("git status", vec![sub("git status", true, vec![])]),
        (
            "gh pr create --fill",
            vec![sub(
                "gh pr create --fill",
                true,
                vec![git(PrCreate, Some("/w"))],
            )],
        ),
        (
            "gh pr merge 12 --squash",
            vec![sub(
                "gh pr merge 12 --squash",
                true,
                vec![git(PrMerge, Some("/w"))],
            )],
        ),
        ("gh pr view", vec![sub("gh pr view", true, vec![])]),
    ]
}

fn write_rows() -> Vec<Row> {
    use WriteKind::{Created, Deleted, Moved};
    vec![
        (
            "rm -rf build a.txt",
            vec![sub(
                "rm -rf build a.txt",
                false,
                vec![
                    write(Some(Deleted), &["/w/build"]),
                    write(Some(Deleted), &["/w/a.txt"]),
                ],
            )],
        ),
        (
            "rm a # b",
            vec![sub(
                "rm a # b",
                false,
                vec![write(Some(Deleted), &["/w/a"])],
            )],
        ),
        (
            r"rm a\ b",
            vec![sub(
                r"rm a\ b",
                false,
                vec![write(Some(Deleted), &["/w/a b"])],
            )],
        ),
        (
            r#"rm "\$x""#,
            vec![sub(
                r#"rm "\$x""#,
                false,
                vec![write(Some(Deleted), &["/w/$x"])],
            )],
        ),
        (
            "mkdir -p src/new",
            vec![sub(
                "mkdir -p src/new",
                false,
                vec![write(Some(Created), &["/w/src/new"])],
            )],
        ),
        (
            "mkdir --verbose a b",
            vec![sub(
                "mkdir --verbose a b",
                false,
                vec![
                    write(Some(Created), &["/w/a"]),
                    write(Some(Created), &["/w/b"]),
                ],
            )],
        ),
        (
            "touch notes.md",
            vec![sub(
                "touch notes.md",
                false,
                vec![write(None, &["/w/notes.md"])],
            )],
        ),
        ("mv a.txt docs/", vec![plain("mv a.txt docs/")]),
        (
            "mv -T a b",
            vec![sub(
                "mv -T a b",
                false,
                vec![write(Some(Moved), &["/w/a", "/w/b"])],
            )],
        ),
        (
            "mv a b dir",
            vec![sub(
                "mv a b dir",
                false,
                vec![
                    write(Some(Moved), &["/w/a", "/w/dir/a"]),
                    write(Some(Moved), &["/w/b", "/w/dir/b"]),
                ],
            )],
        ),
        (
            "cp a.txt b/",
            vec![sub(
                "cp a.txt b/",
                false,
                vec![write(None, &["/w/b/a.txt"])],
            )],
        ),
        ("cp -r src dst/", vec![plain("cp -r src dst/")]),
        ("cp -a x y z", vec![plain("cp -a x y z")]),
    ]
}

fn redirect_rows() -> Vec<Row> {
    let out = |text| sub(text, false, vec![write(None, &["/w/out.txt"])]);
    vec![
        ("echo hi > out.txt", vec![out("echo hi > out.txt")]),
        ("echo hi>out.txt", vec![out("echo hi>out.txt")]),
        (
            "echo hi >> out.txt 2>/dev/null",
            vec![out("echo hi >> out.txt 2>/dev/null")],
        ),
        (
            "sort < in.txt > out.txt",
            vec![out("sort < in.txt > out.txt")],
        ),
        ("cat <&3 > out.txt", vec![out("cat <&3 > out.txt")]),
        ("cat <<< hi > out.txt", vec![out("cat <<< hi > out.txt")]),
        ("echo hi >| out.txt", vec![out("echo hi >| out.txt")]),
        ("make &> out.txt", vec![out("make &> out.txt")]),
        ("make &>> out.txt", vec![out("make &>> out.txt")]),
        ("make 2>> out.txt", vec![out("make 2>> out.txt")]),
        (
            "make 2>&1 | tee x",
            vec![
                SubCommand {
                    proven_by_exit: false,
                    ..plain("make 2>&1")
                },
                plain("tee x"),
            ],
        ),
    ]
}

fn directory_rows() -> Vec<Row> {
    use WriteKind::Deleted;
    let rm = |dir: &str| sub("rm a", false, vec![write(Some(Deleted), &[dir])]);
    vec![
        ("cd /abs && rm a", vec![plain("cd /abs"), rm("/abs/a")]),
        ("cd sub/.. && rm a", vec![plain("cd sub/.."), rm("/w/a")]),
        ("cd -P x && rm a", vec![plain("cd -P x"), rm("/w/x/a")]),
        (
            "cd $X && git -C /abs commit",
            vec![
                plain("cd $X"),
                sub(
                    "git -C /abs commit",
                    true,
                    vec![git(GitAction::Commit, Some("/abs"))],
                ),
            ],
        ),
        (
            "[ -d build ] && rm -rf build",
            vec![
                plain("[ -d build ]"),
                sub(
                    "rm -rf build",
                    false,
                    vec![write(Some(Deleted), &["/w/build"])],
                ),
            ],
        ),
    ]
}

#[test]
fn splits_and_classifies_each_form() {
    let rows = [
        split_rows(),
        git_rows(),
        write_rows(),
        redirect_rows(),
        directory_rows(),
    ];
    for (command, expected) in rows.into_iter().flatten() {
        assert_eq!(run(command), expected, "{command}");
    }
}

#[test]
fn proves_by_exit_only_what_the_exit_status_covers() {
    let rows: [(&str, &[&str]); 12] = [
        ("a && b && c", &["a", "b", "c"]),
        ("a; b", &["b"]),
        ("a | b", &["b"]),
        ("a | b && c", &["b", "c"]),
        ("a && b | c", &["a", "c"]),
        ("a || b", &[]),
        ("x || a && b", &["b"]),
        ("a && b || c", &[]),
        (r#"a && b "$(c)""#, &[]),
        (
            "git add -A && git commit -m x && git push",
            &["git add -A", "git commit -m x", "git push"],
        ),
        ("git push 2>&1 | tail -3", &["tail -3"]),
        ("mv a docs/; ls", &["ls"]),
    ];
    for (command, expected) in rows {
        let subs = run(command);
        let proven: Vec<&str> = subs
            .iter()
            .filter(|s| s.proven_by_exit)
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(proven, expected, "{command}");
    }
}

/// A command, the texts it splits into when they matter, and every effect it yields.
type StopRow = (&'static str, Option<Vec<&'static str>>, Vec<Effect>);

#[test]
fn stops_at_what_it_cannot_follow() {
    let commit_none = || vec![git(GitAction::Commit, None)];
    let heredoc = "git commit -m \"$(cat <<'EOF'\nmsg; rm -rf x\nEOF\n)\" && git push";
    let rows: Vec<StopRow> = vec![
        ("rm $FILE", None, vec![]),
        ("rm *.log", None, vec![]),
        ("rm ~/x", None, vec![]),
        (r#"rm "$X""#, None, vec![]),
        ("cd $DIR && rm a", None, vec![]),
        (
            "cd $DIR && rm /abs/a",
            None,
            vec![write(Some(WriteKind::Deleted), &["/abs/a"])],
        ),
        ("mv a.txt b.txt", None, vec![]),
        ("cp -r src dst", None, vec![]),
        ("mkdir -m 755 x", None, vec![]),
        ("touch -d now x", None, vec![]),
        (
            heredoc,
            Some(vec![heredoc]),
            vec![git(GitAction::Commit, Some("/w"))],
        ),
        (
            "cd ${REPO} && git commit -m x",
            Some(vec!["cd ${REPO}", "git commit -m x"]),
            commit_none(),
        ),
        (
            "cd ${X:-y} && git commit -m x",
            Some(vec!["cd ${X:-y} && git commit -m x"]),
            vec![],
        ),
        (r#"for f in *.txt; do rm "$f"; done"#, None, vec![]),
        ("(cd x && rm a)", None, vec![]),
        ("{ cd x; rm a; }", None, vec![]),
        ("if true; then rm a; fi", None, vec![]),
        ("rm `cat list`", None, vec![]),
        (r#"echo "unbalanced && rm a"#, None, vec![]),
        ("sleep 1 & rm a", None, vec![]),
        ("cat <<EOF > f", None, vec![]),
        ("cd x | cat; git commit -m y", None, commit_none()),
        ("cat | cd x; git commit -m y", None, commit_none()),
        ("pushd x; git commit -m y", None, commit_none()),
        ("cd -; git commit -m y", None, commit_none()),
        ("cd; git commit -m y", None, commit_none()),
        ("cd a b; git commit -m y", None, commit_none()),
        ("source env; git commit -m y", None, commit_none()),
        (". env; git commit -m y", None, commit_none()),
        ("exec x; git commit -m y", None, commit_none()),
        ("eval x; git commit -m y", None, commit_none()),
        ("builtin cd x; git commit -m y", None, commit_none()),
        ("command cd x; git commit -m y", None, commit_none()),
        ("mv d n/", None, vec![]),
    ];
    for (command, expected_texts, expected) in rows {
        let subs = run(command);
        assert_eq!(effects(&subs), expected, "{command}");
        if let Some(t) = expected_texts {
            assert_eq!(texts(&subs), t, "{command}");
        }
    }
}

#[test]
fn reads_commit_shas() {
    let rows = [
        ("[main abc1234] one", Some("abc1234")),
        (
            "[main (root-commit) 0123456789abcdef] two",
            Some("0123456789abcdef"),
        ),
        ("[detached HEAD 1a2b3c4] three", Some("1a2b3c4")),
        (" 1 file changed", None),
        ("[main xyz] no", None),
        ("abc1234 msg", None),
        ("(no output, exit code 0)", None),
    ];
    for (line, expected) in rows {
        assert_eq!(commit_sha(line), expected, "{line}");
    }
}

fn check_invariants(command: &str) {
    let mut rest = command;
    for sub in parse(command, Path::new("/w")) {
        let at = rest
            .find(&sub.text)
            .expect("text should follow the previous one");
        rest = &rest[at + sub.text.len()..];
        for effect in sub.effects {
            let paths = match effect {
                Effect::Write { paths, .. } => paths,
                Effect::Git { dir, .. } => dir.into_iter().collect(),
            };
            for path in paths {
                let shown = path.display();
                assert!(path.is_absolute(), "{command}: {shown}");
                assert!(
                    path.components()
                        .all(|c| !matches!(c, Component::CurDir | Component::ParentDir)),
                    "{command}: {shown}"
                );
            }
        }
    }
}

proptest! {
    #[test]
    fn any_string_keeps_the_invariants(command in any::<String>()) {
        check_invariants(&command);
    }

    #[test]
    fn shell_like_strings_keep_the_invariants(
        command in r#"[a-z ./;&|<>$'"\\(){}#*~\n-]{0,40}"#
    ) {
        check_invariants(&command);
    }
}
